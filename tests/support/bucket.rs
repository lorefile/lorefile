//! A stand-in for a Google Cloud Storage bucket, on this computer (#110): whole files with generations, as
//! the JSON API answers for them, a delay, and a rule that can break any one call. Lorefile is pointed at
//! it with `STORAGE_EMULATOR_HOST`. Used by tests/bucket.rs and src/bucket/tests.rs. Once it is told which
//! passes are good (`passes`), it lets in no call without one, as Google doesn't.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What happens to one call.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Do,
    /// Not done; this status.
    Say(u16),
    /// Not done, and the connection closes.
    Cut,
    /// Done, and the connection closes before the answer.
    DoAndCut,
    /// Not done, and no answer while the test runs.
    Hang,
    /// Done, and no answer while the test runs.
    DoAndHang,
}

/// One call as the rule sees it.
pub struct Call {
    /// The how-manyth since the rule was set, from 1.
    pub n: usize,
    pub write: bool,
    /// The file's whole name: `hr/current.json`.
    pub file: String,
}

type Rule = Box<dyn Fn(&Call) -> Act + Send + Sync>;
/// Files another server puts there, and right before which call.
type Meanwhile = Option<(usize, BTreeMap<String, Vec<u8>>)>;

#[derive(Default)]
struct State {
    files: Mutex<BTreeMap<String, (u64, Vec<u8>)>>,
    generation: AtomicU64,
    rule: Mutex<Option<Arc<Rule>>>,
    calls: AtomicUsize,
    /// What was done to calls since the rule was set.
    acts: Mutex<Vec<Act>>,
    delay: AtomicU64,
    over: AtomicBool,
    /// What another server puts there right before this call since then.
    meanwhile: Mutex<Meanwhile>,
    /// Every request as it came, its head and its body.
    heard: Mutex<Vec<(String, Vec<u8>)>>,
    /// The passes it lets in; with none given, it looks at none.
    passes: Mutex<Option<Vec<String>>>,
}

pub struct StandIn {
    pub url: String,
    at: Arc<State>,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.at.over.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

impl StandIn {
    pub fn start() -> StandIn {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", door.local_addr().unwrap());
        let at = Arc::new(State::default());
        let state = at.clone();
        std::thread::spawn(move || {
            for s in door.incoming().flatten() {
                if state.over.load(Ordering::SeqCst) {
                    return;
                }
                let state = state.clone();
                std::thread::spawn(move || answer(s, &state));
            }
        });
        StandIn { url, at }
    }

    /// Each call takes this much longer, give or take.
    pub fn delay(&self, d: Duration) {
        self.at.delay.store(d.as_millis() as u64, Ordering::SeqCst);
    }

    /// What happens to each call from now on.
    pub fn rule(&self, f: impl Fn(&Call) -> Act + Send + Sync + 'static) {
        self.at.calls.store(0, Ordering::SeqCst);
        self.at.acts.lock().unwrap().clear();
        *self.at.rule.lock().unwrap() = Some(Arc::new(Box::new(f)));
    }

    /// The next swap goes in, its answer is lost, and the bucket is silent from then on.
    pub fn lose_the_next_swap(&self) {
        let swapped = AtomicBool::new(false);
        self.rule(move |c| {
            let swap = c.write && c.file.ends_with("current.json");
            match swapped.load(Ordering::SeqCst) {
                false if swap => {
                    swapped.store(true, Ordering::SeqCst);
                    Act::DoAndCut
                }
                false => Act::Do,
                true => Act::Cut,
            }
        });
    }

    pub fn well(&self) {
        *self.at.rule.lock().unwrap() = None;
    }

    /// Right before the `n`th call from now, another server fills the bucket with these files, unless it is
    /// filled by then.
    pub fn meanwhile(&self, n: usize, files: BTreeMap<String, Vec<u8>>) {
        self.rule(|_| Act::Do);
        *self.at.meanwhile.lock().unwrap() = Some((n, files));
    }

    /// How many calls came since the rule was set.
    pub fn calls(&self) -> usize {
        self.at.calls.load(Ordering::SeqCst)
    }

    /// Whether this was done to a call since the rule was set, the file written and all.
    pub fn reached(&self, act: Act) -> bool {
        self.at.acts.lock().unwrap().contains(&act)
    }

    pub fn files(&self) -> BTreeMap<String, Vec<u8>> {
        self.at.files.lock().unwrap().iter().map(|(n, (_, b))| (n.clone(), b.clone())).collect()
    }

    pub fn put(&self, name: &str, bytes: &[u8]) {
        let g = self.at.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.at.files.lock().unwrap().insert(name.to_string(), (g, bytes.to_vec()));
    }

    pub fn remove(&self, name: &str) {
        self.at.files.lock().unwrap().remove(name);
    }

    /// From now on only a call that shows one of these passes (`Authorization: Bearer <pass>`) is let in;
    /// any other is answered 401, as Google answers a pass that has ended or was never one.
    pub fn passes(&self, good: &[&str]) {
        *self.at.passes.lock().unwrap() = Some(good.iter().map(|p| p.to_string()).collect());
    }

    pub fn heard(&self) -> Vec<(String, Vec<u8>)> {
        self.at.heard.lock().unwrap().clone()
    }
}

fn plain(s: &str) -> String {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        match c {
            b'%' => out.push(u8::from_str_radix(&format!("{}{}", b.next().unwrap() as char, b.next().unwrap() as char), 16).unwrap()),
            c => out.push(c),
        }
    }
    String::from_utf8(out).unwrap()
}

fn answer(s: TcpStream, at: &State) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        if line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
    let mut body = vec![0; length];
    if r.read_exact(&mut body).is_err() {
        return;
    }
    at.heard.lock().unwrap().push((head.clone(), body.clone()));
    let url = head.split_whitespace().nth(1).unwrap_or("").to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let ask = |k: &str| query.split('&').find_map(|p| p.strip_prefix(&format!("{}=", k))).map(plain);
    // Google's sign-in, for the test of the key
    if path == "/token" {
        return say(s, 200, "", br#"{"access_token":"the-pass","expires_in":3600}"#);
    }
    if let Some(good) = at.passes.lock().unwrap().clone() {
        let shown = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim().to_string());
        if !shown.as_deref().and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|p| good.iter().any(|g| g == p)) {
            return say(s, 401, "WWW-Authenticate: Bearer\r\n", br#"{"error":{"code":401,"message":"Invalid Credentials"}}"#);
        }
    }
    let delete = head.starts_with("DELETE ");
    let write = path.starts_with("/upload/");
    let file = if write { ask("name").unwrap_or_default() } else { path.split_once("/o/").map(|(_, n)| plain(n)).unwrap_or_default() };
    let n = at.calls.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some((_, theirs)) = at.meanwhile.lock().unwrap().take_if(|(when, _)| *when == n) {
        let mut files = at.files.lock().unwrap();
        for (name, bytes) in theirs.into_iter().filter(|_| !files.contains_key("hr/current.json")).collect::<Vec<_>>() {
            files.insert(name, (at.generation.fetch_add(1, Ordering::SeqCst) + 1, bytes));
        }
    }
    let delay = at.delay.load(Ordering::SeqCst);
    if delay > 0 {
        std::thread::sleep(Duration::from_millis(delay / 2 + (n as u64 * 7919) % delay.max(1)));
    }
    let rule = at.rule.lock().unwrap().clone();
    let act = rule.map(|f| f(&Call { n, write: write || delete, file: file.clone() })).unwrap_or(Act::Do);
    let hang = || while !at.over.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    };
    let done = |act| at.acts.lock().unwrap().push(act);
    if matches!(act, Act::Say(_) | Act::Cut | Act::Hang) {
        done(act);
    }
    match act {
        Act::Say(code) => return say(s, code, "", b"{}"),
        Act::Cut => return,
        Act::Hang => return hang(),
        _ => {}
    }
    let (code, extra, text) = {
        let mut files = at.files.lock().unwrap();
        let has = files.get(&file).map(|(g, _)| *g).unwrap_or(0);
        if write {
            if ask("ifGenerationMatch").is_some_and(|g| g != has.to_string()) {
                (412, String::new(), b"{}".to_vec())
            } else {
                let g = at.generation.fetch_add(1, Ordering::SeqCst) + 1;
                files.insert(file, (g, body));
                (200, String::new(), format!("{{\"generation\":\"{}\"}}", g).into_bytes())
            }
        } else if delete {
            match files.remove(&file) {
                Some(_) => (204, String::new(), Vec::new()),
                None => (404, String::new(), b"{}".to_vec()),
            }
        } else if file.is_empty() {
            let (under, from) = (ask("prefix").unwrap_or_default(), ask("startOffset").unwrap_or_default());
            let most = ask("maxResults").and_then(|n| n.parse().ok()).unwrap_or(1000);
            let items: Vec<String> = files.keys().filter(|n| n.starts_with(&under) && **n >= from).take(most).map(|n| format!("{{\"name\":\"{}\"}}", n)).collect();
            (200, String::new(), format!("{{\"items\":[{}]}}", items.join(",")).into_bytes())
        } else {
            match files.get(&file) {
                None => (404, String::new(), format!("No such object: restaurant/{}", file).into_bytes()),
                Some((g, _)) if ask("ifGenerationNotMatch") == Some(g.to_string()) => (304, String::new(), Vec::new()),
                Some((g, b)) => (200, format!("X-Goog-Generation: {}\r\n", g), b.clone()),
            }
        }
    };
    done(act);
    match act {
        Act::DoAndCut => {}
        Act::DoAndHang => hang(),
        _ => say(s, code, &extra, &text),
    }
}

fn say(mut s: TcpStream, code: u16, extra: &str, body: &[u8]) {
    let length = if code == 304 { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
    let _ = s.write_all(format!("HTTP/1.1 {} X\r\nConnection: close\r\n{}{}\r\n", code, extra, length).as_bytes()).and_then(|_| s.write_all(body));
}
