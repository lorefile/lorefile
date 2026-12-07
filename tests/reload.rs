//! #39: a space's files changed from outside are seen by the next request, even an edit that keeps
//! the size with an older time, and a change in a space it uses; over stdio the first tool answer
//! after one says so in a second `content` item; over HTTP (#61) an answer in a session
//! (`Mcp-Session-Id`) says the same, once, in the same words, and one without a session reads the
//! files as they are and says nothing more; and the note names nothing private.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// The note's words, as `mcp::CHANGED_OUTSIDE` says them.
const CHANGED_OUTSIDE: &str = "Note: this space's files changed on disk since your last call (they were edited outside this session). This answer reads the files as they are now. What you read earlier, such as a summary or a description, may be out of date: call `summary` again if you rely on it.";

/// The private fixture's names (tests/private.rs): none may reach an answer without include_private.
const PRIVATE_NAMES: [&str; 9] = ["Patron", "hourly_secret", "patrons must be vetted", "rate stays under the cap", "bill_quietly", "margin_secret", "secret_quote", "for_payer", "school run"];

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("lorefile-reload-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hours_ago(h: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(h * 3600)
}

/// Write a file and set its modified time, as a sync tool that keeps times does.
fn write_at(path: &Path, text: &str, t: SystemTime) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, text).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

fn product(text: &str) -> String {
    format!("entity: Product\ndescription: {}\nproperties:\n  product_id: {{ type: string, key: true, description: The product's code. }}\n", text)
}

/// Acme Shop: a product whose description says what a drop is, in a file older than the manifest.
fn shop(root: &Path) -> PathBuf {
    let dir = root.join("shop");
    write_at(&dir.join("types/product.yaml"), &product("A drop is a product launch."), hours_ago(30));
    write_at(&dir.join("ontology.yaml"), "name: shop\nformat: 5\ndescription: Acme Shop.\n", hours_ago(1));
    dir
}

/// The edit the other laptop made: the same number of bytes, yesterday's time, and another file
/// still the folder's newest.
fn same_size_older_edit(dir: &Path) {
    let before = fs::metadata(dir.join("types/product.yaml")).unwrap().len();
    write_at(&dir.join("types/product.yaml"), &product("A drop is a timed discount."), hours_ago(24));
    assert_eq!(fs::metadata(dir.join("types/product.yaml")).unwrap().len(), before, "the same size");
}

#[test]
fn the_next_call_sees_a_same_size_edit_with_an_older_time() {
    let s = Scratch::new("same-size");
    let dir = shop(&s.0);
    let mut a = Agent::start(&dir);
    let (first, error) = a.contents("describe", json!({ "name": "Product" }));
    assert!(!error && first.len() == 1 && first[0].contains("a product launch"), "{:?}", first);
    same_size_older_edit(&dir);
    let (next, error) = a.contents("describe", json!({ "name": "Product" }));
    assert!(!error, "{:?}", next);
    assert!(next[0].contains("a timed discount") && !next[0].contains("a product launch"), "the edit is read: {}", next[0]);
    assert_eq!(next.len(), 2, "{:?}", next);
    assert_eq!(next[1], CHANGED_OUTSIDE);
    let (after, _) = a.contents("describe", json!({ "name": "Product" }));
    assert_eq!(after.len(), 1, "said once: {:?}", after);
    assert!(after[0].contains("a timed discount"));
}

#[test]
fn the_first_call_and_the_sessions_own_saves_carry_no_note() {
    let s = Scratch::new("own-saves");
    let dir = shop(&s.0);
    let mut a = Agent::start_with(&dir, &["--allow-edit"]);
    let (first, _) = a.contents("summary", json!({}));
    assert_eq!(first.len(), 1, "a first read is no change: {:?}", first);
    let (saved, error) = a.contents("propose_patch", json!({ "op": "add_term", "term": "drop", "means": "Product", "description": "A timed discount on one product.", "reason": "What the team calls it." }));
    assert!(!error && saved.len() == 1, "{:?}", saved);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).is_ok_and(|g| g.contains("drop")), "written: {:?}", saved);
    for tool in ["summary", "describe"] {
        let (after, _) = a.contents(tool, json!({ "name": "Product" }));
        assert_eq!(after.len(), 1, "this session's own save is not outside: {:?}", after);
    }
}

#[test]
fn a_change_in_a_used_space_is_seen() {
    let s = Scratch::new("used");
    let thing = |text: &str| format!("entity: Thing\ndescription: {}\nproperties:\n  thing_id: {{ type: string, key: true, description: The id. }}\n", text);
    write_at(&s.0.join("base/ontology.yaml"), "name: base\nformat: 5\n", hours_ago(9));
    write_at(&s.0.join("base/types/thing.yaml"), &thing("A thing from the base."), hours_ago(9));
    write_at(&s.0.join("shop/ontology.yaml"), "name: shop\nformat: 5\nuses:\n  - space: base\n", hours_ago(1));
    let mut a = Agent::start(&s.0.join("shop"));
    let (first, error) = a.contents("describe", json!({ "name": "Thing" }));
    assert!(!error && first.len() == 1 && first[0].contains("A thing from the base."), "{:?}", first);
    write_at(&s.0.join("base/types/thing.yaml"), &thing("A THING from the base."), hours_ago(20));
    let (next, _) = a.contents("describe", json!({ "name": "Thing" }));
    assert!(next[0].contains("A THING from the base."), "{:?}", next);
    assert_eq!(next.get(1).map(String::as_str), Some(CHANGED_OUTSIDE), "{:?}", next);
}

// ---------------- over HTTP ----------------

struct Serve(Child);
impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn post(port: u16, msg: &Json) -> Json {
    post_in(port, msg, None).0
}

/// POST one message, in the session `session` if given; the reply and the `Mcp-Session-Id` it sent.
fn post_in(port: u16, msg: &Json, session: Option<&str>) -> (Json, Option<String>) {
    let body = msg.to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let sid = session.map(|v| format!("Mcp-Session-Id: {}\r\n", v)).unwrap_or_default();
    let req = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{}Content-Length: {}\r\n\r\n{}", port, sid, body.len(), body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (String::new(), body);
        while let Some((size, after)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 || after.len() < n {
                break;
            }
            out.push_str(&after[..n]);
            rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
        }
        out
    } else {
        body.to_string()
    };
    let reply = serde_json::from_str(&body).unwrap_or_else(|e| panic!("not JSON ({}): {}\n{}", e, head, body));
    let sid = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("mcp-session-id")).map(|(_, v)| v.trim().to_string()));
    (reply, sid)
}

/// What `initialize` says about list changes: over HTTP the resources' (a session's stream says
/// when they change, #61), never the tools' (a token's set cannot change in place); over stdio neither.
fn says_list_changes(init: &Json, resources: bool) {
    let caps = &init["result"]["capabilities"];
    assert_eq!(caps["tools"]["listChanged"], json!(false), "{}", init);
    assert_eq!(caps["resources"]["listChanged"], json!(resources), "{}", init);
    assert_eq!(caps["resources"]["subscribe"], json!(false), "{}", init);
}

fn serve_on(dir: &Path, port: u16) -> Serve {
    let srv = Serve(Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--no-examples", "--no-auth", "--dir", dir.to_str().unwrap(), "--port", &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    srv
}

fn init_msg() -> Json {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "reload-test", "version": "1" } } })
}

fn describe_msg() -> Json {
    json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Product" } } })
}

#[test]
fn http_in_a_session_says_it_once_in_the_same_words() {
    let port = 7972;
    let s = Scratch::new("http");
    let dir = shop(&s.0);
    let srv = serve_on(&dir, port);
    let (init, sid) = post_in(port, &init_msg(), None);
    says_list_changes(&init, true);
    let sid = sid.expect("initialize gives every caller a session");
    let (first, _) = post_in(port, &describe_msg(), Some(&sid));
    let items = first["result"]["content"].as_array().unwrap();
    assert!(items.len() == 1 && items[0]["text"].as_str().unwrap_or("").contains("a product launch"), "a first read is no change: {}", first);
    same_size_older_edit(&dir);
    let (next, _) = post_in(port, &describe_msg(), Some(&sid));
    let items = next["result"]["content"].as_array().unwrap();
    assert!(items[0]["text"].as_str().unwrap().contains("a timed discount"), "the files as they are: {}", next);
    assert_eq!(items.len(), 2, "{}", next);
    assert_eq!(items[1]["text"], json!(CHANGED_OUTSIDE), "the stdio note, word for word: one constant, two transports");
    let (after, _) = post_in(port, &describe_msg(), Some(&sid));
    assert_eq!(after["result"]["content"].as_array().unwrap().len(), 1, "said once: {}", after);
    drop(srv);
    // stdio sends no notifications, so it says no list changes
    let mut a = Agent::start(&dir);
    says_list_changes(&a.rpc("initialize", init_msg()["params"].clone()), false);
}

#[test]
fn http_without_a_session_says_nothing_more() {
    let port = 7976;
    let s = Scratch::new("http-none");
    let dir = shop(&s.0);
    let _srv = serve_on(&dir, port);
    // the client never echoes the session id it was given: there is no last call to compare with
    let (_, sid) = post_in(port, &init_msg(), None);
    assert!(sid.is_some());
    let first = post(port, &describe_msg());
    assert!(first["result"]["content"][0]["text"].as_str().unwrap_or("").contains("a product launch"), "{}", first);
    same_size_older_edit(&dir);
    let next = post(port, &describe_msg());
    let items = next["result"]["content"].as_array().unwrap();
    assert_eq!(items.len(), 1, "no session, no note: {}", next);
    assert!(items[0]["text"].as_str().unwrap().contains("a timed discount"), "but it reads the files as they are: {}", next);
}

#[test]
fn http_a_note_waits_for_the_next_tool_answer_and_a_save_of_its_own_is_none() {
    let port = 7977;
    let s = Scratch::new("http-wait");
    let dir = shop(&s.0);
    let srv = Serve(Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--no-examples", "--no-auth", "--allow-edit", "--no-commit-edits", "--dir", dir.to_str().unwrap(), "--port", &port.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let (_, sid) = post_in(port, &init_msg(), None);
    let sid = sid.unwrap();
    post_in(port, &describe_msg(), Some(&sid));
    // its own save, written, is not outside
    let patch = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "drop", "means": "Product", "description": "A timed discount on one product.", "reason": "What the team calls it." } } });
    let (saved, _) = post_in(port, &patch, Some(&sid));
    assert_eq!(saved["result"]["content"].as_array().unwrap().len(), 1, "{}", saved);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).is_ok_and(|g| g.contains("drop")), "written: {}", saved);
    let (after, _) = post_in(port, &describe_msg(), Some(&sid));
    assert_eq!(after["result"]["content"].as_array().unwrap().len(), 1, "this session's own save is not outside: {}", after);
    // an outside edit read by a resource read: the note waits for the next tool answer
    same_size_older_edit(&dir);
    let (read, _) = post_in(port, &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": "ontology://summary" } }), Some(&sid));
    assert!(read["result"]["contents"].is_array(), "{}", read);
    let (next, _) = post_in(port, &describe_msg(), Some(&sid));
    let items = next["result"]["content"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{}", next);
    assert_eq!(items[1]["text"], json!(CHANGED_OUTSIDE));
    drop(srv);
}

#[test]
fn the_note_names_nothing_private() {
    let s = Scratch::new("private");
    let dir = s.0.join("consultant");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/private"), &dir);
    let mut a = Agent::start(&dir);
    let (first, _) = a.contents("describe", json!({ "name": "Engagement" }));
    assert_eq!(first.len(), 1, "{:?}", first);
    // the owner edits the private file from outside
    let path = dir.join("private/glossary.yaml");
    let text = fs::read_to_string(&path).unwrap().replace("No calls on Mondays before 9:30.", "No calls on Fridays after 16:00.");
    write_at(&path, &text, hours_ago(48));
    let r = a.rpc("tools/call", json!({ "name": "describe", "arguments": { "name": "Engagement" } }));
    let items = r["result"]["content"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{}", r);
    assert_eq!(items[1]["text"], json!(CHANGED_OUTSIDE), "the note is the constant, word for word");
    let all = r.to_string();
    for name in PRIVATE_NAMES.iter().chain(&["private/glossary", "Fridays", "Mondays"]) {
        assert!(!all.contains(name), "{} in {}", name, all);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}
