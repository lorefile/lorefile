//! My branch with an app's own sign-in (specs/2026-12-15-my-branch.md, decision 5): the app marks the AI apps a
//! person connected with `Verified::person_of(<its page's sign-in>)`, so the person's page and their ChatGPT
//! meet on one branch; a shared workspace token, which names no person, and a server that may not write keep
//! today's flow. Lorefile never guesses who a caller is. The app, its cookie and its people are made up.
#![cfg(feature = "serve")]

use lorefile::{HostCaller, ServeOptions, Server, TokenLevel, Verified};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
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
    let top = std::env::temp_dir().join(format!("lorefile-my-branch-host-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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


struct Resp {
    status: u16,
    body: String,
}

impl Resp {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or(Json::String(self.body.clone()))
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
    Resp { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), body: String::from_utf8_lossy(&whole).into_owned() }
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


    fn word(&self, term: &str) -> (u16, Json) {
        self.post("/api/patch", json!({ "op": "add_term", "term": term, "means": "Shift" }))
    }

}


/// The app's sign-in: `acme_session=<name>:<level>` is a person on the page (as `acme-sign-in`); on `/mcp`,
/// `X-Acme-Ai: <name>` is that person's ChatGPT (`<first>-via-chatgpt`, marked `person_of("acme-sign-in")`), and
/// `X-Acme-Shared: 1` the workspace's shared token, which is nobody.
fn app_options(edit: bool) -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(edit).identify(move |req| {
        if req.path().ends_with("/mcp") {
            if req.header("X-Acme-Shared").is_some() {
                return Some(HostCaller::new(Verified::new("workspace token", "acme-shared-token").ok()?, TokenLevel::Propose));
            }
            let name = req.header("X-Acme-Ai")?;
            let label = format!("{}-via-chatgpt", name.split(' ').next()?.to_ascii_lowercase());
            return Some(HostCaller::new(Verified::new(name, &label).ok()?.person_of("acme-sign-in").ok()?, TokenLevel::Propose));
        }
        let cookie = req.header("Cookie")?.to_string();
        let session = cookie.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        let (name, _) = session.split_once(':')?;
        Some(HostCaller::new(Verified::new(name, "acme-sign-in").ok()?, TokenLevel::Direct))
    })
}

fn tool(addr: SocketAddr, header: (&str, &str), name: &str, args: Json) -> Json {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
    let r = http(addr, "POST", "/mcp", &[header, ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &body);
    let j = r.json();
    serde_json::from_str(j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r.body))).unwrap_or_else(|_| json!({ "text": j["result"]["content"][0]["text"] }))
}

#[test]
fn a_persons_page_and_their_chatgpt_meet_on_one_branch() {
    if !has_git() {
        return;
    }
    let f = folder("meet");
    let dir = restaurant(&f, true);
    let server = Server::start(&dir, &app_options(true)).unwrap();
    let addr = server.addr();
    let priya = Browser::of(addr, "Priya Shah:direct");
    // Priya's page edit, then her ChatGPT's save: one branch
    assert_eq!(priya.word("rota").0, 200);
    let page = priya.get("/api/draft");
    let branch = page["branch"].as_str().unwrap().to_string();
    assert!(branch.starts_with("drafts/host--priya-shah-"), "{}", page);
    let said = tool(addr, ("X-Acme-Ai", "Priya Shah"), "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "One person's hours on one day, at one place.", "reason": "Priya said so in the chat" }));
    assert_eq!((said["saved_to"].as_str(), said["branch"].as_str(), said["unpublished"].as_u64()), (Some("your branch"), Some(branch.as_str()), Some(2)), "{}", said);
    // she sees what her ChatGPT saved, and it sees her word: the same view
    assert_eq!(priya.get("/api/draft")["draft"]["saves"], 2);
    let found = tool(addr, ("X-Acme-Ai", "Priya Shah"), "search", json!({ "query": "rota" }));
    assert!(found.to_string().contains("in your branch, not yet published"), "{}", found);
    // History credits the AI app's own sign-in
    let authors = git(&dir, &["log", &branch, "--format=%an"]);
    assert!(authors.lines().any(|a| a.contains("host \"priya-via-chatgpt\"")), "{}", authors);
    // the Publish screen says who in plain words, and which branch (0.4.21): never the app's label or the git name
    let saves = priya.get("/api/draft/saves");
    assert_eq!(saves["branch_words"], "Your branch", "{}", saves);
    let ai = saves["saves"].as_array().unwrap().iter().find(|s| s["agent"] == true).unwrap_or_else(|| panic!("{}", saves));
    assert_eq!(ai["who"], "ChatGPT for Priya Shah", "{}", ai);
    for s in saves["saves"].as_array().unwrap() {
        let w = s["who"].as_str().unwrap();
        assert!(!w.contains("-via-") && !w.contains("host--"), "{}", w);
    }
    assert!(!saves["branch_words"].as_str().unwrap().contains("host--") && priya.get("/api/draft")["branch_words"] == "Your branch");
    // History says the same words for the AI's commit
    let log = priya.get("/api/git/log?limit=20&lanes=1");
    assert!(log.to_string().contains("ChatGPT for Priya Shah"), "{}", log);
    // the workspace's shared token names no person: it waits as a suggestion, as before
    let shared = tool(addr, ("X-Acme-Shared", "1"), "propose_patch", json!({ "op": "add_term", "term": "cover", "means": "Shift", "reason": "x" }));
    assert!(shared["queued"].as_str().unwrap().starts_with("p-") && shared.get("saved_to").is_none(), "{}", shared);
    // another person's ChatGPT gets its own branch, and does not see Priya's
    let sam = tool(addr, ("X-Acme-Ai", "Sam Okafor"), "search", json!({ "query": "rota" }));
    assert!(!sam.to_string().contains("rota\""), "{}", sam);
    // Publish: the commit on main names each save's maker in the page's words (0.4.21)
    let tip = priya.get("/api/draft/saves")["tip"].as_str().unwrap().to_string();
    let (_, done) = priya.post("/api/draft/publish", json!({ "tip": tip }));
    assert_eq!(done["written"], true, "{}", done);
    // the whole branch joins main as one merge (a partial Publish names each save's maker in its message)
    let main = page["main"].as_str().unwrap_or("main").to_string();
    let msg = git(&dir, &["log", "-1", "--format=%B", &main]);
    assert!(!msg.contains("-via-"), "{}", msg);
    let after = priya.get("/api/git/log?limit=20&lanes=1");
    assert!(after.to_string().contains("ChatGPT for Priya Shah") && !after["commits"].to_string().contains("\"who\":\"an agent\""), "{}", after);
    let _ = server.stop();
}

#[test]
fn a_server_that_may_not_write_keeps_todays_flow() {
    if !has_git() {
        return;
    }
    let f = folder("read");
    let dir = restaurant(&f, true);
    let server = Server::start(&dir, &app_options(false)).unwrap();
    let said = tool(server.addr(), ("X-Acme-Ai", "Priya Shah"), "propose_patch", json!({ "op": "add_term", "term": "rota", "means": "Shift", "reason": "x" }));
    assert!(said.get("saved_to").is_none(), "{}", said);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/"), "no branch on a server that may not write");
    let _ = server.stop();
}

#[test]
fn person_of_names_a_sign_in_never_anything_else() {
    let who = Verified::new("Priya Shah", "priya-via-chatgpt").unwrap();
    assert_eq!(who.person_of_sign_in(), None);
    let who = who.person_of("acme-sign-in").unwrap();
    assert_eq!((who.name(), who.verified_by(), who.person_of_sign_in()), ("Priya Shah", "priya-via-chatgpt", Some("acme-sign-in")));
    for bad in ["", "Acme Sign In", "acme/sign-in", &"a".repeat(61)] {
        assert!(Verified::new("Priya Shah", "x").unwrap().person_of(bad).is_err(), "{:?}", bad);
    }
}
