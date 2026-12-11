//! `lorefile::Host` (#117): many spaces in one process, each answered with no port and no thread of its own.
//!
//! An app hands the host one request for one space. The host opens the space if it isn't open (with
//! `api::setup_opening`, as `Server::start` opens one), answers the request on one of its own threads
//! (`serve::Opened::answer`, the server's own `respond`), and hands back the status, the headers and the
//! body. A space holds no thread and no connection while it answers nothing. Past `most_open`, the least
//! used space that answers nothing is closed: dropped, with what it holds open (a bucket's folder lock).

use crate::api::{Ask, Error, Reply, ServeOptions};
use crate::serve::{Opened, REQUEST_STACK};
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

    /// `ask` for `space`, answered on one of the host's threads; this one waits for it.
    pub(crate) fn answer(self: &Arc<Self>, space: &str, dir: &Path, address: Option<&str>, ask: Ask) -> Result<Reply, Error> {
        let (me, space, dir, address) = (Arc::clone(self), space.to_string(), dir.to_path_buf(), address.map(str::to_string));
        self.pool.wait(move || me.answer_here(&space, &dir, address.as_deref(), ask))
    }

    fn answer_here(&self, space: &str, dir: &Path, address: Option<&str>, ask: Ask) -> Result<Reply, Error> {
        let opened = self.opened(space, dir, address)?;
        let Ask { method, target, headers, peer, body } = ask;
        let (len, mut body): (Option<usize>, Box<dyn Read + Send>) = match body {
            Some((len, body)) => (len.map(|n| usize::try_from(n).unwrap_or(usize::MAX)), body),
            None => (None, Box::new(std::io::empty())),
        };
        let (status, headers, body) = opened.answer(&method, &target, &headers, peer, &mut body, len).map_err(|message| Error::Refused { message })?;
        Ok(Reply { status, headers, body })
    }

    /// The space, opened first when it isn't open.
    fn opened(&self, space: &str, dir: &Path, address: Option<&str>) -> Result<Arc<Opened>, Error> {
        let slot = Arc::clone(locked(&self.slots).entry(space.to_string()).or_default());
        slot.last.store(self.tick.fetch_add(1, Relaxed) + 1, Relaxed);
        let from = (dir.to_path_buf(), address.map(str::to_string));
        let opened = {
            // held while the space opens: its other requests wait for it, other spaces' don't
            let mut st = locked(&slot.state);
            match (&st.open, &st.from) {
                (Some(o), Some(f)) if *f == from => return Ok(Arc::clone(o)),
                (Some(_), Some((d, a))) => {
                    return Err(Error::Refused { message: format!("the space {} is open from {}{}: close it before it opens from another folder or bucket", space, d.display(), a.as_deref().map(|a| format!(" and {}", a)).unwrap_or_default()) });
                }
                _ => {}
            }
            let o = Arc::new(self.open(space, dir, address)?);
            st.from = Some(from);
            st.open = Some(Arc::clone(&o));
            o
        };
        self.close_least_used(space);
        Ok(opened)
    }

    fn open(&self, space: &str, dir: &Path, address: Option<&str>) -> Result<Opened, Error> {
        let options = self.options.for_space(address);
        let mut setup = crate::api::setup_opening(dir, &options, &|dir, address| crate::bucket::Home::open_with(dir, address, &self.opening))?;
        // no notification stream: it would hold one of the host's threads for as long as it is open (#116)
        setup.mcp.streams = false;
        // a host's requests come from wherever the app's come from: a short login token is refused, as a
        // server on an address other machines can reach refuses it
        if let Some(n) = setup.login.token.as_deref().map(|t| t.chars().count()).filter(|n| *n < crate::serve::MIN_AGENT_TOKEN) {
            return Err(Error::Refused { message: format!("the login token is {} characters, and a host's spaces are reached from wherever your app is: it must be at least {} so nobody can guess the page's password (`openssl rand -base64 32` makes a good one)", n, crate::serve::MIN_AGENT_TOKEN) });
        }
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
        let mut closing = Vec::new();
        for (_, slot) in open {
            if count <= most {
                break;
            }
            let Some(mut st) = locked_now(&slot.state) else { continue };
            if st.open.as_ref().is_some_and(|o| Arc::strong_count(o) == 1) {
                closing.push(st.open.take());
                count -= 1;
            }
        }
        // dropped here, with no lock held: each lets go of what it holds open
        drop(closing);
    }

    pub(crate) fn close(self: &Arc<Self>, space: &str) -> Result<(), Error> {
        let (me, space) = (Arc::clone(self), space.to_string());
        // on the host's threads: a space's rules are dropped as deep as they were read
        self.pool.wait(move || me.close_here(&space))
    }

    fn close_here(&self, space: &str) -> Result<(), Error> {
        let Some(slot) = locked(&self.slots).get(space).cloned() else { return Ok(()) };
        let Some(mut open) = locked(&slot.state).open.take() else { return Ok(()) };
        let until = Instant::now() + CLOSE_WAIT;
        loop {
            match Arc::try_unwrap(open) {
                Ok(o) => {
                    drop(o);
                    return Ok(());
                }
                Err(back) if Instant::now() < until => {
                    open = back;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(back) => {
                    let n = Arc::strong_count(&back) - 1;
                    return Err(Error::Io { message: format!("the space {} was still answering {} request{} after 30 seconds; it closes once {} done", space, n, if n == 1 { "" } else { "s" }, if n == 1 { "that is" } else { "they are" }) });
                }
            }
        }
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
}

impl Default for Pool {
    fn default() -> Pool {
        let (give, take) = mpsc::channel();
        Pool { give, take: Arc::new(Mutex::new(take)), threads: AtomicUsize::new(0), idle: Arc::default(), waiting: Arc::default() }
    }
}

impl Pool {
    /// `f` on one of the threads, and its result here. A panic in it is an `Error::Io`, and the thread goes on.
    fn wait<T: Send + 'static>(&self, f: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<T, Error> {
        let (tx, rx) = mpsc::sync_channel(1);
        let job: Job = Box::new(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::Io { message: FAILED.into() }));
            let _ = tx.send(done);
        });
        if self.waiting.fetch_add(1, SeqCst) + 1 > self.idle.load(SeqCst) {
            self.grow();
        }
        if self.threads.load(SeqCst) == 0 {
            self.waiting.fetch_sub(1, SeqCst);
            return Err(Error::Io { message: "the host could not start a thread to answer on".into() });
        }
        self.give.send(job).map_err(|_| Error::Io { message: FAILED.into() })?;
        rx.recv().unwrap_or_else(|_| Err(Error::Io { message: FAILED.into() }))
    }

    fn grow(&self) {
        if self.threads.fetch_update(SeqCst, SeqCst, |n| (n < THREADS).then_some(n + 1)).is_err() {
            return;
        }
        let (take, idle, waiting) = (Arc::clone(&self.take), Arc::clone(&self.idle), Arc::clone(&self.waiting));
        let made = std::thread::Builder::new().name("lorefile-host".into()).stack_size(REQUEST_STACK).spawn(move || loop {
            idle.fetch_add(1, SeqCst);
            let job = locked(&take).recv();
            idle.fetch_sub(1, SeqCst);
            waiting.fetch_sub(1, SeqCst);
            match job {
                Ok(job) => job(),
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
        assert_eq!(pool.wait(|| Ok(7)).unwrap(), 7);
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
        let mut got: Vec<usize> = waits.into_iter().map(|w| w.join().unwrap().unwrap()).collect();
        got.sort();
        assert_eq!(got, (0..THREADS + 4).collect::<Vec<_>>());
        assert_eq!(pool.threads.load(SeqCst), THREADS);
    }

    #[test]
    fn a_panic_is_an_error_and_the_thread_goes_on() {
        let pool = Pool::default();
        let r: Result<(), Error> = pool.wait(|| panic!("inside"));
        assert!(matches!(r, Err(Error::Io { .. })));
        // the thread waits for the next job again (the answer comes a moment before it does: a request
        // asked in that moment gets a second thread, which is allowed)
        let until = Instant::now() + Duration::from_secs(10);
        while pool.idle.load(SeqCst) == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pool.idle.load(SeqCst), 1, "the thread that panicked went on");
        assert_eq!(pool.wait(|| Ok(1)).unwrap(), 1);
        assert_eq!(pool.threads.load(SeqCst), 1, "and took the next job");
    }
}
