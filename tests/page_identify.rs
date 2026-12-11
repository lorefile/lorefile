//! The page trusts the sign-in of the app that runs Lorefile inside it (#113). The app's hook
//! (`ServeOptions::identify`) is asked about page requests too: a request it answers is that person,
//! whatever the browser types or sends, with the level the app gave them. Each test plays a browser
//! that holds only the app's own session cookie (made up: `acme_session=<name>:<level>`), and tries
//! the ways around each rule too. The spaces are made up, each in a folder of its own.
#![cfg(feature = "serve")]

use lorefile::{HostCaller, ServeOptions, Server, TokenLevel, Verified};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LOGIN: &str = "page-identify-login-0123456789abcdefghijklmn";
const AGENT: &str = "page-identify-agent-0123456789abcdefghijklmn";
const GLOSSARY: &str = "terms:\n  - term: server\n    means: Employee\n";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A folder of its own, removed when dropped.
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-page-identify-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(&top).unwrap();
    Folder(top)
}

/// A restaurant's HR space at `<folder>/hr`, with a history of its own when `history`, so people's
/// edits go on their drafts.
fn restaurant(f: &Folder, history: bool) -> PathBuf {
    let dir = f.0.join("hr");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\ndescription: A restaurant's people and shifts.\n").unwrap();
    fs::write(dir.join("types/shift.yaml"), "entity: Shift\ndescription: One person's hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number in the staff app. }\n").unwrap();
    fs::write(dir.join("glossary.yaml"), GLOSSARY).unwrap();
    if history {
        git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "first"]);
    }
    dir
}

/// What the hook saw: each request's method, path and `Cookie` header.
type Seen = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

/// The app's sign-in: its own session cookie names the person and their level on the page; on `/mcp`,
/// its own header names an agent. Everything else is `None`.
fn app_options(seen: &Seen) -> ServeOptions {
    let log = Arc::clone(seen);
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).identify(move |req| {
        let cookie = req.header("Cookie").map(str::to_string);
        log.lock().unwrap().push((req.method().to_string(), req.path().to_string(), cookie.clone()));
        if req.path().ends_with("/mcp") {
            let agent = req.header("X-Acme-Agent")?;
            return Some(HostCaller::new(Verified::new(agent, "acme-sign-in").ok()?, TokenLevel::Propose));
        }
        let session = cookie?.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        let (name, level) = session.split_once(':')?;
        let level = match level {
            "read" => TokenLevel::Read,
            "propose" => TokenLevel::Propose,
            _ => TokenLevel::Direct,
        };
        Some(HostCaller::new(Verified::new(name, "acme-sign-in").ok()?, level))
    })
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or(Json::String(self.body.clone()))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
    }
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    Resp { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, body: String::from_utf8_lossy(&whole).into_owned() }
}

/// A browser of the app: its session cookie, and whatever else it sends.
#[derive(Clone)]
struct Browser {
    addr: SocketAddr,
    cookie: String,
}

impl Browser {
    fn of(addr: SocketAddr, session: &str) -> Browser {
        Browser { addr, cookie: format!("theme=dark; acme_session={}", session) }
    }

    fn send(&self, method: &str, path: &str, more: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            if !more.iter().any(|(k, _)| *k == "X-Lorefile") {
                h.push(("X-Lorefile", "page"));
            }
        }
        h.extend_from_slice(more);
        let r = http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (r.status, r.json())
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, &[], None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn post(&self, path: &str, body: Json) -> (u16, Json) {
        self.send("POST", path, &[], Some(&body))
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.post(path, body);
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    fn word(&self, term: &str) -> (u16, Json) {
        self.post("/api/patch", json!({ "op": "add_term", "term": term, "means": "Shift" }))
    }

    fn accept(&self, id: &str) -> (u16, Json) {
        let seen = self.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
        self.post("/api/proposals/accept", json!({ "id": id, "seen": seen }))
    }
}

/// The page's own cookie for the login token, from following `login_url()` as a browser does.
fn owner_cookie(server: &Server) -> String {
    let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
    let r = http(server.addr(), "GET", &path, &[], "");
    assert_eq!(r.status, 303, "{}", r.head);
    r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string()
}

#[test]
fn the_page_opens_as_the_person_the_app_says_and_their_edit_says_so_in_history() {
    if !has_git() {
        return;
    }
    let f = folder("story");
    let dir = restaurant(&f, true);
    let seen: Seen = Arc::default();
    let server = Server::start(&dir, &app_options(&seen)).unwrap();
    let maya = Browser::of(server.addr(), "Maya:direct");
    // no Lorefile sign-in at all: the page and its API open, as Maya, and nobody types a name
    let (s, page) = maya.send("GET", "/", &[], None);
    assert!(s == 200 && page.as_str().is_some_and(|p| p.contains("<title>")), "{} {}", s, page);
    let auth = maya.get("/api/auth");
    assert_eq!((auth["signed_in"].as_bool(), auth["me"].as_str(), auth["owner"].as_bool(), auth["app_sign_in"].as_bool(), auth["level"].as_str()), (Some(true), Some("Maya"), Some(false), Some(true), Some("direct")), "{}", auth);
    // her word goes on her draft, whatever name the request carries
    let (s, r) = maya.send("POST", "/api/patch", &[("X-Lorefile-Me", "Sam")], Some(&json!({ "op": "add_term", "term": "rota", "means": "Shift", "by": "Sam" })));
    // (a draft of her own, never one a typed name or another person reaches: `drafts/host--maya-<mark>`)
    assert!(s == 200 && r["draft"]["branch"].as_str().is_some_and(|b| b.starts_with("drafts/host--maya-")) && r["by"].as_str() == Some("Maya via page"), "{}", r);
    let r = maya.ok("/api/draft/publish", json!({}));
    assert_eq!(r["by"].as_str(), Some("Maya via page"), "{}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%an"]), "Maya via page");
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("term: rota"));
    // the hook saw the app's cookie, never Lorefile's own
    for (_, _, cookie) in seen.lock().unwrap().iter() {
        assert!(cookie.as_deref().is_none_or(|c| !c.contains("lorefile-")), "{:?}", cookie);
    }
    server.stop().unwrap();
}

#[test]
fn sam_cannot_make_a_change_in_mayas_name_whatever_he_types_or_sends() {
    if !has_git() {
        return;
    }
    let f = folder("forged");
    let dir = restaurant(&f, true);
    let seen: Seen = Arc::default();
    let server = Server::start(&dir, &app_options(&seen)).unwrap();
    let addr = server.addr();
    let sam = Browser::of(addr, "Sam:direct");
    // Sam says he is Maya: in the header the page sends, in the body, both, and as a script would
    for (more, body) in [
        (vec![("X-Lorefile-Me", "Maya")], json!({ "op": "add_term", "term": "one", "means": "Shift" })),
        (vec![], json!({ "op": "add_term", "term": "two", "means": "Shift", "by": "Maya" })),
        (vec![("X-Lorefile-Me", "Maya")], json!({ "op": "add_term", "term": "three", "means": "Shift", "by": "Maya" })),
    ] {
        let (s, r) = sam.send("POST", "/api/patch", &more, Some(&body));
        assert!(s == 200 && r["draft"]["branch"].as_str().is_some_and(|b| b.starts_with("drafts/host--sam-")) && r["by"].as_str() == Some("Sam via page"), "{}", r);
    }
    assert_eq!(git(&dir, &["branch", "--list", "drafts/maya", "drafts/host--maya*"]), "", "Maya has no draft");
    // even holding the page's own login cookie, Sam is who the app says
    let owner = owner_cookie(&server);
    let both = Browser { addr, cookie: format!("{}; acme_session=Sam:direct", owner) };
    assert_eq!(both.get("/api/auth")["me"].as_str(), Some("Sam"));
    // the forged headers alone, with no session of the app's: nobody, and nothing opens
    for (k, v) in [("X-Lorefile-Me", "Maya"), ("X-Acme-Agent", "Maya"), ("Cookie", "acme_session_x=Maya:direct")] {
        let r = http(addr, "GET", "/api/summary", &[(k, v)], "");
        assert_eq!(r.status, 401, "{}: {}", k, r.body);
    }
    // a write with a bearer beside the app's session is refused: an AI app with a token can't accept on the page
    let bearer = format!("Bearer {}", AGENT);
    let (s, _) = sam.send("POST", "/api/patch", &[("Authorization", &bearer)], Some(&json!({ "op": "add_term", "term": "four", "means": "Shift" })));
    assert_eq!(s, 403);
    // and a write from another site is refused, as without the app
    let (s, _) = sam.send("POST", "/api/patch", &[("Origin", "https://elsewhere.example")], Some(&json!({ "op": "add_term", "term": "five", "means": "Shift" })));
    assert_eq!(s, 403);
    // the hook never saw Lorefile's cookie, though Sam sent it
    assert!(seen.lock().unwrap().iter().all(|(_, _, c)| c.as_deref().is_none_or(|c| !c.contains("lorefile-"))));
    server.stop().unwrap();
}

#[test]
fn a_read_only_person_sees_the_page_and_every_write_is_refused_with_a_sentence() {
    if !has_git() {
        return;
    }
    let f = folder("reader");
    let dir = restaurant(&f, true);
    let server = Server::start(&dir, &app_options(&Arc::default())).unwrap();
    let kim = Browser::of(server.addr(), "Kim:read");
    assert_eq!(kim.get("/api/auth")["level"].as_str(), Some("read"));
    assert!(kim.get("/api/summary")["stats"].is_object());
    let start = (git(&dir, &["rev-parse", "HEAD"]), git(&dir, &["status", "--porcelain"]), git(&dir, &["branch", "--list"]));
    for (method, path, body) in [
        ("POST", "/api/patch", json!({ "op": "add_term", "term": "rota", "means": "Shift" })),
        ("POST", "/api/edit", json!({ "file": "glossary.yaml", "content": "terms: []\n" })),
        ("POST", "/api/create", json!({ "kind": "entity", "name": "Tip", "content": "entity: Tip\n" })),
        ("DELETE", "/api/file?file=glossary.yaml", json!({})),
        ("POST", "/api/draft/publish", json!({})),
        ("POST", "/api/draft/ask", json!({})),
        ("POST", "/api/proposals/accept", json!({ "id": "p-1" })),
        ("POST", "/api/trust", json!({ "op": "accept", "kind": "word", "name": "server" })),
        ("POST", "/api/seen", json!({})),
        ("POST", "/api/people", json!({ "op": "add", "name": "Lee" })),
        ("POST", "/api/tool", json!({ "name": "propose_patch", "arguments": { "op": "add_term", "term": "x", "means": "Shift", "reason": "x" } })),
        ("POST", "/api/git/undo", json!({ "hash": "HEAD" })),
        ("POST", "/api/tokens", json!({ "app": "Claude" })),
        ("POST", "/api/spaces", json!({ "name": "other" })),
    ] {
        let (s, r) = kim.send(method, path, &[], Some(&body));
        assert_eq!(s, 403, "{} {}: {}", method, path, r);
        assert!(r["error"].as_str().is_some_and(|e| e.ends_with('.') && e.len() > 40), "a sentence: {} {}: {}", method, path, r);
        assert_eq!(r["app_sign_in"].as_bool(), Some(true), "{} {}: {}", method, path, r);
    }
    assert_eq!((git(&dir, &["rev-parse", "HEAD"]), git(&dir, &["status", "--porcelain"]), git(&dir, &["branch", "--list"])), start);
    // what reads by POST still answers
    let (s, r) = kim.post("/api/tool", json!({ "name": "summary", "arguments": {} }));
    assert_eq!(s, 200, "{}", r);
    server.stop().unwrap();
}

#[test]
fn with_a_required_review_mayas_change_waits_for_sams_accept_and_maya_cannot_accept_it() {
    if !has_git() {
        return;
    }
    let f = folder("review");
    let dir = restaurant(&f, true);
    let server = Server::start(&dir, &app_options(&Arc::default()).require_review(true)).unwrap();
    let addr = server.addr();
    let (maya, sam) = (Browser::of(addr, "Maya:direct"), Browser::of(addr, "Sam:direct"));
    assert_eq!(maya.get("/api/auth")["review_required"].as_bool(), Some(true));
    let (s, r) = maya.word("rota");
    assert!(s == 200 && r["draft"]["branch"].as_str().is_some_and(|b| b.starts_with("drafts/host--maya-")), "{}", r);
    let (s, r) = maya.post("/api/draft/publish", json!({}));
    assert_eq!((s, r["review_required"].as_bool()), (403, Some(true)), "{}", r);
    let asked = maya.ok("/api/draft/ask", json!({ "says": "What the rota app calls a shift." }));
    let id = asked["id"].as_str().unwrap_or_default().to_string();
    assert!(id.starts_with("draft-host--maya-"), "{}", asked);
    assert!(!asked["summary"].as_str().unwrap_or("").contains("Settings › Team"), "{}", asked);
    // not Maya, however she dresses the request
    let seen = maya.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
    for more in [vec![], vec![("X-Lorefile-Me", "Sam")]] {
        let (s, r) = maya.send("POST", "/api/proposals/accept", &more, Some(&json!({ "id": id, "seen": seen, "by": "Sam" })));
        assert_eq!((s, r["own"].as_bool()), (403, Some(true)), "{}", r);
    }
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("rota"));
    // Sam accepts it: main has it, by Maya, accepted by Sam
    let (s, r) = sam.accept(&id);
    assert_eq!(s, 200, "{}", r);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("term: rota"));
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%cn"]), "Maya via page|Sam via page");
    // the owner, with the login token, accepts what somebody the app signed in asked about
    maya.word("tronc");
    maya.ok("/api/draft/ask", json!({}));
    let owner = Browser { addr, cookie: owner_cookie(&server) };
    let seen = owner.send("GET", &format!("/api/proposals/{}/review", id), &[("X-Lorefile-Me", "Dana")], None).1["fingerprint"].clone();
    let (s, r) = owner.send("POST", "/api/proposals/accept", &[("X-Lorefile-Me", "Dana")], Some(&json!({ "id": id, "seen": seen })));
    assert_eq!(s, 200, "{}", r);
    server.stop().unwrap();
}

#[test]
fn a_person_who_may_suggest_only_edits_on_a_draft_and_accepts_nothing() {
    if !has_git() {
        return;
    }
    let f = folder("suggest");
    let dir = restaurant(&f, true);
    let server = Server::start(&dir, &app_options(&Arc::default())).unwrap();
    let addr = server.addr();
    let (lee, sam) = (Browser::of(addr, "Lee:propose"), Browser::of(addr, "Sam:direct"));
    let auth = lee.get("/api/auth");
    assert_eq!((auth["level"].as_str(), auth["review_required"].as_bool()), (Some("propose"), Some(true)), "the page shows Ask for review, not Publish: {}", auth);
    let (s, r) = lee.word("rota");
    assert!(s == 200 && r["draft"]["branch"].as_str().is_some_and(|b| b.starts_with("drafts/host--lee-")), "{}", r);
    for (path, body) in [("/api/draft/publish", json!({})), ("/api/edit", json!({ "file": "types/shift.yaml", "to_private": true })), ("/api/seen", json!({})), ("/api/tool", json!({ "name": "propose_patch", "arguments": { "op": "add_term", "term": "x", "means": "Shift", "reason": "x" } }))] {
        let (s, r) = lee.post(path, body);
        assert_eq!((s, r["app_sign_in"].as_bool()), (403, Some(true)), "{}: {}", path, r);
    }
    let lees = lee.ok("/api/draft/ask", json!({}))["id"].as_str().unwrap_or_default().to_string();
    // Sam's draft waits too; Lee accepts nothing
    sam.word("tronc");
    let sams = sam.ok("/api/draft/ask", json!({}))["id"].as_str().unwrap_or_default().to_string();
    let (s, r) = lee.accept(&sams);
    assert_eq!((s, r["app_sign_in"].as_bool()), (403, Some(true)), "{}", r);
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("tronc"));
    // Sam accepts Lee's
    let (s, r) = sam.accept(&lees);
    assert_eq!(s, 200, "{}", r);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("term: rota"));
    server.stop().unwrap();
    // in a space with no history there is no draft to wait on: the edit is refused, not saved
    let f = folder("suggest-plain");
    let dir = restaurant(&f, false);
    let server = Server::start(&dir, &app_options(&Arc::default())).unwrap();
    let (s, r) = Browser::of(server.addr(), "Lee:propose").word("rota");
    assert_eq!(s, 403, "{}", r);
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), GLOSSARY);
    server.stop().unwrap();
}

#[test]
fn none_goes_on_to_lorefiles_own_sign_in_and_the_hook_is_asked_once_per_request() {
    let f = folder("none");
    let dir = restaurant(&f, false);
    let seen: Seen = Arc::default();
    let server = Server::start(&dir, &app_options(&seen)).unwrap();
    let addr = server.addr();
    // no session of the app's: the page's own sign-in, as without a hook
    let r = http(addr, "GET", "/api/auth", &[], "");
    assert_eq!((r.json()["signed_in"].as_bool(), r.json().get("app_sign_in")), (Some(false), None), "{}", r.body);
    assert_eq!(http(addr, "GET", "/api/summary", &[], "").status, 401);
    let owner = owner_cookie(&server);
    let auth = http(addr, "GET", "/api/auth", &[("Cookie", &owner)], "").json();
    assert_eq!((auth["owner"].as_bool(), auth.get("app_sign_in")), (Some(true), None), "{}", auth);
    // one request, one question, a write's included (its body read, its sender looked up again)
    let maya = Browser::of(addr, "Maya:direct");
    for (method, path, body) in [("GET", "/api/summary", None), ("POST", "/api/edit", Some(json!({ "file": "glossary.yaml", "content": format!("{}  - term: rota\n    means: Shift\n", GLOSSARY) })))] {
        let before = seen.lock().unwrap().len();
        let (s, r) = maya.send(method, path, &[], body.as_ref());
        assert_eq!(s, 200, "{} {}: {}", method, path, r);
        assert_eq!(seen.lock().unwrap().len(), before + 1, "{} {}", method, path);
    }
    assert_eq!(git(&dir, &["log", "-1"]), "", "no history here");
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("term: rota"));
    // Maya's Sign out is the app's: Lorefile's ends only its own cookie, and the owner stays signed in
    let (s, r) = maya.post("/api/logout", json!({}));
    assert_eq!((s, r["every_browser_signed_out"].as_bool()), (200, Some(false)), "{}", r);
    assert_eq!(http(addr, "GET", "/api/summary", &[("Cookie", &owner)], "").status, 200);
    server.stop().unwrap();
    // without a hook, the page answers no app's sign-in, whatever the browser sends
    let server = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap();
    let r = http(server.addr(), "GET", "/api/auth", &[("Cookie", "acme_session=Maya:direct")], "");
    assert_eq!((r.json()["signed_in"].as_bool(), r.json().get("app_sign_in")), (Some(false), None), "{}", r.body);
    server.stop().unwrap();
}

#[test]
fn the_spaces_the_app_gives_hold_on_the_page() {
    let f = folder("spaces");
    for (id, entity) in [("acme-blog", "Post"), ("acme-shop", "Order")] {
        let d = f.0.join(id);
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        fs::write(d.join("types/thing.yaml"), format!("entity: {}\ndescription: One of this client's.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n", entity)).unwrap();
    }
    let opts = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).identify(|req| req.header("Cookie").filter(|c| c.contains("acme_session=")).and_then(|_| Some(HostCaller::new(Verified::new("Maya", "acme-sign-in").ok()?, TokenLevel::Direct).spaces(["acme-blog"]))));
    let server = Server::start(&f.0, &opts).unwrap();
    let maya = Browser::of(server.addr(), "Maya");
    let list = maya.get("/api/spaces");
    let ids: Vec<&str> = list["spaces"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
    assert_eq!((ids, list["default"].as_str(), list["can_create"].as_bool()), (vec!["acme-blog"], Some("acme-blog"), Some(false)), "{}", list);
    assert_eq!(maya.send("GET", "/s/acme-shop/api/summary", &[], None).0, 404);
    assert_eq!(maya.get("/s/acme-blog/api/summary")["space"]["id"].as_str(), Some("acme-blog"));
    let (s, r) = maya.post("/api/spaces", json!({ "name": "acme-new" }));
    assert_eq!((s, r["app_sign_in"].as_bool()), (403, Some(true)), "{}", r);
    server.stop().unwrap();
}

#[test]
fn auth_spaces_and_logout_answer_under_a_spaces_prefix_and_on_their_old_paths() {
    let f = folder("prefix");
    let dir = restaurant(&f, false);
    let server = Server::start(&dir, &app_options(&Arc::default())).unwrap();
    let maya = Browser::of(server.addr(), "Maya:direct");
    for prefix in ["", "/s/hr"] {
        assert_eq!(maya.get(&format!("{}/api/auth", prefix))["me"].as_str(), Some("Maya"), "{}", prefix);
        assert_eq!(maya.get(&format!("{}/api/spaces", prefix))["spaces"][0]["id"].as_str(), Some("hr"), "{}", prefix);
        let (s, r) = maya.post(&format!("{}/api/logout", prefix), json!({}));
        assert_eq!(s, 200, "{}: {}", prefix, r);
    }
    // the page asks for each of them under its own prefix, as it asks for everything else
    let page = include_str!("../src/ui/index.html");
    for call in ["api(B + '/api/auth')", "api(B + '/api/spaces')", "fetch(B + '/api/logout'"] {
        assert!(page.contains(call), "{}", call);
    }
    for old in ["api('/api/auth')", "api('/api/spaces')", "fetch('/api/logout'"] {
        assert!(!page.contains(old), "{}", old);
    }
    server.stop().unwrap();
}
