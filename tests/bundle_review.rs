//! 0.4.16, with the real program: two glitches seen live on 0.4.15, after an AI sent a bundle with `replaces`
//! that keys two entities and drops the links that connected nothing.
//!
//! * Its title: Needs you said "Bundle of 3 files", the review's heading the same, and the review's headline,
//!   History and the Accept commit "An agent wants to remove Business revenue daily defined by contract …", the
//!   first removal it found. Now a bundle is headlined like any suggestion of several changes, the same on its
//!   card, its review, and the Accept commit: "… suggests 3 changes: …", and its card says it removes something.
//! * After Accept: the review answered "There is no proposal …" when its record could not be read just then, and a
//!   bundle's accepted review never offered Undo. Now a record that can't be read is a 503 that says so (the page
//!   asks again), and an accepted bundle's review offers Undo as any accepted suggestion's does.
//!
//! The space is tests/fixtures/agency-onboarding/before (every name made up).
#![cfg(all(unix, feature = "cli"))]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

/// A folder of spaces holding the made-up agency space as `acme`.
fn spaces(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lorefile-bundle-review-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agency-onboarding/before"), &root.join("acme"));
    root
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(root: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} /s/acme{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nX-Lorefile-Me: Sam\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\nX-Lorefile: page\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&bytes) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

/// The body of a chunked reply, put back together from the reply's raw bytes. The chunks are joined as
/// bytes before they are read as text, so a chunk that ends inside a character (a long answer with "…"
/// or "·" in it) never breaks the text.
fn dechunk(reply: &[u8]) -> String {
    let start = reply.windows(4).position(|w| w == b"\r\n\r\n").map_or(reply.len(), |i| i + 4);
    let (mut out, mut rest) = (Vec::new(), &reply[start..]);
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An AI over stdio, named as it says it is: the tool answers' texts.
fn agent(root: &Path, client: &str, calls: &[(&str, Json)]) -> Vec<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":client,"version":"1"}}})).unwrap();
        for (i, (name, args)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().skip(1).map(|l| serde_json::from_str::<Json>(l).unwrap()["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()).collect()
}

fn queued(text: &str) -> String {
    let j: Json = serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON: {}", text));
    j["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", text)).to_string()
}

/// An entity's file with its `relationships:` block taken out and `field` made its key.
fn keyed_without_links(text: &str, field: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        if line.starts_with("relationships:") {
            skipping = true;
            continue;
        }
        if skipping && (line.starts_with(' ') || line.is_empty()) {
            continue;
        }
        skipping = false;
        out.push_str(line);
        out.push('\n');
    }
    out.replace(&format!("  {}: date\n", field), &format!("  {}:\n    type: date\n    key: true\n", field))
}

/// The live case: a first bundle, then the corrected one sent with `replaces`, which keys two entities and drops
/// the links that connected nothing. Its id.
fn corrected_bundle(root: &Path) -> String {
    let dir = root.join("acme");
    let brand = fs::read_to_string(dir.join("types/brand.yaml")).unwrap();
    let first = vec![json!({ "file": "types/brand.yaml", "content": format!("{}\n", brand.trim_end()) })];
    let r = agent(root, "ChatGPT", &[("propose_bundle", json!({ "space": "acme", "files": first, "reason": "First try." }))]);
    let first_id = queued(&r[0]);
    let spend = keyed_without_links(&fs::read_to_string(dir.join("types/media_spend_daily.yaml")).unwrap(), "date");
    let revenue = keyed_without_links(&fs::read_to_string(dir.join("types/business_revenue_daily.yaml")).unwrap(), "date");
    let files = json!([
        { "file": "types/brand.yaml", "content": format!("{}\n", brand.trim_end()) },
        { "file": "types/media_spend_daily.yaml", "content": spend },
        { "file": "types/business_revenue_daily.yaml", "content": revenue },
    ]);
    let r = agent(root, "ChatGPT", &[("propose_bundle", json!({ "space": "acme", "files": files, "reason": "Keys, and no link that connects nothing.", "replaces": first_id }))]);
    queued(&r[0])
}

#[test]
fn a_bundle_is_headlined_like_any_suggestion_on_its_card_its_review_and_its_accept() {
    if !has_git() {
        return;
    }
    let root = spaces("headline");
    let srv = serve(&root, 7891);
    let id = corrected_bundle(&root);

    let (st, rv) = http(7891, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(st, 200, "{}", rv);
    let head = rv["headline"].as_str().unwrap().to_string();
    let n = rv["total"].as_u64().unwrap();
    assert!(n > 1, "{}", rv);
    // the rule for several changes: who, how many, what about; never the first removal as if it were all of it
    assert!(head.contains(&format!(" suggests {} changes, including 2 removals: ", n)), "{}", head);
    assert!(!head.contains("wants to remove") && !head.starts_with("Bundle"), "{}", head);
    assert!(head.find("Media spend daily").is_some_and(|i| head.find(" defined by ").map(|j| i < j).unwrap_or(true)), "entities before links: {}", head);

    // its card on Needs you and Agents: the same headline, and that it removes something
    let (_, pr) = http(7891, "GET", "/api/proposals", None);
    let card = &pr["cards"][&id];
    assert_eq!(card["headline"].as_str(), Some(head.as_str()), "{}", card);
    assert!(card["chips"].as_array().unwrap().iter().any(|c| c == "removes"), "{}", card);
    assert!(card["tally"]["removes"].as_u64().unwrap() >= 2, "{}", card);

    // Accept: the commit says the same; the review then reads back accepted, with Undo
    let (st, ok) = http(7891, "POST", "/api/proposals/accept", Some(&json!({ "id": id, "seen": rv["fingerprint"], "fixes": [] })));
    assert_eq!(st, 200, "{}", ok);
    assert_eq!(ok["written"], true, "{}", ok);
    let subject = Command::new("git").arg("-C").arg(root.join("acme")).args(["log", "-1", "--format=%s"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&subject.stdout).trim(), format!("Accept: {}", head));
    let (st, after) = http(7891, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(st, 200, "{}", after);
    assert_eq!((after["status"].as_str(), after["large"].as_bool()), (Some("accepted"), Some(true)), "{}", after);
    assert_eq!(after["headline"].as_str(), Some(head.as_str()), "the same headline after Accept");
    assert_eq!(after["take_back"]["possible"], true, "an accepted bundle offers Undo: {}", after["take_back"]);
    assert!(after["take_back"]["undo"].is_string(), "{}", after["take_back"]);
    // and Undo does it: the files go back, and the bundle waits again
    let (st, undone) = http(7891, "POST", "/api/proposals/take_back", Some(&json!({ "id": id })));
    assert_eq!(st, 200, "{}", undone);
    let (_, again) = http(7891, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(again["status"], "pending", "{}", again);
    let subject = Command::new("git").arg("-C").arg(root.join("acme")).args(["log", "-1", "--format=%s"]).output().unwrap();
    assert!(String::from_utf8_lossy(&subject.stdout).starts_with("Undo"), "{}", String::from_utf8_lossy(&subject.stdout));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_record_that_cant_be_read_just_now_is_never_said_as_missing() {
    if !has_git() {
        return;
    }
    let root = spaces("unread");
    let srv = serve(&root, 7892);
    let id = corrected_bundle(&root);
    let record = root.join(format!("acme/.lorefile/proposals/{}.json", id));
    assert!(record.exists());
    // a read that fails (here: a record the server may not open) is a 503 that says so, for the page to ask again
    fs::set_permissions(&record, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = fs::read_to_string(&record).is_err();
    let (st, j) = http(7892, "GET", &format!("/api/proposals/{}/review", id), None);
    fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
    if unreadable {
        assert_eq!(st, 503, "{}", j);
        assert_eq!(j["retry"], true, "{}", j);
        assert_eq!(j["error"], format!("Couldn't read suggestion {} just now.", id), "nothing of why, which stays in the log: {}", j);
        assert!(j.get("missing").is_none(), "{}", j);
    }
    // a saved copy that is damaged says so, and is not asked again
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, "{ not a suggestion").unwrap();
    let (st, j) = http(7892, "GET", &format!("/api/proposals/{}/review", id), None);
    fs::write(&record, text).unwrap();
    assert_eq!((st, j["damaged"].as_bool(), j.get("retry").is_none()), (500, Some(true), true), "{}", j);
    // read again: the review is there
    let (st, j) = http(7892, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(st, 200, "{}", j);
    // one that really isn't there is still said as that
    let (st, j) = http(7892, "GET", "/api/proposals/p-20000101-000000-1/review", None);
    assert_eq!((st, j["missing"].as_bool()), (404, Some(true)), "{}", j);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
