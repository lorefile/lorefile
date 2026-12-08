//! `lorefile serve --events-webhook <url>` (#74), the `webhook` feature only: each event for a host
//! POSTed as JSON to one URL, from a thread of its own fed by a bounded queue, so a slow or dead
//! receiver never holds up a request. No retries and nothing kept on disk (the issue leaves both
//! out): a POST that fails is dropped. When 1,000 events wait, the oldest goes, and the next POST
//! after that is one `events_dropped` event saying how many went. Each POST carries
//! `X-Lorefile-Delivery` and `X-Lorefile-Timestamp`; with `--events-secret-file` also
//! `X-Lorefile-Signature: sha256=<hex HMAC-SHA256 of "<timestamp>.<delivery>.<body>">`, so a
//! receiver can tell Lorefile's posts from anyone's and refuse an old one sent again. The URL is HTTPS, or HTTP to this machine; redirects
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

/// One POST: the body and its headers beside `Content-Type`. `Err` with why it failed.
pub type Post = Box<dyn Fn(&[u8], &[(&'static str, String)]) -> Result<(), String> + Send>;

/// The callback for `--events-webhook`, its thread started, and the start-up line's words.
pub fn start(url: &str, secret_file: Option<&Path>) -> Result<(Sink, String), String> {
    let shown = check_url(url)?;
    let secret = secret_file.map(read_secret).transpose()?;
    if secret.is_none() && !shown.starts_with("http://") {
        crate::notice(&format!("warn  --events-webhook posts to {} unsigned: anyone who knows the address can send it posts that look like Lorefile's; --events-secret-file signs them", shown));
    }
    let said = format!("posted to {} (--events-webhook{}), at most {} waiting, no retries", shown, if secret.is_some() { ", signed" } else { "" }, crate::ontology::grouped(QUEUE));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).max_redirects(0).http_status_as_error(false).user_agent(format!("lorefile/{}", env!("CARGO_PKG_VERSION"))).build().into();
    let target = url.to_string();
    let post: Post = Box::new(move |body: &[u8], headers: &[(&'static str, String)]| {
        let mut req = agent.post(target.as_str()).header("Content-Type", "application/json");
        for (k, v) in headers {
            req = req.header(*k, v.as_str());
        }
        match req.send(body) {
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(format!("the receiver answered {}", r.status().as_u16())),
            Err(e) => Err(e.to_string()),
        }
    });
    Ok((sink(post, secret, run_id()), said))
}

/// Eight hex characters for this run of the server: the first part of each delivery id, so ids
/// from two runs never meet.
fn run_id() -> String {
    let mut b = [0u8; 4];
    if getrandom::getrandom(&mut b).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        b = t.to_be_bytes();
    }
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

/// The headers one delivery carries (0.4.5 review, security 5): `X-Lorefile-Delivery`
/// (`<run>-<n>`, counting from 1 in each run, so a receiver can drop a repeat and see a gap),
/// `X-Lorefile-Timestamp` (Unix seconds when it was sent), and with a secret
/// `X-Lorefile-Signature: sha256=<hex>` over `<timestamp>.<delivery>.<body>`, so neither can be
/// changed and an old post can't be sent again as new.
pub fn headers(secret: Option<&[u8]>, run: &str, n: u64, timestamp: u64, body: &[u8]) -> Vec<(&'static str, String)> {
    let delivery = format!("{}-{}", run, n);
    let mut h = vec![("X-Lorefile-Delivery", delivery.clone()), ("X-Lorefile-Timestamp", timestamp.to_string())];
    if let Some(k) = secret {
        h.push(("X-Lorefile-Signature", signature(k, timestamp, &delivery, body)));
    }
    h
}

/// The callback, with a thread that sends what it queues through `post`.
pub fn sink(post: Post, secret: Option<Vec<u8>>, run: String) -> Sink {
    let queue = Arc::new(Queue { waiting: Mutex::new(Waiting { events: VecDeque::new(), dropped: 0, closed: false }), cond: Condvar::new() });
    let q = Arc::clone(&queue);
    let _ = std::thread::Builder::new().name("lorefile-webhook".into()).spawn(move || {
        let mut n: u64 = 0;
        // failed POSTs since the last that went through: one line when it starts, one when it ends
        let mut failing: u64 = 0;
        while let Some(e) = q.next() {
            let Ok(body) = serde_json::to_vec(&e) else { continue };
            n += 1;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            // no retries (#74): a POST that failed is dropped, and the server answers on
            match post(&body, &headers(secret.as_deref(), &run, n, now, &body)) {
                Err(why) => {
                    if failing == 0 {
                        crate::notice(&format!("warn  the webhook did not take a {} event ({}); later failures are counted, and said once it answers again", e.kind(), why));
                    }
                    failing += 1;
                }
                Ok(()) if failing > 0 => {
                    crate::notice(&format!("note  the webhook answers again; {} POST{} failed meanwhile and {} dropped", failing, if failing == 1 { "" } else { "s" }, if failing == 1 { "was" } else { "were" }));
                    failing = 0;
                }
                Ok(()) => {}
            }
        }
    });
    let feed = Feed(queue);
    Arc::new(move |e: &Event| feed.0.push(e))
}

/// `sha256=<hex>`: the HMAC-SHA256 with `key` of `<timestamp>.<delivery>.<body>`, as
/// `X-Lorefile-Signature` carries it.
pub fn signature(key: &[u8], timestamp: u64, delivery: &str, body: &[u8]) -> String {
    format!("sha256={}", hmac_hex(key, &[format!("{}.{}.", timestamp, delivery).as_bytes(), body]))
}

/// The HMAC-SHA256 of the parts, one after the other, in lower-case hex.
fn hmac_hex(key: &[u8], parts: &[&[u8]]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().iter().map(|b| format!("{:02x}", b)).collect()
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
    // read as the client reads it, so a mistyped address stops the start rather than every POST
    if ureq::http::Uri::try_from(url).is_err() || url.chars().any(char::is_whitespace) {
        return Err("--events-webhook's address can't be read as a URL (a space, or a character an address can't hold?)".into());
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
    crate::events::file_others_may_write(path).map_err(|e| format!("--events-secret-file {}: {}", path.display(), e))?;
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
    fn the_signature_is_hmac_sha256_over_timestamp_delivery_and_body() {
        // the HMAC itself, as RFC 4231 gives it (test cases 1 and 2)
        assert_eq!(hmac_hex(&[0x0b; 20], &[b"Hi There"]), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(hmac_hex(b"Jefe", &[b"what do", b" ya want for nothing?"]), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        // what a receiver checks: the signed text is `<timestamp>.<delivery>.<body>`
        let body = br#"{"kind":"proposal_created"}"#;
        let sig = signature(b"k", 1765190400, "a1b2c3d4-7", body);
        assert_eq!(sig, format!("sha256={}", hmac_hex(b"k", &[br#"1765190400.a1b2c3d4-7.{"kind":"proposal_created"}"#])));
        // the same body sent again later, or as another delivery, no longer verifies
        assert_ne!(sig, signature(b"k", 1765190401, "a1b2c3d4-7", body));
        assert_ne!(sig, signature(b"k", 1765190400, "a1b2c3d4-8", body));
        let h = headers(Some(b"k"), "a1b2c3d4", 7, 1765190400, body);
        assert_eq!(h, vec![("X-Lorefile-Delivery", "a1b2c3d4-7".to_string()), ("X-Lorefile-Timestamp", "1765190400".to_string()), ("X-Lorefile-Signature", sig)]);
        assert_eq!(headers(None, "a1b2c3d4", 1, 9, body).len(), 2, "unsigned: the delivery and the time only");
        assert_eq!(run_id().len(), 8);
    }

    #[test]
    fn the_address_is_https_or_this_machine_and_is_shown_without_its_path() {
        assert_eq!(check_url("https://hooks.example.com/services/T0/B0/SECRET?x=1").unwrap(), "https://hooks.example.com");
        assert_eq!(check_url("http://127.0.0.1:8080/hook").unwrap(), "http://127.0.0.1:8080");
        assert_eq!(check_url("http://[::1]:9/h").unwrap(), "http://[::1]:9");
        assert!(check_url("http://hooks.example.com/hook").unwrap_err().contains("https://"));
        assert!(check_url("https://user:pw@hooks.example.com/").unwrap_err().contains("--events-secret-file"));
        assert!(check_url("ftp://x/").is_err() && check_url("hooks.example.com").is_err() && check_url("https:///x").is_err());
        // found at start, not at every POST (0.4.5 review, security note)
        assert!(check_url("http://localhost:7864 /x").unwrap_err().contains("can't be read as a URL"));
    }

    #[test]
    fn a_stuck_receiver_holds_up_nobody_and_the_oldest_past_a_thousand_are_counted_once() {
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (gate, entered) = (Mutex::new(gate_rx), Mutex::new(entered_tx));
        let sent: Arc<Mutex<Vec<(Event, String)>>> = Arc::default();
        let s = sent.clone();
        let post: Post = Box::new(move |body: &[u8], headers: &[(&'static str, String)]| {
            let get = |k: &str| headers.iter().find(|(h, _)| *h == k).map(|(_, v)| v.clone()).unwrap();
            assert!(get("X-Lorefile-Signature").starts_with("sha256="));
            // the first POST hangs until the test lets it go: a receiver that does not answer
            if s.lock().unwrap().is_empty() {
                let _ = entered.lock().unwrap().send(());
                let _ = gate.lock().unwrap().recv();
            }
            let v: serde_json::Value = serde_json::from_slice(body).unwrap();
            let e = match v["kind"].as_str().unwrap() {
                "events_dropped" => crate::events::dropped(v["count"].as_u64().unwrap()),
                _ => crate::events::dismissed(v["id"].as_str().unwrap(), "Sam via page"),
            };
            s.lock().unwrap().push((e, get("X-Lorefile-Delivery")));
            Ok(())
        });
        let sink = sink(post, Some(b"secret".to_vec()), "run00001".into());
        sink(&crate::events::dismissed("p-0", "Sam via page"));
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        // the first is in the hung POST; 1,005 more wait: the 5 oldest go
        let t = std::time::Instant::now();
        for i in 1..=QUEUE + 5 {
            sink(&crate::events::dismissed(&format!("p-{}", i), "Sam via page"));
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
        assert!(matches!(&sent[0].0, Event::ProposalDismissed { id, .. } if id == "p-0"));
        assert!(matches!(sent[1].0, Event::EventsDropped { count: 5, .. }), "{:?}", sent[1]);
        assert!(matches!(&sent[2].0, Event::ProposalDismissed { id, .. } if id == "p-6"), "the oldest went: {:?}", sent[2]);
        assert!(matches!(&sent.last().unwrap().0, Event::ProposalDismissed { id, .. } if id == &format!("p-{}", QUEUE + 5)));
        // each delivery its own id, counting up in this run
        let ids: Vec<&str> = sent.iter().map(|(_, d)| d.as_str()).collect();
        assert_eq!((ids[0], ids[1], ids[QUEUE + 1]), ("run00001-1", "run00001-2", "run00001-1002"));
    }

    #[test]
    fn a_secret_file_is_read_without_its_line_end_and_an_empty_or_shared_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("lorefile-webhook-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s"), "abc\n").unwrap();
        std::fs::write(dir.join("e"), "\n").unwrap();
        assert_eq!(read_secret(&dir.join("s")).unwrap(), b"abc");
        assert!(read_secret(&dir.join("e")).unwrap_err().contains("empty"));
        assert!(read_secret(&dir.join("missing")).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("s"), std::fs::Permissions::from_mode(0o666)).unwrap();
            assert!(read_secret(&dir.join("s")).unwrap_err().contains("chmod 600"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
