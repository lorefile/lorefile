//! `lorefile serve --events-webhook <url>` (#74), the `webhook` feature only: each event for a host
//! POSTed as JSON to one URL, from a thread of its own fed by a bounded queue, so a slow or dead
//! receiver never holds up a request. No retries and nothing kept on disk (the issue leaves both
//! out): a POST that fails is dropped. When 1,000 events wait, the oldest goes, and the next POST
//! after that is one `events_dropped` event saying how many went. With `--events-secret-file`,
//! each POST carries `X-Lorefile-Signature: sha256=<hex HMAC-SHA256 of the body>`, so a receiver
//! can tell Lorefile's posts from anyone's. The URL is HTTPS, or HTTP to this machine; redirects
//! are not followed (a signed body goes to the address given, nowhere else), and the URL's path and
//! query are never printed (a receiver's secret is often in them).

use crate::api::Event;
use crate::events::Sink;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// At most this many events wait to be sent.
pub const QUEUE: usize = 1_000;

/// A POST gives up after this long.
const TIMEOUT: Duration = Duration::from_secs(10);

struct Waiting {
    events: VecDeque<Event>,
    dropped: u64,
    closed: bool,
}

struct Queue {
    waiting: Mutex<Waiting>,
    cond: Condvar,
}

impl Queue {
    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Add an event; when `QUEUE` already wait, the oldest goes and is counted.
    fn push(&self, e: &Event) {
        {
            let mut w = self.lock();
            if w.events.len() >= QUEUE {
                w.events.pop_front();
                w.dropped += 1;
            }
            w.events.push_back(e.clone());
        }
        self.cond.notify_one();
    }

    /// The next thing to send: the count of what was dropped first, if any; `None` once closed and empty.
    fn next(&self) -> Option<Event> {
        let mut w = self.lock();
        loop {
            if w.dropped > 0 {
                let n = std::mem::take(&mut w.dropped);
                return Some(crate::events::dropped(n));
            }
            if let Some(e) = w.events.pop_front() {
                return Some(e);
            }
            if w.closed {
                return None;
            }
            w = self.cond.wait(w).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// The sending end the callback holds: dropped, it lets the thread finish what waits and end.
struct Feed(Arc<Queue>);

impl Drop for Feed {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.cond.notify_all();
    }
}

/// One POST: the body and its signature header's value, if any. `Err` with why it failed.
pub type Post = Box<dyn Fn(&[u8], Option<&str>) -> Result<(), String> + Send>;

/// The callback for `--events-webhook`, its thread started, and the start-up line's words.
pub fn start(url: &str, secret_file: Option<&Path>) -> Result<(Sink, String), String> {
    let shown = check_url(url)?;
    let secret = secret_file.map(read_secret).transpose()?;
    let said = format!("posted to {} (--events-webhook{}), at most {} waiting, no retries", shown, if secret.is_some() { ", signed" } else { "" }, crate::ontology::grouped(QUEUE));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).max_redirects(0).http_status_as_error(false).user_agent(format!("lorefile/{}", env!("CARGO_PKG_VERSION"))).build().into();
    let target = url.to_string();
    let post: Post = Box::new(move |body: &[u8], sig: Option<&str>| {
        let mut req = agent.post(target.as_str()).header("Content-Type", "application/json");
        if let Some(s) = sig {
            req = req.header("X-Lorefile-Signature", s);
        }
        match req.send(body) {
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(format!("the receiver answered {}", r.status().as_u16())),
            Err(e) => Err(e.to_string()),
        }
    });
    Ok((sink(post, secret), said))
}

/// The callback, with a thread that sends what it queues through `post`.
pub fn sink(post: Post, secret: Option<Vec<u8>>) -> Sink {
    let queue = Arc::new(Queue { waiting: Mutex::new(Waiting { events: VecDeque::new(), dropped: 0, closed: false }), cond: Condvar::new() });
    let q = Arc::clone(&queue);
    let _ = std::thread::Builder::new().name("lorefile-webhook".into()).spawn(move || {
        while let Some(e) = q.next() {
            let Ok(body) = serde_json::to_vec(&e) else { continue };
            let sig = secret.as_deref().map(|k| signature(k, &body));
            // no retries (#74): a POST that failed is dropped, and the server answers on
            if let Err(why) = post(&body, sig.as_deref()) {
                crate::notice(&format!("warn  a webhook POST of a {} event failed: {}", e.kind(), why));
            }
        }
    });
    let feed = Feed(queue);
    Arc::new(move |e: &Event| feed.0.push(e))
}

/// `sha256=<hex>`: the HMAC-SHA256 of `body` with `key`, as `X-Lorefile-Signature` carries it.
pub fn signature(key: &[u8], body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(body);
    let bytes = mac.finalize().into_bytes();
    format!("sha256={}", bytes.iter().map(|b| format!("{:02x}", b)).collect::<String>())
}

/// The URL as the start-up line may show it (`https://hooks.example.com`): HTTPS, or HTTP to this
/// machine only; never with a user or password in it. Its path and query are left out.
pub fn check_url(url: &str) -> Result<String, String> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| "--events-webhook takes an address that starts https:// (or http:// to this machine)".to_string())?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("--events-webhook's address has a name or password before its host: put a shared secret in --events-secret-file instead".into());
    }
    let host = authority.strip_prefix('[').and_then(|h| h.split(']').next()).unwrap_or_else(|| authority.rsplit_once(':').map(|(h, _)| h).unwrap_or(authority));
    if host.is_empty() {
        return Err("--events-webhook's address has no host".into());
    }
    let here = matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1");
    match scheme.as_str() {
        "https" => {}
        "http" if here => {}
        "http" => return Err(format!("--events-webhook sends events over plain HTTP only to this machine; use https:// for {}", host)),
        _ => return Err("--events-webhook takes an address that starts https:// (or http:// to this machine)".into()),
    }
    Ok(format!("{}://{}", scheme, authority))
}

/// The shared secret from its file: its text without the line end. Refused when empty.
fn read_secret(path: &Path) -> Result<Vec<u8>, String> {
    let text = std::fs::read(path).map_err(|e| format!("--events-secret-file {}: {}", path.display(), e))?;
    let trimmed = text.strip_suffix(b"\r\n").or_else(|| text.strip_suffix(b"\n")).unwrap_or(&text).to_vec();
    if trimmed.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(format!("--events-secret-file {} is empty: put the shared secret in it", path.display()));
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_signature_is_hmac_sha256_as_rfc_4231_gives_it() {
        // RFC 4231, test cases 1 and 2
        assert_eq!(signature(&[0x0b; 20], b"Hi There"), "sha256=b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(signature(b"Jefe", b"what do ya want for nothing?"), "sha256=5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn the_address_is_https_or_this_machine_and_is_shown_without_its_path() {
        assert_eq!(check_url("https://hooks.example.com/services/T0/B0/SECRET?x=1").unwrap(), "https://hooks.example.com");
        assert_eq!(check_url("http://127.0.0.1:8080/hook").unwrap(), "http://127.0.0.1:8080");
        assert_eq!(check_url("http://[::1]:9/h").unwrap(), "http://[::1]:9");
        assert!(check_url("http://hooks.example.com/hook").unwrap_err().contains("https://"));
        assert!(check_url("https://user:pw@hooks.example.com/").unwrap_err().contains("--events-secret-file"));
        assert!(check_url("ftp://x/").is_err() && check_url("hooks.example.com").is_err() && check_url("https:///x").is_err());
    }

    #[test]
    fn a_stuck_receiver_holds_up_nobody_and_the_oldest_past_a_thousand_are_counted_once() {
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (gate, entered) = (Mutex::new(gate_rx), Mutex::new(entered_tx));
        let sent: Arc<Mutex<Vec<Event>>> = Arc::default();
        let s = sent.clone();
        let post: Post = Box::new(move |body: &[u8], sig: Option<&str>| {
            assert!(sig.is_some_and(|v| v.starts_with("sha256=")));
            // the first POST hangs until the test lets it go: a receiver that does not answer
            if s.lock().unwrap().is_empty() {
                let _ = entered.lock().unwrap().send(());
                let _ = gate.lock().unwrap().recv();
            }
            let v: serde_json::Value = serde_json::from_slice(body).unwrap();
            let e = match v["kind"].as_str().unwrap() {
                "events_dropped" => crate::events::dropped(v["count"].as_u64().unwrap()),
                _ => crate::events::dismissed(v["id"].as_str().unwrap(), "Sam", false),
            };
            s.lock().unwrap().push(e);
            Ok(())
        });
        let sink = sink(post, Some(b"secret".to_vec()));
        sink(&crate::events::dismissed("p-0", "Sam", false));
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        // the first is in the hung POST; 1,005 more wait: the 5 oldest go
        let t = std::time::Instant::now();
        for i in 1..=QUEUE + 5 {
            sink(&crate::events::dismissed(&format!("p-{}", i), "Sam", false));
        }
        assert!(t.elapsed() < Duration::from_secs(2), "queueing never waits for the receiver");
        gate_tx.send(()).unwrap();
        drop(sink);
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while sent.lock().unwrap().len() < QUEUE + 2 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), QUEUE + 2, "the first, one count, then the thousand kept");
        assert!(matches!(&sent[0], Event::ProposalDismissed { id, .. } if id == "p-0"));
        assert!(matches!(sent[1], Event::EventsDropped { count: 5, .. }), "{:?}", sent[1]);
        assert!(matches!(&sent[2], Event::ProposalDismissed { id, .. } if id == "p-6"), "the oldest went: {:?}", sent[2]);
        assert!(matches!(sent.last().unwrap(), Event::ProposalDismissed { id, .. } if id == &format!("p-{}", QUEUE + 5)));
    }

    #[test]
    fn a_secret_file_is_read_without_its_line_end_and_an_empty_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("lorefile-webhook-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s"), "abc\n").unwrap();
        std::fs::write(dir.join("e"), "\n").unwrap();
        assert_eq!(read_secret(&dir.join("s")).unwrap(), b"abc");
        assert!(read_secret(&dir.join("e")).unwrap_err().contains("empty"));
        assert!(read_secret(&dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
