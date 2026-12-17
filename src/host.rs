//! `lorefile::Host` (#117): many spaces in one process, each answered with no port and no thread of its own.
//!
//! An app hands the host one request for one space. The host opens the space if it isn't open (with
//! `api::setup_opening`, as `Server::start` opens one), answers the request on one of its own threads
//! (`serve::Opened::answer`, the server's own `respond`), and hands back the status, the headers and the
//! body. A space holds no thread and no connection while it answers nothing. Past `most_open`, the least
//! used space that answers nothing is closed: dropped, with what it holds open (a bucket's folder lock).

use crate::api::{Ask, Error, Reply, ServeOptions};
use crate::serve::{Begun, Opened, REQUEST_STACK};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// How many requests a host answers at once: its threads, made as they are needed.
const THREADS: usize = 16;
/// How many spaces stay open unless the app says.
const MOST_OPEN: usize = 256;
/// How long `close` waits for a space's requests to be done.
const CLOSE_WAIT: Duration = Duration::from_secs(30);
/// How many requests may wait for one of the threads, and how long one waits: past either, the request is
/// answered 503 at once, and nothing is done with it.
const QUEUE_MOST: usize = 8 * THREADS;
const QUEUE_WAIT: Duration = Duration::from_secs(30);
const FAILED: &str = "Lorefile failed while it answered the request; nothing more is known. The space stays open";

/// A host's spaces, by the name the app gives each, and the threads that answer them.
pub(crate) struct Spaces {
    options: ServeOptions,
    most_open: AtomicUsize,
    /// Each space ever asked for. A slot stays when its space closes, so a request that has found it never
    /// opens a space nobody else can find; it is a name and a folder, nothing open.
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    /// Counts requests: a slot's `last` is the count at its latest one.
    tick: AtomicU64,
    pool: Pool,
    /// One connection to the buckets for every space, with the pass the app lends (#115): asked once per
    /// pass, however many spaces are open.
    opening: crate::bucket::Opening,
}

#[derive(Default)]
struct Slot {
    state: Mutex<State>,
    last: AtomicU64,
}

#[derive(Default)]
struct State {
    /// The folder and the bucket it is open from.
    from: Option<(PathBuf, Option<String>)>,
    open: Option<Arc<Opened>>,
}

fn reply((status, headers, body): crate::serve::Answer) -> Reply {
    Reply { status, headers, body }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The lock now, or `None` while somebody else has it (a space opening).
fn locked_now<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// What the page's cookie name ends with for a space with no bucket (a server's ends with its port): the
/// same on every process of the app, and another for each space, as they may share the app's address.
fn cookie_end(space: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(space.as_bytes()).iter().take(4).map(|b| format!("{:02x}", b)).collect()
}

impl Spaces {
    pub(crate) fn new(options: ServeOptions) -> Spaces {
        let opening = options.bucket_opening();
        Spaces { options, most_open: AtomicUsize::new(MOST_OPEN), slots: Mutex::default(), tick: AtomicU64::new(0), pool: Pool::default(), opening }
    }

    pub(crate) fn set_most_open(&self, n: usize) {
        self.most_open.store(n.max(1), Relaxed);
    }

    pub(crate) fn most_open(&self) -> usize {
        self.most_open.load(Relaxed)
    }

    pub(crate) fn open_count(&self) -> usize {
        let slots: Vec<Arc<Slot>> = locked(&self.slots).values().cloned().collect();
        slots.iter().filter(|s| locked_now(&s.state).is_some_and(|st| st.open.is_some())).count()
    }

    /// `ask` for `space`. Who sends it, and whether they come in, is worked out on one of the host's threads;
    /// its body is read here, on the app's own thread, so a slow sender holds none of the host's; the answer
    /// is worked out on one of the host's threads again. This one waits for each.
    pub(crate) fn answer(self: &Arc<Self>, space: &str, dir: &Path, address: Option<&str>, ask: Ask) -> Result<Reply, Error> {
        let Ask { method, target, headers, peer, body } = ask;
        // the space, open: waited for here, on the app's own thread, never on one of the host's
        let opened = match self.opened(space, dir, address)? {
            Some(o) => o,
            None => return Ok(reply(crate::serve::host_busy())),
        };
        let o = Arc::clone(&opened);
        let begun = match self.pool.wait(move || o.begin(&method, &target, &headers, peer).map_err(|message| Error::Refused { message }))? {
            None => return Ok(reply(crate::serve::host_busy())),
            Some(b) => b,
        };
        let mut pending = match begun {
            Begun::Done(a) => return Ok(reply(a)),
            Begun::Body(p) => p,
        };
        let read = match body {
            // read on a thread of its own: past the idle time with no byte, it is given up (`Timed`)
            Some((len, body)) => pending.read(&mut Timed::new(body, crate::serve::body_idle()), len.map(|n| usize::try_from(n).unwrap_or(usize::MAX))),
            None => pending.read(&mut std::io::empty(), None),
        };
        if let Err(a) = read {
            return Ok(reply(a));
        }
        match self.pool.wait(move || Ok(opened.finish(*pending)))? {
            None => Ok(reply(crate::serve::host_busy())),
            Some(a) => Ok(reply(a)),
        }
    }

    /// The space, opened first when it isn't open: `None` when the host's threads are too busy to open it.
    /// Its name is held here, on the app's thread, while one of the host's threads opens it: its other
    /// requests wait for it on their own threads, other spaces' don't wait at all.
    fn opened(self: &Arc<Self>, space: &str, dir: &Path, address: Option<&str>) -> Result<Option<Arc<Opened>>, Error> {
        let from = (dir.to_path_buf(), address.map(str::to_string));
        loop {
            let slot = {
                let mut slots = locked(&self.slots);
                // a slot is a name and a folder; those of spaces that closed go once there are many
                if !slots.contains_key(space) && slots.len() >= self.slots_most() {
                    slots.retain(|_, s| Arc::strong_count(s) > 1 || locked_now(&s.state).is_none_or(|st| st.open.is_some()));
                }
                Arc::clone(slots.entry(space.to_string()).or_default())
            };
            slot.last.store(self.tick.fetch_add(1, Relaxed) + 1, Relaxed);
            let mut st = locked(&slot.state);
            match (&st.open, &st.from) {
                (Some(o), Some(f)) if *f == from => return Ok(Some(Arc::clone(o))),
                (Some(_), Some((d, a))) => {
                    return Err(Error::Refused { message: format!("the space {} is open from {}{}: close it before it opens from another folder or bucket", space, d.display(), a.as_deref().map(|a| format!(" and {}", a)).unwrap_or_default()) });
                }
                _ => {}
            }
            // the name's slot still? One that went while this waited is nobody's: look again
            let ours = |slots: &HashMap<String, Arc<Slot>>| slots.get(space).is_some_and(|s| Arc::ptr_eq(s, &slot));
            if !ours(&locked(&self.slots)) {
                continue;
            }
            let (me, name, folder, bucket) = (Arc::clone(self), space.to_string(), dir.to_path_buf(), address.map(str::to_string));
            let o = match self.pool.wait(move || me.open(&name, &folder, bucket.as_deref())) {
                Ok(Some(o)) => Arc::new(o),
                // not opened (the host's threads are busy, or it failed): a name that didn't open keeps
                // nothing, so an app asking for one name after another keeps no memory
                gave => {
                    let mut slots = locked(&self.slots);
                    if ours(&slots) {
                        slots.remove(space);
                    }
                    return gave.map(|_| None);
                }
            };
            st.from = Some(from);
            st.open = Some(Arc::clone(&o));
            drop(st);
            self.close_least_used(space);
            return Ok(Some(o));
        }
    }

    /// How many names are kept before those of closed spaces go.
    fn slots_most(&self) -> usize {
        self.most_open().saturating_mul(2).max(64)
    }

    fn open(&self, space: &str, dir: &Path, address: Option<&str>) -> Result<Opened, Error> {
        // a host's requests come from wherever the app's come from: a short login token is refused, as a
        // server on an address other machines can reach refuses it; one the app gave, before anything opens
        let short = |token: Option<&str>| match token.map(|t| t.chars().count()).filter(|n| *n < crate::serve::MIN_AGENT_TOKEN) {
            Some(n) => Err(Error::Refused { message: format!("the login token is {} characters, and a host's spaces are reached from wherever your app is: it must be at least {} so nobody can guess the page's password (`openssl rand -base64 32` makes a good one)", n, crate::serve::MIN_AGENT_TOKEN) }),
            None => Ok(()),
        };
        short(self.options.given_login_token())?;
        // the folders beside this one are other people's spaces: none of its rules sees them, and it uses
        // none of them, from before it loads (a bucket's working copy is marked so as it opens too). Marked
        // once here, it is forgotten once: when it closes, or here when it doesn't open
        crate::rules::alone(dir);
        let opened = self.open_alone(space, dir, address, &short);
        if opened.is_err() {
            crate::rules::forget_alone(dir);
        }
        opened
    }

    fn open_alone(&self, space: &str, dir: &Path, address: Option<&str>, short: &dyn Fn(Option<&str>) -> Result<(), Error>) -> Result<Opened, Error> {
        let options = self.options.for_space(address);
        let mut setup = crate::api::setup_opening(dir, &options, &|dir, address| crate::bucket::Home::open_with(dir, address, &self.opening))?;
        // no notification stream: it would hold one of the host's threads for as long as it is open (#116)
        setup.mcp.streams = false;
        // the app's sign-in sees which space a request is for (`HostRequest::space`)
        setup.host_space = Some(space.to_string());
        // and one the folder keeps
        short(setup.login.token.as_deref())?;
        Opened::new(setup, cookie_end(space)).map_err(|message| Error::Refused { message })
    }

    /// Past `most_open`, close the least used spaces that answer nothing, other than `keep`. A space opening
    /// or answering is passed over.
    fn close_least_used(&self, keep: &str) {
        let most = self.most_open();
        let slots: Vec<(String, Arc<Slot>)> = locked(&self.slots).iter().map(|(k, s)| (k.clone(), Arc::clone(s))).collect();
        let mut open: Vec<(u64, Arc<Slot>)> = slots.into_iter().filter(|(k, s)| k != keep && locked_now(&s.state).is_some_and(|st| st.open.is_some())).map(|(_, s)| (s.last.load(Relaxed), s)).collect();
        let mut count = open.len() + 1;
        if count <= most {
            return;
        }
        open.sort_by_key(|(last, _)| *last);
        for (_, slot) in open {
            if count <= most {
                break;
            }
            let Some(mut st) = locked_now(&slot.state) else { continue };
            if st.open.as_ref().is_some_and(|o| Arc::strong_count(o) == 1) {
                // dropped with its name held, as `close` does: it lets go of what it holds open first
                if let Some(o) = st.open.take().and_then(|o| Arc::try_unwrap(o).ok()) {
                    drop_deep(o);
                }
                if let Some((d, _)) = st.from.take() {
                    crate::rules::forget_alone(&d);
                    drop_deep(crate::mine::forget_views(&d));
                }
                count -= 1;
            }
        }
    }

    /// Close `space` once the requests it is answering are done. All of it happens on the app's thread: the
    /// name is held here until the space is closed, so a request for it meanwhile waits on its own thread,
    /// then opens it anew, and none of the host's threads waits for the close.
    pub(crate) fn close(&self, space: &str) -> Result<(), Error> {
        let Some(slot) = locked(&self.slots).get(space).cloned() else { return Ok(()) };
        let mut st = locked(&slot.state);
        let Some(mut open) = st.open.take() else { return Ok(()) };
        let until = Instant::now() + CLOSE_WAIT;
        loop {
            match Arc::try_unwrap(open) {
                Ok(o) => {
                    drop_deep(o);
                    if let Some((d, _)) = st.from.take() {
                        crate::rules::forget_alone(&d);
                        drop_deep(crate::mine::forget_views(&d));
                    }
                    return Ok(());
                }
                Err(back) if Instant::now() < until => {
                    open = back;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(back) => {
                    // still answering: it stays open, as it was
                    let n = Arc::strong_count(&back) - 1;
                    st.open = Some(back);
                    return Err(Error::Io { message: format!("the space {} was still answering {} request{} after 30 seconds, so it stays open; close it again once {} done", space, n, if n == 1 { "" } else { "s" }, if n == 1 { "that is" } else { "they are" }) });
                }
            }
        }
    }
}

/// Drop a space on a thread with a request's stack (`REQUEST_STACK`), as its rules are dropped as deep as
/// they were read, and wait for it; on this thread when no thread can be made.
fn drop_deep<T: Send + 'static>(o: T) {
    if let Ok(t) = std::thread::Builder::new().name("lorefile-close".into()).stack_size(REQUEST_STACK).spawn(move || drop(o)) {
        let _ = t.join();
    }
}

/// A request's body as the app hands it, read on a thread of its own: past `idle` with no byte, a read
/// gives up (`TimedOut`), so a reader that stops giving bytes holds neither the app's thread nor what was
/// read. The thread ends when the app's reader returns, or once this is dropped.
struct Timed {
    rx: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    chunk: Vec<u8>,
    at: usize,
    idle: Duration,
    ended: bool,
}

impl Timed {
    fn new(mut from: Box<dyn Read + Send>, idle: Duration) -> Timed {
        let (tx, rx) = mpsc::sync_channel(1);
        let _ = std::thread::Builder::new().name("lorefile-body".into()).spawn(move || loop {
            let mut part = vec![0u8; 64 * 1024];
            let got = match from.read(&mut part) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Ok(n) => {
                    part.truncate(n);
                    Ok(part)
                }
                Err(e) => Err(e),
            };
            let last = !matches!(&got, Ok(p) if !p.is_empty());
            if tx.send(got).is_err() || last {
                break;
            }
        });
        Timed { rx, chunk: Vec::new(), at: 0, idle, ended: false }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at >= self.chunk.len() {
            if self.ended {
                return Ok(0);
            }
            match self.rx.recv_timeout(self.idle) {
                Ok(Ok(c)) if c.is_empty() => {
                    self.ended = true;
                    return Ok(0);
                }
                Ok(Ok(c)) => {
                    self.chunk = c;
                    self.at = 0;
                }
                Ok(Err(e)) => return Err(e),
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no byte of the body came in time")),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(std::io::Error::other("the body could not be read")),
            }
        }
        let n = (self.chunk.len() - self.at).min(buf.len());
        buf[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// The host's threads: made as requests need them, up to `THREADS`, each with a request's stack. They end
/// when the host goes.
struct Pool {
    give: mpsc::Sender<Job>,
    take: Arc<Mutex<mpsc::Receiver<Job>>>,
    threads: AtomicUsize,
    /// Threads waiting for a job, and jobs waiting for a thread: a thread is made while there are more of these.
    idle: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    /// Jobs running now: the threads the queue can't count on.
    running: Arc<AtomicUsize>,
    /// `QUEUE_MOST` and `QUEUE_WAIT` (a test's are smaller).
    queue_most: usize,
    queue_wait: Duration,
}

impl Default for Pool {
    fn default() -> Pool {
        Pool::with(QUEUE_MOST, QUEUE_WAIT)
    }
}

impl Pool {
    fn with(queue_most: usize, queue_wait: Duration) -> Pool {
        let (give, take) = mpsc::channel();
        Pool { give, take: Arc::new(Mutex::new(take)), threads: AtomicUsize::new(0), idle: Arc::default(), waiting: Arc::default(), running: Arc::default(), queue_most, queue_wait }
    }

    /// `f` on one of the threads, and its result here. `Ok(None)`: it never ran, as `QUEUE_MOST` requests
    /// were waiting already, or none of the threads took it within `QUEUE_WAIT`. A panic in it is an
    /// `Error::Io`, and the thread goes on.
    fn wait<T: Send + 'static>(&self, f: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<Option<T>, Error> {
        let (tx, rx) = mpsc::sync_channel(1);
        // 0: waiting for a thread; 1: taken; 2: given up, and never to run
        let state = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let taken = Arc::clone(&state);
        let job: Job = Box::new(move || {
            if taken.compare_exchange(0, 1, SeqCst, SeqCst).is_err() {
                return;
            }
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::Io { message: FAILED.into() }));
            let _ = tx.send(done);
        });
        let waiting = self.waiting.fetch_add(1, SeqCst) + 1;
        // what may wait: the threads not running a job (made or not yet), and `queue_most` more
        let free = THREADS.saturating_sub(self.running.load(SeqCst));
        if waiting > self.queue_most + free {
            self.waiting.fetch_sub(1, SeqCst);
            return Ok(None);
        }
        if waiting > self.idle.load(SeqCst) {
            self.grow();
        }
        if self.threads.load(SeqCst) == 0 {
            self.waiting.fetch_sub(1, SeqCst);
            return Err(Error::Io { message: "the host could not start a thread to answer on".into() });
        }
        self.give.send(job).map_err(|_| Error::Io { message: FAILED.into() })?;
        match rx.recv_timeout(self.queue_wait) {
            Ok(done) => done.map(Some),
            // not taken in time: given up, so it never runs late; taken meanwhile, it is waited for
            Err(mpsc::RecvTimeoutError::Timeout) if state.compare_exchange(0, 2, SeqCst, SeqCst).is_ok() => Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => rx.recv().unwrap_or_else(|_| Err(Error::Io { message: FAILED.into() })).map(Some),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Io { message: FAILED.into() }),
        }
    }

    fn grow(&self) {
        // one thread more, unless there are `THREADS` already (a loop, as `fetch_update` is named otherwise
        // on newer Rust)
        let mut n = self.threads.load(SeqCst);
        loop {
            if n >= THREADS {
                return;
            }
            match self.threads.compare_exchange_weak(n, n + 1, SeqCst, SeqCst) {
                Ok(_) => break,
                Err(now) => n = now,
            }
        }
        let (take, idle, waiting, running) = (Arc::clone(&self.take), Arc::clone(&self.idle), Arc::clone(&self.waiting), Arc::clone(&self.running));
        let made = std::thread::Builder::new().name("lorefile-host".into()).stack_size(REQUEST_STACK).spawn(move || loop {
            idle.fetch_add(1, SeqCst);
            let job = locked(&take).recv();
            idle.fetch_sub(1, SeqCst);
            match job {
                Ok(job) => {
                    running.fetch_add(1, SeqCst);
                    waiting.fetch_sub(1, SeqCst);
                    job();
                    running.fetch_sub(1, SeqCst);
                }
                Err(_) => break,
            }
        });
        if made.is_err() {
            self.threads.fetch_sub(1, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spaces_cookie_ends_the_same_everywhere_and_differs_by_space() {
        assert_eq!(cookie_end("acme-sales"), cookie_end("acme-sales"));
        assert_ne!(cookie_end("acme-sales"), cookie_end("acme-hr"));
        assert_eq!(cookie_end("acme-sales").len(), 8);
    }

    #[test]
    fn the_threads_are_made_as_needed_and_no_more_than_their_most() {
        let pool = Pool::default();
        assert_eq!(pool.threads.load(SeqCst), 0);
        assert_eq!(pool.wait(|| Ok(7)).unwrap(), Some(7));
        assert_eq!(pool.threads.load(SeqCst), 1, "one request, one thread");
        let pool = Arc::new(pool);
        let (go, gate) = (Arc::new(std::sync::Barrier::new(THREADS + 1)), Arc::new(std::sync::Barrier::new(THREADS + 1)));
        let waits: Vec<_> = (0..THREADS + 4)
            .map(|i| {
                let (pool, go, gate) = (Arc::clone(&pool), Arc::clone(&go), Arc::clone(&gate));
                std::thread::spawn(move || {
                    pool.wait(move || {
                        if i < THREADS {
                            go.wait();
                            gate.wait();
                        }
                        Ok(i)
                    })
                })
            })
            .collect();
        go.wait();
        gate.wait();
        let mut got: Vec<usize> = waits.into_iter().map(|w| w.join().unwrap().unwrap().unwrap()).collect();
        got.sort();
        assert_eq!(got, (0..THREADS + 4).collect::<Vec<_>>());
        assert_eq!(pool.threads.load(SeqCst), THREADS);
    }

    #[test]
    fn a_panic_is_an_error_and_the_thread_goes_on() {
        let pool = Pool::default();
        let r: Result<Option<()>, Error> = pool.wait(|| panic!("inside"));
        assert!(matches!(r, Err(Error::Io { .. })));
        // the thread waits for the next job again (the answer comes a moment before it does: a request
        // asked in that moment gets a second thread, which is allowed)
        let until = Instant::now() + Duration::from_secs(10);
        while pool.idle.load(SeqCst) == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pool.idle.load(SeqCst), 1, "the thread that panicked went on");
        assert_eq!(pool.wait(|| Ok(1)).unwrap(), Some(1));
        assert_eq!(pool.threads.load(SeqCst), 1, "and took the next job");
    }

    fn options() -> ServeOptions {
        ServeOptions::new().login_token("host-unit-login-token-0123456789abcdefghijklmn").agent_token("host-unit-agent-token-0123456789abcdefghijklmn")
    }

    /// A name that doesn't open keeps nothing (security review S4): an app asking for one name after another
    /// that isn't there grows no memory.
    #[test]
    fn a_name_that_does_not_open_keeps_nothing() {
        let spaces = Arc::new(Spaces::new(options()));
        let missing = std::env::temp_dir().join(format!("lorefile-host-missing-{}", std::process::id()));
        for i in 0..200 {
            let r = spaces.answer(&format!("s{}", i), &missing.join(i.to_string()), None, Ask::new("GET", "/healthz"));
            assert!(matches!(r, Err(Error::NotFound { .. })), "{:?}", r.map(|r| r.status));
        }
        assert_eq!(locked(&spaces.slots).len(), 0);
    }

    /// The folders marked alone (`rules::alone`) are those open now (security re-check D): one that
    /// failed to open, closed or was closed to make room is forgotten.
    #[test]
    fn a_folder_is_alone_only_while_it_is_open() {
        let at = std::env::temp_dir().join(format!("lorefile-host-alone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let dirs: Vec<PathBuf> = (0..2).map(|i| at.join(i.to_string()).join("hr")).collect();
        for d in &dirs {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        }
        let spaces = Arc::new(Spaces::new(options()));
        let health = |name: &str, dir: &Path| spaces.answer(name, dir, None, Ask::new("GET", "/healthz")).map(|r| r.status);
        assert_eq!(health("a", &dirs[0]).unwrap(), 200);
        assert!(crate::rules::is_alone(&dirs[0]));
        spaces.close("a").unwrap();
        assert!(!crate::rules::is_alone(&dirs[0]), "closed");
        let missing = at.join("missing/hr");
        assert!(health("m", &missing).is_err());
        assert!(!crate::rules::is_alone(&missing), "never opened");
        // one space open at most: opening the second closes the first
        spaces.set_most_open(1);
        assert_eq!(health("a", &dirs[0]).unwrap(), 200);
        assert_eq!(health("b", &dirs[1]).unwrap(), 200);
        assert!(!crate::rules::is_alone(&dirs[0]) && crate::rules::is_alone(&dirs[1]), "made room");
        let _ = std::fs::remove_dir_all(&at);
    }

    /// The names of closed spaces go once there are many: with one space open at a time, a hundred names
    /// asked for in turn keep no more than `slots_most` slots.
    #[test]
    fn the_names_of_closed_spaces_go_once_there_are_many() {
        let at = std::env::temp_dir().join(format!("lorefile-host-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let spaces = Arc::new(Spaces::new(options()));
        spaces.set_most_open(1);
        for i in 0..100 {
            let dir = at.join(i.to_string()).join("hr");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
            assert_eq!(spaces.answer(&format!("s{}", i), &dir, None, Ask::new("GET", "/healthz")).unwrap().status, 200);
        }
        assert_eq!(spaces.open_count(), 1);
        assert!(locked(&spaces.slots).len() <= spaces.slots_most() + 1, "{} names kept", locked(&spaces.slots).len());
        let _ = std::fs::remove_dir_all(&at);
    }

    /// Every thread busy (16 slow requests): two more wait, the next is answered at once that it was not
    /// taken, and the two that waited give up after their wait and never run later.
    #[test]
    fn a_full_queue_is_refused_at_once_and_a_long_wait_gives_up() {
        let pool = Arc::new(Pool::with(2, Duration::from_millis(400)));
        let (started, go) = (Arc::new(std::sync::Barrier::new(THREADS + 1)), Arc::new((Mutex::new(false), std::sync::Condvar::new())));
        let slow: Vec<_> = (0..THREADS)
            .map(|_| {
                let (pool, started, go) = (Arc::clone(&pool), Arc::clone(&started), Arc::clone(&go));
                std::thread::spawn(move || {
                    pool.wait(move || {
                        started.wait();
                        let (lock, cv) = &*go;
                        let mut open = locked(lock);
                        while !*open {
                            open = cv.wait(open).unwrap_or_else(|e| e.into_inner());
                        }
                        Ok(())
                    })
                })
            })
            .collect();
        started.wait();
        let ran = Arc::new(AtomicUsize::new(0));
        let queued: Vec<_> = (0..2)
            .map(|_| {
                let (pool, ran) = (Arc::clone(&pool), Arc::clone(&ran));
                std::thread::spawn(move || {
                    pool.wait(move || {
                        ran.fetch_add(1, SeqCst);
                        Ok(())
                    })
                })
            })
            .collect();
        let until = Instant::now() + Duration::from_secs(10);
        while pool.waiting.load(SeqCst) < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let asked = Instant::now();
        assert_eq!(pool.wait(|| Ok(3)).unwrap(), None, "the queue is full");
        assert!(asked.elapsed() < Duration::from_millis(300), "and it says so at once");
        for q in queued {
            assert_eq!(q.join().unwrap().unwrap(), None, "no thread took it in time");
        }
        {
            let (lock, cv) = &*go;
            *locked(lock) = true;
            cv.notify_all();
        }
        for s in slow {
            assert_eq!(s.join().unwrap().unwrap(), Some(()));
        }
        // the threads are free again, and the two that gave up never ran
        assert_eq!(pool.wait(|| Ok(4)).unwrap(), Some(4));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(ran.load(SeqCst), 0);
    }
}
