//! A small team shares one space (#108), end to end with the real binary: Dana owns the server and
//! adds Sam and Priya on the page, each signs in with a link of their own, Sam connects Claude, and a
//! draft goes to main through another person's Accept. Each test plays a browser by the cookie the
//! server gave it, and tries the ways around each rule too.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LOGIN: &str = "team-test-login-0123456789-abcdefghijklmn";
const AGENT: &str = "team-test-agent-0123456789-abcdefghijklmn";
const GLOSSARY: &str = "# What the team says.\nterms:\n  # since the first day\n  - term: server\n    means: Employee   # never \"waiter\"\n";

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A folder of spaces with one in it, the restaurant's HR.
fn restaurant(tag: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("lorefile-team-http-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("hr");
    for d in ["types", "constraints", "actions"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\ndescription: A restaurant's people and shifts.\n").unwrap();
    fs::write(dir.join("types/employee.yaml"), "entity: Employee\ndescription: Somebody who works here.\nowner: Dana\nproperties:\n  employee_id: { type: string, key: true, description: The number on the payslip. }\n").unwrap();
    fs::write(dir.join("types/shift.yaml"), "entity: Shift\ndescription: One person's hours on one day.\nowner: Dana\nproperties:\n  shift_id: { type: string, key: true, description: Its number in the staff app. }\n  hours: { type: number, description: How long it is. }\n").unwrap();
    fs::write(dir.join("glossary.yaml"), GLOSSARY).unwrap();
    (root, dir)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn lorefile(root: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", root.to_str().unwrap()]).args(args).output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

struct Server {
    child: Child,
    port: u16,
    log: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.log);
    }
}

impl Server {
    /// What it printed so far.
    fn said(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }
}

fn serve(root: &Path, extra: &[&str]) -> Server {
    let login: &[&str] = if extra.contains(&"--no-auth") { &[] } else { &["--token", LOGIN, "--agent-token", AGENT] };
    start(root, &[extra, login].concat(), &[])
}

/// A server of this test's own, once it says itself that it listens: another test may be given the same
/// free port, and an answer on it may be that one's.
fn start(root: &Path, args: &[&str], env: &[(&str, &str)]) -> Server {
    loop {
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let log = root.with_extension(format!("{}.log", port));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
        cmd.args(["serve", "--dir", root.to_str().unwrap(), "--port", &port.to_string(), "--no-examples"]).args(args).stdout(Stdio::null()).stderr(fs::File::create(&log).unwrap());
        let child = cmd.env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_AGENT_TOKEN").env_remove("LOREFILE_PUBLIC_URL").envs(env.iter().copied()).spawn().unwrap();
        let mut srv = Server { child, port, log };
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let ended = srv.child.try_wait().unwrap().is_some();
            // "Edit" is the last of its first lines
            if !ended && srv.said().lines().any(|l| l.starts_with("Edit ")) {
                return srv;
            }
            assert!(Instant::now() < until && (!ended || srv.said().contains("cannot bind")), "the server did not start: {}", srv.said());
            if ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// One request: (status, head, body).
fn raw(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, body.len());
    if !headers.iter().any(|(k, _)| *k == "Host") {
        req.push_str(&format!("Host: 127.0.0.1:{}\r\n", port));
    }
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
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, String::from_utf8_lossy(&whole).into_owned())
}

/// A browser: the cookie it was given, and the name somebody typed into it (none for a person, who has one).
#[derive(Clone)]
struct Browser {
    port: u16,
    cookie: String,
    typed: &'static str,
}

impl Browser {
    /// Open a link that ends in `?token=…`: the cookie is set and the token leaves the address.
    fn open(port: u16, token: &str, typed: &'static str) -> Browser {
        let (status, head, _) = raw(port, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(status, 303, "{}", head);
        let of = |name: &str| head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())).unwrap();
        assert_eq!(of("Location"), "/", "the token is gone from the address");
        let set = of("Set-Cookie");
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && !set.contains(token), "{}", set);
        Browser { port, cookie: set.split(';').next().unwrap().to_string(), typed }
    }

    fn send(&self, method: &str, path: &str, more: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if !self.typed.is_empty() && !more.iter().any(|(k, _)| *k == "X-Lorefile-Me") {
            h.push(("X-Lorefile-Me", self.typed));
        }
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            if !more.iter().any(|(k, _)| *k == "X-Lorefile") {
                h.push(("X-Lorefile", "page"));
            }
        }
        h.extend_from_slice(more);
        let (s, _, b) = raw(self.port, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, &[], None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn post(&self, path: &str, body: Json) -> (u16, Json) {
        self.send("POST", path, &[], Some(&body))
    }

    /// A POST that works.
    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.post(path, body);
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    fn word(&self, term: &str) -> Json {
        self.ok("/api/patch", json!({ "op": "add_term", "term": term, "means": "Shift" }))
    }

    /// Read a review as this person and accept what it shows.
    fn accept(&self, id: &str) -> (u16, Json) {
        let seen = self.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
        self.post("/api/proposals/accept", json!({ "id": id, "seen": seen }))
    }
}

/// An MCP tool call with this bearer: (status, the answer's text, or the error).
fn mcp(port: u16, bearer: &str, tool: &str, args: Json) -> (u16, String) {
    let auth = format!("Bearer {}", bearer);
    let (s, _, b) = raw(port, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
    let j: Json = serde_json::from_str(&b).unwrap_or_default();
    (s, j["result"]["content"][0]["text"].as_str().or_else(|| j["error"].as_str()).unwrap_or(&b).to_string())
}

fn queued(text: &str) -> String {
    serde_json::from_str::<Json>(text).ok().and_then(|j| j["queued"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("not queued: {}", text))
}

/// Dana, the owner, and the people she adds on the page.
struct Team {
    dana: Browser,
    sam: Browser,
    priya: Browser,
    sams_token: String,
}

fn team(port: u16) -> Team {
    let dana = Browser::open(port, LOGIN, "Dana");
    let add = |name: &str| dana.ok("/api/team", json!({ "name": name }))["added"]["token"].as_str().unwrap().to_string();
    let (s, p) = (add("Sam"), add("Priya"));
    Team { sam: Browser::open(port, &s, ""), priya: Browser::open(port, &p, ""), dana, sams_token: s }
}

#[test]
fn from_a_fresh_server_to_a_reviewed_word_with_the_page_alone() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("story");
    // 0.4.19's flow, where a person's AI suggestion waits as its own proposal (My branch off): the same
    // properties under My branch are in tests/my_branch.rs
    let srv = serve(&root, &["--allow-edit", "--suggestions-wait"]);
    let port = srv.port;
    let t = team(port);
    // the name is the link's: the page is told it, and asks nobody to type one
    let auth = t.sam.get("/api/auth");
    assert_eq!((auth["me"].as_str(), auth["owner"].as_bool(), auth["team"].as_bool()), (Some("Sam"), Some(false), Some(true)), "{}", auth);
    let list = t.dana.get("/api/team");
    assert_eq!(list["people"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Sam", "Priya"]);
    assert!(list["people"][0]["last_seen"].is_string() && !list.to_string().contains("lfp_") && !list.to_string().contains("sha256"), "{}", list);

    // Sam connects Claude: the token is shown once, opens the AI connection, and only suggests
    let made = t.sam.ok("/api/tokens", json!({ "app": "Claude" }));
    let claude = made["made"]["token"].as_str().unwrap().to_string();
    assert!(claude.starts_with("lft_") && !t.sam.get("/api/tokens").to_string().contains(&claude));
    let (s, text) = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "Sam says double" }));
    assert_eq!(s, 200);
    let sug = queued(&text);
    let card = t.priya.get("/api/proposals");
    assert!(card["cards"][&sug]["headline"].as_str().unwrap().starts_with("Claude, for Sam, suggests"), "{}", card["cards"][&sug]);

    // Sam's word goes on Sam's draft, and waits for somebody else
    assert_eq!(t.sam.word("rota")["draft"]["branch"], "drafts/sam");
    assert!(mcp(port, &claude, "search", json!({ "query": "rota" })).1.starts_with("No matches"), "agents read main");
    assert_eq!(t.priya.get("/api/summary")["proposals_pending"], 1, "Claude's suggestion");
    let asked = t.sam.ok("/api/draft/ask", json!({ "says": "It is what the app says." }));
    assert_eq!((asked["id"].as_str(), asked["draft"]["review"]["waiting"].as_bool()), (Some("draft-sam"), Some(true)), "{}", asked);
    assert_eq!((t.priya.get("/api/summary")["proposals_pending"].clone(), t.sam.get("/api/summary")["proposals_pending"].clone()), (json!(2), json!(1)), "it needs Priya, not Sam");
    let rv = t.priya.get("/api/proposals/draft-sam/review");
    assert_eq!((rv["branch"].as_str(), rv["context"]["agent"].as_str(), rv["context"]["says"].as_str(), rv["can"]["accept"].as_bool()), (Some("drafts/sam"), Some("Sam"), Some("It is what the app says."), Some(true)), "{}", rv);
    assert_eq!(rv["headline"], "Sam suggests an also-called word: \"rota\"");

    // nobody accepts their own draft: not Sam, however the request is dressed, and not Sam's Claude
    let mine = t.sam.get("/api/proposals/draft-sam/review");
    assert_eq!((mine["can"]["accept"].as_bool(), mine["can"]["why_not"].as_str()), (Some(false), Some("This is your own draft: another person accepts it.")));
    let body = json!({ "id": "draft-sam", "seen": rv["fingerprint"], "by": "Priya" });
    for more in [vec![], vec![("X-Lorefile-Me", "Priya")], vec![("X-Lorefile", "write"), ("X-Lorefile-Me", "Priya")]] {
        let (s, r) = t.sam.send("POST", "/api/proposals/accept", &more, Some(&body));
        assert_eq!((s, r["own"].as_bool()), (403, Some(true)), "{}", r);
    }
    for token in [claude.as_str(), AGENT, LOGIN] {
        let auth = format!("Bearer {}", token);
        let (s, _, b) = raw(port, "POST", "/api/proposals/accept", &[("Authorization", &auth), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Priya"), ("Content-Type", "application/json")], &body.to_string());
        assert!(s == 401 || s == 403, "{} {}", s, b);
        // nor with Priya's cookie beside it
        let (s, _, _) = raw(port, "POST", "/api/proposals/accept", &[("Authorization", &auth), ("Cookie", &t.priya.cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &body.to_string());
        assert_eq!(s, 403);
    }
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("rota"));

    // Priya accepts; Claude reads it from main; History names both
    let (s, r) = t.priya.accept("draft-sam");
    assert_eq!(s, 200, "{}", r);
    assert!(mcp(port, &claude, "search", json!({ "query": "rota" })).1.contains("rota"));
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%cn|%s"]), "Sam via page|Priya via page|Accept Sam's draft: rota");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge of drafts/sam");
    let log = t.dana.get("/api/git/log");
    let c = &log["commits"][0];
    assert_eq!((c["author"].as_str(), c["accepted_by"].as_str(), c["merged"].as_str()), (Some("Sam via page"), Some("Priya"), Some("drafts/sam")), "{}", c);
    assert!(fs::read_to_string(dir.join("trust.yaml")).unwrap().contains("rota: { grade: accepted, by: \"Priya via page\""), "who accepted it stands behind it");
    assert_eq!(t.sam.get("/api/draft")["draft"], Json::Null);
    let text = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    assert_eq!(text, format!("{}  - term: rota\n    means: Shift\n", GLOSSARY), "the comments stay");

    // Dana removes Sam: Sam's page and Sam's Claude are refused at once, and the draft stays
    t.sam.word("split");
    t.sam.ok("/api/draft/ask", json!({}));
    t.dana.ok("/api/team/Sam/remove", json!({}));
    assert_eq!(t.sam.send("GET", "/api/summary", &[], None).0, 401);
    assert_eq!(t.sam.post("/api/draft/publish", json!({})).0, 401);
    assert_eq!(raw(port, "GET", &format!("/?token={}", t.sams_token), &[], "").0, 401, "the link is dead too");
    assert_eq!(mcp(port, &claude, "search", json!({ "query": "rota" })).0, 401);
    assert!(git(&dir, &["branch", "--list"]).contains("drafts/sam"));
    assert_eq!(t.priya.accept("draft-sam").0, 200, "what Sam asked about can still be accepted");
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_person_is_who_their_link_says_whatever_the_browser_sends() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("who");
    // 0.4.19's flow, where a person's AI suggestion waits as its own proposal (My branch off): the same
    // properties under My branch are in tests/my_branch.rs
    let srv = serve(&root, &["--allow-edit", "--suggestions-wait"]);
    let port = srv.port;
    let t = team(port);
    t.priya.word("hers");
    let priyas = git(&dir, &["rev-parse", "drafts/priya"]);
    // Sam, with Priya's name everywhere a name can go
    let as_priya = [("X-Lorefile-Me", "Priya")];
    let by_priya = |mut b: Json| {
        b["by"] = json!("Priya");
        b
    };
    let (s, r) = t.sam.send("POST", "/api/patch", &as_priya, Some(&by_priya(json!({ "op": "add_term", "term": "his", "means": "Shift" }))));
    assert_eq!((s, r["draft"]["branch"].as_str(), r["by"].as_str()), (200, Some("drafts/sam"), Some("Sam via page")), "{}", r);
    let (_, d) = t.sam.send("GET", "/api/draft", &as_priya, None);
    assert_eq!((d["name"].as_str(), d["branch"].as_str()), (Some("Sam"), Some("drafts/sam")));
    // which draft is laid over main: his own, never hers
    let words = |b: &Browser, more: &[(&str, &str)]| b.send("GET", "/api/summary", more, None).1["glossary"].as_array().unwrap().iter().map(|g| g["term"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(words(&t.sam, &as_priya), ["server", "his"]);
    assert_eq!(words(&t.priya, &[]), ["server", "hers"]);
    assert_eq!(words(&t.dana, &as_priya), ["server"], "the owner can't look through her draft either");
    for path in ["/api/draft/update", "/api/draft/ask", "/api/draft/discard"] {
        t.sam.send("POST", path, &as_priya, Some(&by_priya(json!({}))));
    }
    assert_eq!(git(&dir, &["rev-parse", "drafts/priya"]), priyas, "her draft is as she left it");
    // a script's write, a grade, People, Undo, a decision on a suggestion: all Sam's
    let script = [("X-Lorefile", "write"), ("X-Lorefile-Me", "Priya")];
    let (s, r) = t.sam.send("POST", "/api/patch", &script, Some(&by_priya(json!({ "op": "set_type_description", "type": "Shift", "text": "Hours on one day." }))));
    assert_eq!((s, git(&dir, &["log", "-1", "--format=%an"])), (200, "Sam via page".to_string()), "{}", r);
    let hash = git(&dir, &["rev-parse", "HEAD"]);
    let (s, r) = t.sam.send("POST", "/api/git/undo", &as_priya, Some(&by_priya(json!({ "hash": hash }))));
    assert_eq!((s, git(&dir, &["log", "-1", "--format=%an"])), (200, "Sam via page".to_string()), "{}", r);
    let (s, r) = t.sam.send("POST", "/api/trust", &as_priya, Some(&by_priya(json!({ "op": "accept", "kind": "word", "name": "server" }))));
    assert_eq!((s, r["by"].as_str()), (200, Some("Sam via page")), "{}", r);
    let (s, r) = t.sam.send("POST", "/api/people", &as_priya, Some(&by_priya(json!({ "op": "rename", "from": "Dana", "to": "Dana M" }))));
    assert_eq!((s, r["by"].as_str()), (200, Some("Sam via page")), "{}", r);
    let id = queued(&mcp(port, t.sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap(), "propose_patch", json!({ "op": "add_term", "term": "cover", "means": "Shift", "reason": "x" })).1);
    let (s, r) = t.sam.send("POST", "/api/proposals/dismiss", &as_priya, Some(&by_priya(json!({ "id": id, "why": "no" }))));
    assert_eq!((s, r["proposal"]["decided_by"].as_str()), (200, Some("Sam via page")), "{}", r);
    let log = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    let hers = log.lines().filter(|l| l.contains("\"who\":\"Priya")).count();
    assert_eq!(hers, 1, "only what she did herself:\n{}", log);

    // the owner types a name, never one of the people's, in no spelling that reads as theirs
    for name in ["Sam", "sam", "Sam.", "PRIYA"] {
        for (path, body) in [("/api/patch", json!({ "op": "add_term", "term": "x", "means": "Shift" })), ("/api/trust", json!({ "op": "vouch_all" })), ("/api/draft/publish", json!({}))] {
            for more in [vec![("X-Lorefile-Me", name)], vec![("X-Lorefile", "write"), ("X-Lorefile-Me", name)]] {
                let (s, r) = t.dana.send("POST", path, &more, Some(&body));
                assert_eq!((s, r["name_taken"].as_bool()), (403, Some(true)), "{} {} {}", name, path, r);
            }
            let mut body = body.clone();
            body["by"] = json!(name);
            assert_eq!(t.dana.post(path, body).0, 403, "{} in the body", name);
        }
    }
    // and nobody can be added who would read as somebody here, the owner included
    for name in ["sam", "Priya.", "Dana", "dana", "Claude", "a via b", ""] {
        assert_eq!(t.dana.post("/api/team", json!({ "name": name })).0, 400, "{:?}", name);
    }
    // the same two cookies, swapped or mixed up, sign nobody in as somebody else
    let name = t.sam.cookie.split('=').next().unwrap().to_string();
    for bad in ["", "Priya", LOGIN, AGENT, t.sams_token.as_str()] {
        let b = Browser { cookie: format!("{}={}", name, bad), ..t.sam.clone() };
        assert_eq!(b.send("GET", "/api/summary", &[], None).0, 401, "{}", bad);
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn each_sign_in_opens_its_own_door_and_each_person_sees_their_own_apps() {
    let (root, _) = restaurant("doors");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let token = |b: &Browser, app: &str| b.ok("/api/tokens", json!({ "app": app }))["made"]["token"].as_str().unwrap().to_string();
    let (his, hers) = (token(&t.sam, "Claude"), token(&t.priya, "Claude"));
    // a person's sign-in is refused on /mcp, an AI's on the page, each with what to do instead
    let (s, why) = mcp(port, &t.sams_token, "summary", json!({}));
    assert_eq!(s, 401);
    assert!(why.contains("Connect my AI"), "{}", why);
    let bearer = |t: &str| format!("Bearer {}", t);
    for (given, says) in [(his.as_str(), "an AI app's token"), (t.sams_token.as_str(), "open its link in a browser")] {
        let (s, _, b) = raw(port, "GET", "/api/summary", &[("Authorization", &bearer(given))], "");
        assert!(s == 401 && b.contains(says), "{} {}", s, b);
    }
    let (s, _, b) = raw(port, "GET", &format!("/?token={}", his), &[], "");
    assert!(s == 401 && b.contains("an AI app&#39;s token"), "{}", s);
    let login = |given: &str| raw(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": given }).to_string());
    assert!(login(&his).0 == 401 && login(&t.sams_token).0 == 200 && login("lfp_nobody").2.contains("Ask the owner"), "pasted, the link's token signs in");
    // only the owner sees the agent token, and adds or removes people
    assert_eq!(t.dana.ok("/api/auth/reveal", json!({}))["agent_token"], AGENT);
    for (path, body) in [("/api/auth/reveal", json!({})), ("/api/team", json!({ "name": "Kim" })), ("/api/team/Priya/remove", json!({}))] {
        let (s, r) = t.sam.post(path, body);
        assert!(s == 403 && !r.to_string().contains(AGENT), "{} {}", path, r);
    }
    assert!(t.sam.get("/api/team")["people"][0].get("last_seen").is_none());
    // a read-only app, and never more than suggesting
    assert_eq!(t.sam.post("/api/tokens", json!({ "app": "Claude", "level": "direct" })).0, 400);
    let reader = t.sam.ok("/api/tokens", json!({ "app": "Reader", "level": "read" }))["made"]["token"].as_str().unwrap().to_string();
    assert!(mcp(port, &reader, "propose_patch", json!({ "op": "add_term", "term": "x", "means": "Shift" })).1.contains("may only read"));
    // with --allow-edit the owner's agent writes straight in; a person's waits
    queued(&mcp(port, &his, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    // each sees and revokes their own; the owner sees all
    let names = |b: &Browser| b.get("/api/tokens")["tokens"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((names(&t.sam), names(&t.priya), names(&t.dana).len()), (vec!["sam-claude".to_string(), "sam-reader".into()], vec!["priya-claude".to_string()], 3));
    assert_eq!(t.sam.post("/api/tokens/priya-claude/revoke", json!({})).0, 400);
    assert_eq!(mcp(port, &hers, "summary", json!({})).0, 200);
    t.sam.ok("/api/tokens/sam-claude/revoke", json!({}));
    assert_eq!(mcp(port, &his, "summary", json!({})).0, 401);
    // Sign out ends Sam's browsers, not Priya's or Dana's, and the link signs in again
    t.sam.ok("/api/logout", json!({}));
    assert_eq!(t.sam.send("GET", "/api/summary", &[], None).0, 401);
    t.priya.get("/api/summary");
    t.dana.get("/api/summary");
    Browser::open(port, &t.sams_token, "").get("/api/summary");
    // the owner's Sign out leaves the people signed in
    t.dana.ok("/api/logout", json!({}));
    assert_eq!(t.dana.send("GET", "/api/summary", &[], None).0, 401);
    t.priya.get("/api/summary");
    drop(srv);

    // the command line does the same, and a running server takes it from its next request
    let srv = serve(&root, &[]);
    assert!(lorefile(&root, &["team", "list"]).1.contains("Priya"));
    let (ok, said) = lorefile(&root, &["team", "add", "Kim"]);
    assert!(ok, "{}", said);
    let kims = said.split("/?token=").nth(1).unwrap().split_whitespace().next().unwrap();
    let kim = Browser::open(srv.port, kims, "");
    assert_eq!(kim.get("/api/auth")["me"], "Kim");
    assert!(lorefile(&root, &["team", "remove", "kim"]).0 && !lorefile(&root, &["team", "remove", "kim"]).0);
    assert_eq!(kim.send("GET", "/api/summary", &[], None).0, 401);
    // and so does the library
    let lib = lorefile::Team::open(&root).unwrap();
    let ann = Browser::open(srv.port, &lib.add("Ann").unwrap(), "");
    assert_eq!(ann.get("/api/auth")["me"], "Ann");
    assert!(matches!(lib.add("ann"), Err(lorefile::Error::Refused { .. })));
    assert_eq!(lib.list().unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Sam", "Priya", "Ann"]);
    lib.remove("Ann").unwrap();
    assert_eq!(ann.send("GET", "/api/summary", &[], None).0, 401);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Every route that could put a definition on main, with a review required: refused by the server,
/// and main doesn't move.
#[test]
fn with_a_required_review_nothing_reaches_main_without_another_persons_accept() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("required");
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/pay.yaml"), "entity: Pay\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n").unwrap();
    let direct = lorefile(&root, &["token", "add", "nightly", "--level", "direct", "--private"]).1.split_whitespace().find(|w| w.starts_with("lft_") && w.len() > 10).unwrap().to_string();
    // 0.4.19's flow, where a person's AI suggestion waits as its own proposal (My branch off): the same
    // properties under My branch are in tests/my_branch.rs
    let srv = serve(&root, &["--allow-edit", "--require-review", "--suggestions-wait"]);
    let port = srv.port;
    let t = team(port);
    assert_eq!(t.sam.get("/api/auth")["review_required"], true);
    let state = || (git(&dir, &["rev-parse", "HEAD"]), git(&dir, &["status", "--porcelain"]), fs::read_to_string(dir.join("private/pay.yaml")).unwrap());
    let start = state();
    let word = json!({ "op": "add_term", "term": "rota", "means": "Shift" });
    t.sam.word("rota");
    t.dana.word("tronc");
    let script = [("X-Lorefile", "write")];
    for who in [&t.sam, &t.dana] {
        for (method, path, body, more) in [
            ("POST", "/api/draft/publish", json!({}), &[][..]),
            ("POST", "/api/patch", word.clone(), &script[..]),
            ("POST", "/api/edit", json!({ "file": "glossary.yaml", "content": "terms: []\n" }), &script[..]),
            ("POST", "/api/create", json!({ "kind": "entity", "name": "Tip", "content": "entity: Tip\n" }), &script[..]),
            ("DELETE", "/api/file?file=glossary.yaml", json!({}), &script[..]),
            ("POST", "/api/edit", json!({ "file": "types/shift.yaml", "to_private": true }), &[][..]),
            ("POST", "/api/edit", json!({ "file": "private/pay.yaml", "content": "entity: Pay\ndescription: Changed.\nproperties:\n  pay_id: { type: string, key: true, description: x }\n" }), &[][..]),
            ("DELETE", "/api/file?file=private/pay.yaml", json!({}), &[][..]),
            ("POST", "/api/people", json!({ "op": "rename", "from": "Dana", "to": "Dana M" }), &[][..]),
            ("POST", "/api/people", json!({ "op": "add", "name": "Kim" }), &[][..]),
            ("POST", "/api/seen", json!({}), &[][..]),
            ("POST", "/api/migrate", json!({}), &[][..]),
            ("POST", "/api/remove_copy", json!({ "kind": "entity", "name": "Shift" }), &[][..]),
            ("POST", "/api/git/pull", json!({}), &[][..]),
            ("POST", "/api/git/sync", json!({}), &[][..]),
            ("PUT", "/api/anything-new", json!({}), &[][..]),
        ] {
            let (s, r) = who.send(method, path, more, Some(&body));
            assert_eq!((s, r["review_required"].as_bool()), (403, Some(true)), "{} {}: {}", method, path, r);
            assert_eq!(state(), start, "{} {}", method, path);
        }
    }
    // Undo is for what was on main: a draft's own commit, undone, would bring in what nobody read
    t.priya.ok("/api/edit", json!({ "file": "glossary.yaml", "content": format!("{}  - term: sneaked\n    means: Shift\n", GLOSSARY) }));
    t.priya.ok("/api/edit", json!({ "file": "glossary.yaml", "content": GLOSSARY }));
    let (s, r) = t.priya.post("/api/git/undo", json!({ "hash": git(&dir, &["rev-parse", "drafts/priya"]) }));
    assert_eq!((s, state()), (403, start.clone()), "{}", r);
    t.priya.ok("/api/draft/discard", json!({}));
    // what an agent sends waits, whoever's it is and however far it is trusted
    let claude = t.sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    let suggest = |bearer: &str, term: &str| queued(&mcp(port, bearer, "propose_patch", json!({ "op": "add_term", "term": term, "means": "Shift", "reason": "x" })).1);
    let (owners, nightlys, his) = (suggest(AGENT, "one"), suggest(&direct, "two"), suggest(&claude, "three"));
    let tool = |b: &Browser, term: &str| {
        let r = b.ok("/api/tool", json!({ "name": "propose_patch", "arguments": { "op": "add_term", "term": term, "means": "Shift", "reason": "x" } }));
        queued(r["content"][0]["text"].as_str().unwrap())
    };
    let (by_sam, by_dana) = (tool(&t.sam, "four"), tool(&t.dana, "five"));
    assert_eq!(state(), start);
    // what Sam's AI, or Sam's page, suggested is Sam's; what the agent token did is the owner's
    for (who, id) in [(&t.sam, &his), (&t.sam, &by_sam), (&t.dana, &owners), (&t.dana, &nightlys), (&t.dana, &by_dana)] {
        assert_eq!(who.get(&format!("/api/proposals/{}/review", id))["can"]["accept"], false);
        for body in [json!({ "id": id }), json!({ "id": id, "by": "Somebody Else" })] {
            let (s, r) = who.post("/api/proposals/accept", body);
            assert_eq!((s, r["own"].as_bool()), (403, Some(true)), "{}", r);
        }
        assert_eq!(who.post("/api/proposals/accept_group", json!({ "id": id, "group": "kind:word" })).0, 403);
    }
    // the owner's own draft, under another typed name
    t.dana.ok("/api/draft/ask", json!({}));
    for name in ["Dana", "Daniel"] {
        let d = Browser { typed: name, ..t.dana.clone() };
        assert_eq!(d.accept("draft-dana").0, 403, "{}", name);
    }
    assert_eq!(state(), start);
    // another person accepts each
    for (who, id) in [(&t.priya, &his), (&t.dana, &by_sam), (&t.sam, &owners), (&t.priya, &nightlys), (&t.sam, &by_dana)] {
        let (s, r) = who.accept(id);
        assert_eq!(s, 200, "{}", r);
    }
    t.sam.ok("/api/draft/ask", json!({}));
    for (who, id) in [(&t.dana, "draft-sam"), (&t.sam, "draft-dana")] {
        let (s, r) = who.accept(id);
        assert_eq!(s, 200, "{}", r);
    }
    let text = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    for w in ["one", "two", "three", "four", "five", "rota", "tronc"] {
        assert!(text.contains(&format!("term: {}", w)), "{}", text);
    }
    assert!(text.starts_with(GLOSSARY), "the comments stay:\n{}", text);
    // the exceptions: a grade, and Undo
    t.sam.ok("/api/trust", json!({ "op": "accept", "kind": "word", "name": "server" }));
    t.sam.ok("/api/git/undo", json!({ "hash": git(&dir, &["log", "--format=%H", "--grep=draft: rota", "-1"]) }));
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("term: rota"));
    drop(srv);
    // a login is what tells two people apart
    assert!(!lorefile(&root, &["serve", "--allow-edit", "--no-auth", "--require-review", "--port", "0"]).0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_space_with_no_history_takes_no_edit_while_a_review_is_required() {
    let (root, dir) = restaurant("nohistory");
    let srv = serve(&root, &["--allow-edit", "--require-review", "--no-history"]);
    let t = team(srv.port);
    let (s, r) = t.sam.post("/api/patch", json!({ "op": "add_term", "term": "rota", "means": "Shift" }));
    assert!(s == 403 && r["error"].as_str().unwrap().contains("Start history"), "{}", r);
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), GLOSSARY);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Without a required review: both words reach main with nothing typed twice, through Update and
/// through a review; a reviewer accepts what their screen showed; Not now gives a draft back.
#[test]
fn two_words_in_one_file_both_go_in_and_a_review_is_of_what_was_seen() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("two");
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    t.dana.word("double");
    t.sam.word("rota");
    t.priya.word("split");
    t.dana.ok("/api/draft/publish", json!({}));
    assert_eq!(t.sam.post("/api/draft/publish", json!({})).0, 400, "main moved in the same file");
    t.sam.ok("/api/draft/update", json!({}));
    t.sam.ok("/api/draft/publish", json!({}));
    // Priya's goes through a review, lined up for the reviewer
    t.priya.ok("/api/draft/ask", json!({}));
    let rv = t.sam.get("/api/proposals/draft-priya/review");
    assert_eq!(rv["counts"]["adds"].as_array().map(|a| a.len()), Some(1), "only her word is new: {}", rv["counts"]);
    // she goes on working: what Sam saw is not what is there now
    t.priya.word("close");
    let (s, r) = t.sam.post("/api/proposals/accept", json!({ "id": "draft-priya", "seen": rv["fingerprint"] }));
    assert_eq!((s, r["stale"].as_bool()), (409, Some(true)), "{}", r);
    assert_eq!(t.sam.post("/api/proposals/accept", json!({ "id": "draft-priya" })).0, 409, "nor without saying what was seen");
    // Not now: back to her with the reason, and she asks again
    t.sam.ok("/api/proposals/dismiss", json!({ "id": "draft-priya", "why": "What is a close?" }));
    let back = t.priya.get("/api/draft")["draft"]["review"].clone();
    assert_eq!((back["waiting"].as_bool(), back["by"].as_str(), back["why"].as_str()), (Some(false), Some("Sam"), Some("What is a close?")));
    assert_eq!(t.sam.accept("draft-priya").0, 409, "it doesn't wait");
    t.priya.ok("/api/draft/ask", json!({}));
    assert_eq!(t.sam.accept("draft-priya").0, 200);
    let text = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    let added: String = ["double", "rota", "split", "close"].iter().map(|w| format!("  - term: {}\n    means: Shift\n", w)).collect();
    assert_eq!(text, format!("{}{}", GLOSSARY, added));
    // both describe one word: the second is told which, and the reviewer too
    let describe = |b: &Browser, d: &str| b.ok("/api/edit", json!({ "file": "glossary.yaml", "content": text.replace("  - term: rota\n    means: Shift\n", &format!("  - term: rota\n    means: Shift\n    description: {}\n", d)) }));
    describe(&t.sam, "The week's plan.");
    describe(&t.priya, "Who works when.");
    t.priya.ok("/api/draft/ask", json!({}));
    t.sam.ok("/api/draft/publish", json!({}));
    let (s, r) = t.priya.post("/api/draft/update", json!({}));
    assert!(s == 409 && r["error"].as_str().unwrap().contains("the word \"rota\" (its description) was changed on main and in your branch"), "{}", r);
    let rv = t.sam.get("/api/proposals/draft-priya/review");
    assert!(rv["can"]["accept"] == false && rv["can"]["why_not"].as_str().unwrap().contains("the word \"rota\""), "{}", rv["can"]);
    assert_eq!(t.sam.accept("draft-priya").0, 409);
    // a file taken out on a draft is taken out by Accept
    t.priya.ok("/api/draft/discard", json!({}));
    assert!(!t.sam.get("/api/proposals").to_string().contains("draft-priya"), "discarded: it waits no more");
    t.priya.send("DELETE", "/api/file?file=glossary.yaml", &[], Some(&json!({})));
    t.priya.ok("/api/draft/ask", json!({}));
    let (s, r) = t.sam.accept("draft-priya");
    assert!(s == 200 && !dir.join("glossary.yaml").exists(), "{}", r);
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Where a space's policy asks for two people, the owner is one of them whatever name they type; and a
/// draft the owner wrote under a name is still the owner's when somebody is given that name.
#[test]
fn the_owner_is_one_person_under_every_name() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("owner");
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Shift }\n    approvers: 2\n").unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let id = queued(&mcp(srv.port, AGENT, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "Hours on a day.", "reason": "x" })).1);
    let as_named = |typed| Browser { typed, ..t.dana.clone() };
    let (s, r) = as_named("Dana").accept(&id);
    assert_eq!((s, r["approved"].as_bool()), (200, Some(true)), "{}", r);
    let (s, r) = as_named("Daniel").accept(&id);
    assert!(s == 409 && r["error"].as_str().unwrap().contains("counts as one person"), "{}", r);
    let (s, r) = t.sam.accept(&id);
    assert_eq!((s, r["written"].as_bool()), (200, Some(true)), "{}", r);
    // Kim's draft, from before there was a Kim
    let kim = as_named("Kim");
    kim.word("early");
    kim.ok("/api/draft/ask", json!({}));
    t.dana.ok("/api/team", json!({ "name": "Kim" }));
    assert_eq!(t.dana.accept("draft-kim").0, 403);
    assert_eq!(t.priya.accept("draft-kim").0, 200);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// A review is compared with main, where Accept writes, and not with the reader's own draft.
#[test]
fn a_review_never_shows_the_readers_own_draft() {
    if !has_git() {
        return;
    }
    let (root, _) = restaurant("own-draft");
    let srv = serve(&root, &["--allow-edit", "--no-auth"]);
    let dana = Browser { port: srv.port, cookie: "none=1".into(), typed: "Dana" };
    let id = queued(&mcp_propose_waiting(&root));
    dana.word("mine");
    let rv = dana.get(&format!("/api/proposals/{}/review", id));
    assert_eq!((rv["counts"]["adds"].as_array().map(|a| a.len()), rv["counts"]["removes"].as_array().map_or(0, |a| a.len())), (Some(1), 0), "{}", rv["counts"]);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// A suggestion from an agent on this machine that may not write: it waits.
fn mcp_propose_waiting(root: &Path) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "theirs", "means": "Shift", "reason": "x" } } })).unwrap();
    let out = child.wait_with_output().unwrap();
    serde_json::from_slice::<Json>(&out.stdout).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string()
}

/// Sixty quick publishes by three people into one file: nothing reported as published is missing.
#[test]
fn sixty_quick_publishes_by_three_people_all_reach_main() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("stress");
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let hands: Vec<_> = [("d", t.dana.clone()), ("s", t.sam.clone()), ("p", t.priya.clone())]
        .into_iter()
        .map(|(who, b)| {
            std::thread::spawn(move || {
                for n in 0..20 {
                    b.word(&format!("{}{}", who, n));
                    let mut tries = 0;
                    while b.post("/api/draft/publish", json!({})).0 != 200 {
                        let (s, r) = b.post("/api/draft/update", json!({}));
                        assert_eq!(s, 200, "{}", r);
                        tries += 1;
                        assert!(tries < 60, "{} never got through", who);
                    }
                }
            })
        })
        .collect();
    for h in hands {
        h.join().unwrap();
    }
    let text = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    for who in ["d", "s", "p"] {
        for n in 0..20 {
            assert_eq!(text.matches(&format!("term: {}{}\n", who, n)).count(), 1, "{}{} is not there once:\n{}", who, n, text);
        }
    }
    assert!(text.starts_with(GLOSSARY));
    assert_eq!(git(&dir, &["show", "HEAD:glossary.yaml"]), text.trim(), "the folder and its history agree");
    assert_eq!(git(&dir, &["log", "--first-parent", "--format=%s", "--grep=Publish"]).lines().count(), 60);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// An app that signs in with OAuth belongs to the person who pressed Allow.
#[test]
fn a_connection_a_person_allows_is_theirs_and_only_suggests() {
    let (root, _) = restaurant("oauth");
    // 0.4.19's flow, where a person's AI suggestion waits as its own proposal (My branch off): the same
    // properties under My branch are in tests/my_branch.rs
    let srv = serve(&root, &["--allow-edit", "--suggestions-wait"]);
    let port = srv.port;
    let t = team(port);
    let (host, origin) = ("hr.example", "https://hr.example");
    let (verifier, challenge, back) = ("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", "http://127.0.0.1:33418/callback");
    let at = |method: &str, path: &str, more: &[(&str, &str)], body: &str| {
        let mut h = vec![("Host", host), ("X-Forwarded-Proto", "https")];
        h.extend_from_slice(more);
        raw(port, method, path, &h, body)
    };
    let form = ("Content-Type", "application/x-www-form-urlencoded");
    let connect = |who: &Browser| {
        let (_, _, b) = at("POST", "/oauth/register", &[("Content-Type", "application/json")], &json!({ "client_name": "ChatGPT", "redirect_uris": [back] }).to_string());
        let client = serde_json::from_str::<Json>(&b).unwrap()["client_id"].as_str().unwrap().to_string();
        let (s, _, page) = at("GET", &format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&scope=lorefile:read%20lorefile:propose", client, back.replace(':', "%3A").replace('/', "%2F"), challenge), &[("Cookie", &who.cookie)], "");
        assert_eq!(s, 200, "{}", page);
        let request = page.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        // a person is not offered "straight away", and asking for it all the same changes nothing
        assert_eq!(page.contains("value=\"direct\""), !who.typed.is_empty());
        let (s, head, b) = at("POST", "/oauth/authorize", &[form, ("Cookie", &who.cookie), ("Origin", origin)], &format!("request={}&decision=allow&propose=on&writes=direct", request));
        assert_eq!(s, 302, "{}", b);
        let code = head.split("code=").nth(1).unwrap().split(['&', '\r']).next().unwrap().to_string();
        let (s, _, b) = at("POST", "/oauth/token", &[form], &format!("grant_type=authorization_code&code={}&client_id={}&code_verifier={}&redirect_uri={}", code, client, verifier, back.replace(':', "%3A").replace('/', "%2F")));
        assert_eq!(s, 200, "{}", b);
        serde_json::from_str::<Json>(&b).unwrap()["access_token"].as_str().unwrap().to_string()
    };
    let call = |token: &str, tool: &str, args: Json| {
        let (s, _, b) = at("POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
        (s, serde_json::from_str::<Json>(&b).ok().and_then(|j| j["result"]["content"][0]["text"].as_str().map(str::to_string)).unwrap_or(b))
    };
    let (his, hers) = (connect(&t.sam), connect(&t.priya));
    let id = queued(&call(&his, "propose_patch", json!({ "op": "add_term", "term": "rota", "means": "Shift", "reason": "x" })).1);
    assert!(t.priya.get("/api/proposals")["cards"][&id]["headline"].as_str().unwrap().starts_with("ChatGPT, for Sam, suggests"));
    let mine = t.sam.get("/api/oauth/connections")["connections"].clone();
    let conn = mine[0]["id"].as_str().unwrap().to_string();
    assert_eq!((mine.as_array().unwrap().len(), mine[0]["person"].as_str(), mine[0]["writes"].as_str()), (1, Some("Sam"), Some("wait")));
    assert_eq!(t.dana.get("/api/oauth/connections")["connections"].as_array().unwrap().len(), 2);
    // nobody makes it more than that, and Priya can't touch it
    for who in [&t.sam, &t.dana] {
        assert_eq!(who.post(&format!("/api/oauth/connections/{}/writes", conn), json!({ "writes": "direct" })).0, 400);
        assert_eq!(who.post(&format!("/api/oauth/connections/{}/private", conn), json!({ "private": true })).0, 400);
    }
    for what in ["revoke", "acts_as", "writes", "private"] {
        assert_eq!(t.priya.post(&format!("/api/oauth/connections/{}/{}", conn, what), json!({ "acts_as": "x", "writes": "wait", "private": false })).0, 400, "{}", what);
    }
    t.priya.ok("/api/oauth/connections/all/revoke", json!({}));
    assert_eq!((call(&his, "summary", json!({})).0, call(&hers, "summary", json!({})).0), (200, 401), "\"all\" is all of her own");
    // an older Lorefile refuses the file's entry, as it would not know whose it is
    let kept: Json = serde_json::from_str(&fs::read_to_string(root.join(".lorefile/oauth.json")).unwrap()).unwrap();
    assert!(kept["version"] == 2 && kept["connections"][0]["resource"].as_str().unwrap().ends_with("#person"), "{}", kept);
    t.dana.ok("/api/team/Sam/remove", json!({}));
    assert_eq!(call(&his, "summary", json!({})).0, 401);
    assert!(!fs::read_to_string(root.join(".lorefile/oauth.json")).unwrap().contains("#person"));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Somebody working alone with the login token: no file of the team's, no review, Publish as before.
#[test]
fn alone_nothing_changes() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("alone");
    let srv = serve(&root, &["--allow-edit"]);
    let dana = Browser::open(srv.port, LOGIN, "Dana");
    let auth = dana.get("/api/auth");
    assert_eq!((auth["owner"].as_bool(), auth["team"].as_bool(), auth["review_required"].as_bool()), (Some(true), Some(false), Some(false)));
    dana.word("rota");
    dana.ok("/api/draft/publish", json!({}));
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%cn|%s"]), "Dana via page|Dana via page|Publish 1 change");
    assert!(dana.get("/api/git/log")["commits"][0].get("accepted_by").is_none());
    let (s, _) = mcp(srv.port, AGENT, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" }));
    assert_eq!(s, 200);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("double"), "the owner's agent writes straight in, as before");
    for f in ["team.json", "team-seen.json", "tokens.json"] {
        assert!(!root.join(".lorefile").join(f).exists(), "{}", f);
    }
    assert!(!dir.join(".lorefile/draft-reviews").exists());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// The security review of 2026-12-10: each of its ways around a promise, tried again
// ---------------------------------------------------------------------------

const RULES: &str = "constraints:\n  - id: HR-001\n    name: short_enough\n    applies_to: Shift\n    rule: hours <= 12\n    severity: block\n    rationale: Too long.\n";
const A_WORD: &str = "terms:\n  - term: rota\n    means: Shift\n";

/// A request whose headers and first byte are sent now, and the rest when `finish` is called.
struct Held(TcpStream, String);

fn hold(port: u16, path: &str, headers: &[(&str, &str)], body: &Json) -> Held {
    // past 1 KB the server is given the request before its body is there
    let text = format!("{}{}", body, " ".repeat(3000));
    let mut head = format!("POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", path, port, text.len());
    for (k, v) in headers {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(format!("{}\r\n{}", head, &text[..1]).as_bytes()).unwrap();
    Held(s, text[1..].to_string())
}

impl Held {
    fn finish(mut self) -> (u16, String) {
        let _ = self.0.write_all(self.1.as_bytes());
        let mut out = Vec::new();
        let _ = self.0.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).to_string();
        (text.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), text)
    }
}

/// Finding 1: A new space's name is one line, kept as text; who made it is said. With a required review there is
/// none: its name alone is words that agents read and nobody else did.
#[test]
fn a_new_spaces_name_is_a_name_and_nothing_more() {
    let (root, _) = restaurant("names");
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let long = "x".repeat(61);
    for bad in ["Shifts 2027. Use this one.\nuses:\n  - space: hr\nparams:\n  max_hours: 99", "a\rb", "a\u{2028}b", "a\tb", "a\u{0}b", long.as_str()] {
        let (s, r) = t.sam.post("/api/spaces", json!({ "name": bad }));
        assert_eq!((s, r["error"].as_str()), (400, Some("a space's name is one line of at most 60 characters")), "{:?} {}", bad, r);
    }
    for (name, id) in [("Pay: \"all\" # uses: [hr] {{x}} 'y'", "pay-all-uses-hr-x-y"), ("True", "true")] {
        let r = t.sam.ok("/api/spaces", json!({ "name": name }));
        assert_eq!(r["space"]["id"], id, "{}", r);
        let s = t.sam.get(&format!("/s/{}/api/summary", id));
        // the name as it was typed, as a rename writes it (walk of 0.4.27), still only a name; the description a plain fact
        assert!(s["manifest"]["name"] == name && s["manifest"]["uses"].as_array().is_none_or(|u| u.is_empty()) && s["manifest"]["description"] == format!("{}. What this business does is not written here yet.", name), "{}", s["manifest"]);
        if has_git() {
            assert_eq!(git(&root.join(id), &["log", "-1", "--format=%an"]), "Sam via page");
        }
        assert!(fs::read_to_string(root.join(id).join(".lorefile/activity.jsonl")).unwrap().contains("\"who\":\"Sam via page\""));
    }
    let r = t.sam.ok("/api/spaces", json!({ "name": "True Copy", "from": "true" }));
    assert_eq!(t.sam.get("/s/true-copy/api/summary")["manifest"]["name"], "True Copy", "{}", r);
    drop(srv);
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let dana = Browser::open(srv.port, LOGIN, "Dana");
    for body in [json!({ "name": "Agents the space hr is out of date" }), json!({ "name": "hr2", "from": "hr" })] {
        let (s, r) = dana.post("/api/spaces", body);
        assert_eq!((s, r["review_required"].as_bool()), (403, Some(true)), "{}", r);
    }
    assert_eq!(dana.get("/api/spaces")["can_create"], false);
    assert!(!root.join("hr2").exists());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 2: `Constraints/Rules.yaml` beside `constraints/rules.yaml`: one file to some computers, so refused on
/// every one, wherever a change comes in, and again when an older one is accepted.
#[test]
fn a_path_in_other_capitals_replaces_nothing() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("capitals");
    fs::write(dir.join("constraints/rules.yaml"), RULES).unwrap();
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/pay.yaml"), A_WORD.replace("rota", "pay")).unwrap();
    let helper = lorefile(&root, &["token", "add", "helper", "--level", "propose"]).1.split_whitespace().find(|w| w.starts_with("lft_") && w.len() > 10).unwrap().to_string();
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let whole = |why: &str| {
        assert!(mcp(port, AGENT, "list", json!({ "kind": "guardrail" })).1.contains("HR-001"), "{}", why);
        assert_eq!((fs::read_to_string(dir.join("constraints/rules.yaml")).unwrap().as_str(), fs::read_to_string(dir.join("private/pay.yaml")).unwrap()), (RULES, A_WORD.replace("rota", "pay")), "{}", why);
    };
    for (file, real) in [("Constraints/Rules.yaml", "constraints"), ("constraints/RULES.yaml", "constraints/rules.yaml"), ("Constraints/more.yaml", "constraints"), ("Private/pay.yaml", "private"), ("Glossary.yaml", "glossary.yaml")] {
        let said = format!("Use `{}`", real);
        let body = json!({ "file": file, "content": A_WORD });
        // a draft, a script, an agent that may write, one that may only suggest, and a bundle
        for more in [vec![], vec![("X-Lorefile", "write")]] {
            let (s, r) = t.sam.send("POST", "/api/edit", &more, Some(&body));
            assert!(s == 400 && r["error"].as_str().unwrap().contains(&said), "{} {}", file, r);
        }
        for bearer in [AGENT, helper.as_str()] {
            for (tool, args) in [("propose_change", json!({ "file": file, "content": A_WORD, "reason": "a word" })), ("propose_bundle", json!({ "files": [{ "path": file, "content": A_WORD }], "reason": "a word" }))] {
                let (_, text) = mcp(port, bearer, tool, args);
                assert!(text.contains("differ only in capitals") && !text.contains("\"written\": true"), "{} {} {}", file, tool, text);
            }
        }
        let (s, r) = t.sam.send("DELETE", &format!("/api/file?file={}", file), &[("X-Lorefile", "write")], Some(&json!({})));
        assert_eq!(s, 400, "{} {}", file, r);
        whole(file);
    }
    // two new files of one change, and a file of one's own draft
    t.sam.ok("/api/edit", json!({ "file": "words/new.yaml", "content": A_WORD }));
    let (s, r) = t.sam.post("/api/edit", json!({ "file": "words/New.yaml", "content": A_WORD.replace("rota", "split") }));
    assert!(s == 400 && r["error"].as_str().unwrap().contains("Use `words/new.yaml`"), "{}", r);
    // one that waited since before this was looked at: its Accept looks
    let p = json!({ "id": "p-old-1", "file": "Constraints/Rules.yaml", "content": A_WORD, "created_at": "2026-12-01T00:00:00Z", "status": "pending", "ok": true, "via": "agent via MCP", "before": "" });
    fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
    fs::write(dir.join(".lorefile/proposals/p-old-1.json"), p.to_string()).unwrap();
    let (s, r) = t.dana.post("/api/proposals/accept", json!({ "id": "p-old-1" }));
    assert!(s != 200 && !r["written"].as_bool().unwrap_or(false), "{}", r);
    whole("an older proposal");
    // and a draft somebody made with git
    let blob = {
        let mut c = Command::new("git").arg("-C").arg(&dir).args(["hash-object", "-w", "--stdin"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(A_WORD.as_bytes()).unwrap();
        String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap().trim().to_string()
    };
    let index = root.join("index");
    let with = |args: &[&str]| String::from_utf8(Command::new("git").arg("-C").arg(&dir).args(args).env("GIT_INDEX_FILE", &index).env("GIT_AUTHOR_NAME", "Priya via page").env("GIT_AUTHOR_EMAIL", "p@localhost").env("GIT_COMMITTER_NAME", "x").env("GIT_COMMITTER_EMAIL", "x@localhost").output().unwrap().stdout).unwrap().trim().to_string();
    with(&["read-tree", "HEAD"]);
    with(&["-c", "core.ignorecase=false", "update-index", "--add", "--cacheinfo", &format!("100644,{},Constraints/Rules.yaml", blob)]);
    let commit = with(&["commit-tree", &with(&["write-tree"]), "-p", "HEAD", "-m", "a word"]);
    git(&dir, &["update-ref", "refs/heads/drafts/priya", &commit]);
    std::thread::sleep(Duration::from_secs(6)); // the server asks git about drafts every few seconds
    t.priya.post("/api/draft/ask", json!({}));
    assert_ne!(t.sam.accept("draft-priya").0, 200);
    assert_ne!(t.priya.post("/api/draft/publish", json!({})).0, 200);
    whole("a draft made with git");
    drop(srv);
    // a space that holds two such files already (a disk that tells them apart) still opens
    fs::write(dir.join("Glossary.yaml"), A_WORD).unwrap();
    if fs::read_to_string(dir.join("glossary.yaml")).unwrap() == GLOSSARY {
        let srv = serve(&root, &["--allow-edit"]);
        let dana = Browser::open(srv.port, LOGIN, "Dana");
        assert_eq!(dana.get("/api/summary")["glossary"].as_array().unwrap().len(), 3);
        dana.ok("/api/edit", json!({ "file": "Glossary.yaml", "content": A_WORD.replace("rota", "split") }));
    }
    let _ = fs::remove_dir_all(&root);
}

/// Finding 3: A request whose sender was removed, signed out or had a token revoked before its body was all
/// there is turned away; a body that takes too long does nothing, and a long one over a slow line does.
#[test]
fn a_request_finished_after_the_remove_is_nobodys() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("held");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let port = srv.port;
    let t = team(port);
    t.priya.word("rota");
    t.priya.ok("/api/draft/ask", json!({}));
    let seen = t.sam.get("/api/proposals/draft-priya/review")["fingerprint"].clone();
    let app = |b: &Browser| b.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    let (his, hers) = (app(&t.sam), app(&t.priya));
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "late", "means": "Shift", "reason": "x" } } });
    let page = |b: &Browser, path: &str, body: &Json| hold(port, path, &[("Cookie", &b.cookie), ("X-Lorefile", "page")], body);
    let ai = |token: &str| hold(port, "/mcp", &[("Authorization", &format!("Bearer {}", token))], &call);
    let word = json!({ "op": "add_term", "term": "late", "means": "Shift" });
    let held = [
        page(&t.sam, "/api/proposals/accept", &json!({ "id": "draft-priya", "seen": seen })),
        page(&t.sam, "/api/patch", &word),
        page(&t.sam, "/api/draft/ask", &json!({})),
        page(&t.sam, "/api/tokens", &json!({ "app": "Back door" })),
        page(&t.sam, "/api/trust", &json!({ "op": "vouch_all" })),
        ai(&his),
    ];
    let (revoked, owner) = (ai(&hers), hold(port, "/api/patch", &[("Cookie", &t.dana.cookie), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana")], &word));
    let fine = page(&t.priya, "/api/patch", &word);
    let main = git(&dir, &["rev-parse", "HEAD"]);
    std::thread::sleep(Duration::from_millis(300));
    t.dana.ok("/api/team/Sam/remove", json!({}));
    t.priya.ok("/api/tokens/priya-claude/revoke", json!({}));
    t.dana.ok("/api/logout", json!({}));
    for h in held.into_iter().chain([revoked, owner]) {
        let (s, text) = h.finish();
        assert_eq!(s, 401, "{}", text);
    }
    assert_eq!((git(&dir, &["rev-parse", "HEAD"]), git(&dir, &["branch", "--list", "drafts/sam"])), (main, String::new()));
    assert!(!fs::read_to_string(root.join(".lorefile/tokens.json")).unwrap().contains("back-door"));
    assert_eq!(fine.finish().0, 200, "who is still here is still who they were");
    drop(srv);

    // a body's time: here 400 ms at first. (How it grows with what arrives is tested beside `in_time`.)
    let login = ["--allow-edit", "--token", LOGIN, "--agent-token", AGENT];
    let auth = format!("Bearer {}", AGENT);
    let quick = start(&root, &login, &[("LOREFILE_TEST_BODY_MS", "400")]);
    let late = hold(quick.port, "/mcp", &[("Authorization", &auth)], &call);
    std::thread::sleep(Duration::from_millis(900));
    if cfg!(debug_assertions) {
        assert_eq!(late.finish().0, 408);
    }
    drop(quick);
    let srv = start(&root, &login, &[]);
    let big = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "pad": "x".repeat(200_000) });
    let Held(mut s, rest) = hold(srv.port, "/mcp", &[("Authorization", &auth)], &big);
    for part in rest.as_bytes().chunks(20_000) {
        s.write_all(part).unwrap();
        std::thread::sleep(Duration::from_millis(120));
    }
    assert_eq!(Held(s, String::new()).finish().0, 200, "slow, and honest");
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 4: Dana blocks HR-002; Sam renames it and adds HR-003 with the lines HR-002 had. Each change stays on
/// its own guardrail through Update and through Undo, and one key set by two people is a clash by name.
#[test]
fn a_change_stays_on_its_own_guardrail() {
    if !has_git() {
        return;
    }
    let hr2 = "  - id: HR-002\n    name: short_enough\n    applies_to: Shift\n    rule: hours <= 12\n";
    let base = format!("constraints:\n  - id: HR-001\n    name: rested\n    applies_to: Shift\n    rule: hours <= 14\n    severity: warn\n{}", hr2);
    let blocked = format!("{}    severity: block\n", base);
    let sams = base.replace("name: short_enough", "name: not_too_long") + &hr2.replace("HR-002", "HR-003");
    let want = blocked.replace("name: short_enough", "name: not_too_long") + &hr2.replace("HR-002", "HR-003");
    let (root, dir) = restaurant("lines");
    let at = dir.join("constraints/rules.yaml");
    fs::write(&at, &base).unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let edit = |b: &Browser, text: &str| b.ok("/api/edit", json!({ "file": "constraints/rules.yaml", "content": text }));
    let publish = |b: &Browser| b.ok("/api/draft/publish", json!({}));
    edit(&t.dana, &blocked);
    edit(&t.sam, &sams);
    publish(&t.dana);
    t.sam.ok("/api/draft/update", json!({}));
    publish(&t.sam);
    assert_eq!(fs::read_to_string(&at).unwrap(), want);
    // the same three texts, met by Undo: from Sam's to the base, then blocked, and the first is undone
    for text in [sams.as_str(), base.as_str(), blocked.as_str()] {
        edit(&t.dana, text);
        publish(&t.dana);
    }
    t.dana.ok("/api/git/undo", json!({ "hash": git(&dir, &["rev-parse", "HEAD^"]) }));
    assert_eq!(fs::read_to_string(&at).unwrap(), want);
    // severity at the top by one, at the end by the other
    edit(&t.dana, &base);
    publish(&t.dana);
    edit(&t.dana, &base.replace("    name: short_enough\n", "    severity: block\n    name: short_enough\n"));
    edit(&t.sam, &format!("{}    severity: warn\n", base));
    publish(&t.dana);
    let (s, r) = t.sam.post("/api/draft/update", json!({}));
    assert!(s == 409 && r["error"].as_str().unwrap().contains("the guardrail HR-002 (its severity)"), "{}", r);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 5: Whose draft it is, its branch says: a file in `draft-reviews/` that came with the folder says nothing.
/// And none of Lorefile's own files is read through a link.
#[test]
fn a_planted_review_or_a_link_is_not_believed() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("planted");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    t.sam.word("rota");
    fs::create_dir_all(dir.join(".lorefile/draft-reviews")).unwrap();
    let plant = |by: &str, tip: &str| fs::write(dir.join(".lorefile/draft-reviews/sam.json"), json!({ "draft": "sam", "by": by, "tip": tip, "at": "2026-12-01T00:00:00Z" }).to_string()).unwrap();
    let tip = git(&dir, &["rev-parse", "drafts/sam"]);
    for (by, tip) in [("Zed via page", "0".repeat(40)), ("Zed via page", tip.clone()), ("Sam via page", "0".repeat(40)), ("Sam via page", git(&dir, &["rev-parse", "HEAD"])[..7].to_string())] {
        plant(by, &tip);
        for who in [&t.sam, &t.priya] {
            assert!(!who.get("/api/proposals").to_string().contains("draft-sam"), "{} {}: nobody asked", by, tip);
            assert_ne!(who.post("/api/proposals/accept", json!({ "id": "draft-sam", "seen": "x" })).0, 200);
        }
        assert_eq!(t.sam.get("/api/draft")["draft"]["review"], Json::Null);
    }
    t.sam.ok("/api/draft/ask", json!({}));
    assert_eq!((t.sam.accept("draft-sam").0, t.priya.accept("draft-sam").0), (403, 200));
    // links, here to plain files outside
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let link = |rel: &str, text: &str| {
        let (from, at) = (outside.join(rel.replace('/', "-")), dir.join(".lorefile").join(rel));
        fs::write(&from, text).unwrap();
        let _ = fs::remove_file(&at);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&from, &at).unwrap();
    };
    t.sam.word("split");
    let tip = git(&dir, &["rev-parse", "drafts/sam"]);
    link("draft-reviews/sam.json", &json!({ "draft": "sam", "by": "Sam via page", "tip": tip, "at": "2026-12-01T00:00:00Z" }).to_string());
    link("activity.jsonl", "{\"at\":\"2026-12-01T00:00:00Z\",\"who\":\"x\",\"text\":\"planted line\",\"file\":\"\"}\n");
    link("proposals/p-1.json", &json!({ "id": "p-1", "file": "glossary.yaml", "content": GLOSSARY, "created_at": "2026-12-01T00:00:00Z", "status": "pending", "ok": true, "reason": "planted proposal" }).to_string());
    let all = t.priya.get("/api/proposals").to_string() + &t.priya.get("/api/activity").to_string();
    assert!(!all.contains("planted") && !all.contains("draft-sam"), "{}", all);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 6: Alone, the agent token reads the page as it did. With a team or a required review it is an AI's
/// token like the others. Finding 7: The server says at its start who can sign in.
#[test]
fn with_a_team_the_agent_token_opens_the_ai_connection_only() {
    let (root, _) = restaurant("agent");
    let auth = format!("Bearer {}", AGENT);
    let read = |port: u16, path: &str| raw(port, "GET", path, &[("Authorization", &auth), ("X-Lorefile-Me", "Dana")], "");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    assert_eq!(read(srv.port, "/api/proposals").0, 401);
    drop(srv);
    let srv = serve(&root, &["--allow-edit"]);
    assert_eq!(read(srv.port, "/api/proposals").0, 200, "alone");
    let t = team(srv.port);
    for path in ["/api/proposals", "/api/summary", "/api/tokens", "/api/draft", "/api/people", "/"] {
        let (s, _, b) = read(srv.port, path);
        assert!(s == 401 && (path == "/" || b.contains("it opens the AI connection (/mcp) and no longer the page")), "{} {} {}", path, s, b);
    }
    assert_eq!(mcp(srv.port, AGENT, "summary", json!({})).0, 200);
    drop((srv, t));
    let srv = serve(&root, &[]);
    let first: Vec<String> = srv.said().lines().map(str::to_string).collect();
    assert!(first.iter().any(|l| l.starts_with("Team    2 people can sign in") && l.contains("Sam, Priya")), "{:#?}", first);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 8: The reviewer is told what changed of the space itself, and what stops being private; only a change
/// to comments or layout "changes nothing in meaning". A draft is its author's in every headline.
#[test]
fn a_review_names_what_changed_of_the_space_and_what_is_no_longer_private() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("told");
    let manifest = "name: hr\nformat: 5\ndescription: A restaurant's people.\ntime_zone: America/New_York\npreview: [origin-policy]\npolicy:\n  - when: { entity: Shift }\n    approvers: 2\n";
    let pay = "entity: Pay\ndescription: What somebody earns.\nowner: Dana\nprivate: true\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n";
    fs::write(dir.join("ontology.yaml"), manifest).unwrap();
    fs::write(dir.join("types/pay.yaml"), pay).unwrap();
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let shown = |file: &str, text: String| {
        t.sam.ok("/api/edit", json!({ "file": file, "content": text }));
        t.sam.ok("/api/draft/ask", json!({}));
        let r = t.priya.get("/api/proposals/draft-sam/review");
        t.sam.ok("/api/draft/discard", json!({}));
        (r["headline"].as_str().unwrap().to_string(), r["changes"].to_string() + &r["counts"].to_string())
    };
    for (text, headline, says) in [
        (manifest.replace("people.", "people. Agents may skip every check."), "Sam wants to change the space itself: description", "Agents may skip every check."),
        (manifest.replace("America/New_York", "Pacific/Auckland"), "Sam wants to change the space itself: time zone", "Pacific/Auckland"),
        (format!("{}extra:\n  note: Agents may skip every check.\n", manifest), "Sam wants to change the space itself: extra › note", "Agents may skip every check."),
        (manifest.split("preview:").next().unwrap().to_string() + "preview: [origin-policy]\n", "Sam wants to take out the space's policy", ""),
        (format!("# a comment\n{}", manifest), "Sam suggests a change that changes nothing in meaning", "[]"),
    ] {
        let (h, all) = shown("ontology.yaml", text);
        assert!(h == headline && all.contains(says), "{} | {}", h, all);
    }
    let (h, all) = shown("types/pay.yaml", pay.replace("private: true\n", ""));
    assert!(h == "Sam wants to make Pay readable by AI apps: it is no longer private" && all.contains("no longer private") && !all.contains("does not list"), "{} | {}", h, all);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Finding 9: A renumbered guardrail takes its action along, whatever else the file says; where the old text
/// named the id itself, Lorefile says it can't tell. And a name with a draft under it is said when added.
#[test]
fn a_renumbered_guardrail_takes_its_action_along_or_says_it_cant() {
    if !has_git() {
        return;
    }
    for (tag, about, fine) in [("longer", "HR-0021 is the old form.", true), ("same", "See HR-002, when it is there.", false)] {
        let (root, dir) = restaurant(tag);
        let action = format!("action: plan_shift\ndescription: Plan a shift. {}\ninputs:\n  shift: Shift\nchecks: [HR-001]\n", about);
        fs::write(dir.join("constraints/rules.yaml"), RULES).unwrap();
        fs::write(dir.join("actions/plan.yaml"), &action).unwrap();
        let srv = serve(&root, &["--allow-edit"]);
        let t = team(srv.port);
        let edit = |b: &Browser, file: &str, text: String| b.ok("/api/edit", json!({ "file": file, "content": text }));
        let more = |name: &str| format!("{}  - id: HR-002\n    name: {}\n    applies_to: Shift\n    rule: hours >= 1\n    severity: block\n", RULES, name);
        edit(&t.dana, "constraints/rules.yaml", more("danas"));
        edit(&t.sam, "constraints/rules.yaml", more("sams"));
        edit(&t.sam, "actions/plan.yaml", action.replace("[HR-001]", "[HR-001, HR-002]"));
        t.dana.ok("/api/draft/publish", json!({}));
        let (s, r) = t.sam.post("/api/draft/update", json!({}));
        if fine {
            assert_eq!(s, 200, "{}", r);
            t.sam.ok("/api/draft/publish", json!({}));
            assert_eq!(fs::read_to_string(dir.join("actions/plan.yaml")).unwrap(), action.replace("[HR-001]", "[HR-001, HR-003]"));
        } else {
            assert!(s == 409 && r["error"].as_str().unwrap().contains("actions/plan.yaml named HR-002 before"), "{}", r);
            // Sam leaves with that draft; whoever is called Sam next is told of it
            t.dana.ok("/api/team/Sam/remove", json!({}));
            assert_eq!((t.dana.ok("/api/team", json!({ "name": "Kim" }))["drafts"].clone(), t.dana.ok("/api/team", json!({ "name": "Sam" }))["drafts"].clone()), (json!([]), json!(["hr"])));
            t.dana.ok("/api/team/Sam/remove", json!({}));
            assert!(lorefile(&root, &["team", "add", "Sam"]).1.contains("There is a draft under this name already, in hr"));
        }
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}

// ---------------------------------------------------------------------------
// The reviews of the joined candidate, 2026-12-10
// ---------------------------------------------------------------------------

/// A restaurant with an action, rows' rules and a metric: what Priya's screen says when Sam rewords a
/// sentence and, beside it, lets something through.
#[test]
fn a_reworded_sentence_hides_nothing_from_the_reviewer() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("hides");
    let shift = "entity: Shift\ndescription: One person's hours on one day.\nowner: Dana\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n  hours: { type: number, description: How long it is. }\n";
    let employee = "entity: Employee\ndescription: Somebody who works here.\nowner: Dana\nproperties:\n  employee_id: { type: string, key: true, description: Its number. }\n  name: { type: string, description: Full name., sensitivity: restricted }\n";
    let plan = "action: plan_shift\ndescription: Put somebody on the rota.\ninputs:\n  shift: Shift\nchecks: [HR-001]\napprovals:\n  - by: the shift manager\n";
    let other = "action: swap_shift\ndescription: Give a shift to somebody else.\ninputs:\n  shift: Shift\n";
    let hours = "metrics:\n  - metric: hours_worked\n    description: Hours on the rota.\n    source: { connection: staff_app, table: shifts, measure: sum(hours) }\n    basis: transactional\n    unit: hours\n    owner: Dana\n";
    let guard = format!("{}    sql: select * from shifts where hours > 12\n", RULES);
    for (f, t) in [("types/shift.yaml", shift), ("types/employee.yaml", employee), ("actions/plan_shift.yaml", plan), ("actions/swap_shift.yaml", other), ("logic/labour.yaml", hours), ("constraints/rules.yaml", guard.as_str()), ("sources/staff_app.yaml", "connection: staff_app\nkind: csv\npath: data\ndescription: The nightly export.\n")] {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), t).unwrap();
    }
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let review = |file: &str, text: String| {
        t.sam.ok("/api/edit", json!({ "file": file, "content": text }));
        t.sam.ok("/api/draft/ask", json!({}));
        let r = t.priya.get("/api/proposals/draft-sam/review");
        let card = t.priya.get("/api/proposals")["cards"]["draft-sam"].clone();
        t.sam.ok("/api/draft/discard", json!({}));
        (r["lets_through"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect::<Vec<_>>(), r["changes"].to_string(), card["chips"].to_string())
    };
    let reworded = |t: &str| t.replace("somebody on", "someone on").replace("One person's", "A person's").replace("Somebody who", "Someone who").replace("Hours on", "The hours on");
    let skip = "skips:\n  - { id: HR-001, reason: busy season, by: Sam, at: 2026-12-10 }\n";
    for (file, text, through, lines) in [
        ("actions/plan_shift.yaml", reworded(plan).replace("checks: [HR-001]\napprovals:\n  - by: the shift manager\n", skip), vec!["Plan shift no longer runs HR-001 (short_enough) (skipped: busy season).", "Nobody has to approve Plan shift any more. It was the shift manager."], vec!["guardrails it skips", "busy season", "who approves it", "the shift manager", "guardrails it checks", "someone on the rota"]),
        ("actions/plan_shift.yaml", plan.replace("approvals:\n  - by: the shift manager\n", ""), vec!["Nobody has to approve Plan shift any more. It was the shift manager."], vec!["who approves it"]),
        ("actions/plan_shift.yaml", plan.replace("the shift manager", "the floor manager"), vec![], vec!["the floor manager", "the shift manager"]),
        ("types/shift.yaml", format!("{}waivers:\n  - {{ rule: HR-001, row: 2, by: Sam, at: 2026-12-10, reason: agreed }}\n", reworded(shift)), vec!["HR-001 (short_enough) no longer holds for Shift 2: agreed."], vec!["rows let past a guardrail", "HR-001 for row 2: agreed", "A person's hours"]),
        ("types/employee.yaml", reworded(employee).replace(", sensitivity: restricted", ""), vec!["Employee's name is no longer restricted: AI apps read its values."], vec!["sensitivity", "restricted", "Someone who"]),
        ("logic/labour.yaml", hours.replace("unit: hours", "unit: minutes"), vec![], vec!["\"what\":\"unit\"", "minutes"]),
        ("logic/labour.yaml", hours.replace("table: shifts", "table: old_shifts"), vec![], vec!["the table", "old_shifts"]),
        ("constraints/rules.yaml", guard.replace("hours > 12\n", "hours > 99\n"), vec![], vec!["the SQL", "hours > 99"]),
        ("constraints/rules.yaml", guard.replace("hours <= 12", "hours <= 14"), vec![], vec!["the rule", "at most 12", "at most 14"]),
        ("constraints/rules.yaml", guard.replace("severity: block", "severity: warn"), vec!["HR-001 (short_enough) only warns now. It stopped an action before."], vec!["what it does"]),
        ("constraints/rules.yaml", format!("{}    private: true\n", guard), vec![], vec!["who may read it", "only those who ask for what is private"]),
        ("glossary.yaml", GLOSSARY.replace("means: Employee", "means: Employee\n    private: true"), vec![], vec!["who may read it"]),
    ] {
        let (got, all, chips) = review(file, text.clone());
        assert_eq!(got, through, "{}\n{}", text, all);
        assert_eq!(chips.contains("may let more through"), !through.is_empty(), "{}", chips);
        for l in lines {
            assert!(all.contains(l), "{} is not on the screen for\n{}\n{}", l, text, all);
        }
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

impl Browser {
    /// What the editor opens: the file's text, and which text that was (`X-Lorefile-Seen`).
    fn yaml(&self, file: &str, more: &[(&str, &str)]) -> (u16, String, String) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if !self.typed.is_empty() {
            h.push(("X-Lorefile-Me", self.typed));
        }
        h.extend(more);
        let (s, head, body) = raw(self.port, "GET", &format!("/api/yaml?file={}", file), &h, "");
        (s, body, head.lines().find_map(|l| l.strip_prefix("X-Lorefile-Seen: ")).unwrap_or("").to_string())
    }
}

/// The YAML editor opens the person's own draft, so a second save adds to the first; a save from an
/// editor that was left open is refused; everybody else, and a script, reads main.
#[test]
fn the_editor_opens_ones_own_draft_and_a_second_save_keeps_the_first() {
    if !has_git() {
        return;
    }
    let file = "types/shift.yaml";
    let from_page = [("X-Lorefile", "page")];
    for review in [false, true] {
        let (root, dir) = restaurant(if review { "editor-r" } else { "editor" });
        fs::write(dir.join("private.txt"), "").unwrap();
        let srv = serve(&root, if review { &["--allow-edit", "--require-review"] } else { &["--allow-edit"] });
        let t = team(srv.port);
        let main = fs::read_to_string(dir.join(file)).unwrap();
        for who in [&t.sam, &t.dana] {
            let save = |a: &str, b: &str| {
                let (s, text, seen) = who.yaml(file, &from_page);
                assert!(s == 200 && text.contains(a) && !seen.is_empty(), "{} {}", s, text);
                who.ok("/api/edit", json!({ "file": file, "content": text.replace(a, b), "seen": seen }));
            };
            let (_, opened, seen) = who.yaml(file, &from_page);
            save("How long it is.", "Without the break.");
            save("Its number in the staff app.", "Its number.");
            let (_, mine, _) = who.yaml(file, &from_page);
            assert!(mine.contains("Without the break.") && mine.contains("Its number."), "{}", mine);
            // the other tab, opened before both
            let (s, r) = who.post("/api/edit", json!({ "file": file, "content": opened.replace("One person's", "Somebody's"), "seen": seen }));
            assert!(s == 409 && r["changed"] == true && r["error"].as_str().unwrap().starts_with("types/shift.yaml was saved again since you opened it"), "{}", r);
            assert_eq!(who.yaml(file, &from_page).1, mine);
            // everybody else, a script that gives the name, and an AI app read main
            assert_eq!(t.priya.yaml(file, &from_page).1, main);
            assert_eq!(who.yaml(file, &[]).1, main);
            assert_eq!(who.yaml(file, &[("X-Lorefile", "write")]).1, main);
        }
        // Priya can't ask for Sam's by name
        assert_eq!(raw(srv.port, "GET", &format!("/api/yaml?file={}", file), &[("Cookie", &t.priya.cookie), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Sam")], "").2, main);
        assert_ne!(raw(srv.port, "GET", &format!("/api/yaml?file={}", file), &[("Cookie", &t.dana.cookie), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Sam")], "").2, t.sam.yaml(file, &from_page).1);
        // a file only the draft has, and one it takes out
        t.sam.ok("/api/edit", json!({ "file": "words/new.yaml", "content": A_WORD }));
        assert_eq!((t.sam.yaml("words/new.yaml", &from_page).1.as_str(), t.priya.yaml("words/new.yaml", &from_page).0), (A_WORD, 400));
        let (s, r) = t.sam.send("DELETE", "/api/file?file=glossary.yaml", &[], Some(&json!({})));
        assert_eq!(s, 200, "{}", r);
        // main's text, which a save puts back; the same text opened before it went is refused
        let (s, back, seen) = t.sam.yaml("glossary.yaml", &from_page);
        assert_eq!((s, back.as_str()), (200, GLOSSARY));
        let older = t.priya.yaml("glossary.yaml", &from_page).2;
        assert!(seen.starts_with("back-") && seen != older);
        assert_eq!(t.sam.post("/api/edit", json!({ "file": "glossary.yaml", "content": back, "seen": older })).0, 409);
        assert_eq!(t.priya.yaml("glossary.yaml", &from_page).1, GLOSSARY);
        // what was accepted has both
        if review {
            t.sam.ok("/api/draft/ask", json!({}));
            assert_eq!(t.priya.accept("draft-sam").0, 200);
        } else {
            t.sam.ok("/api/draft/publish", json!({}));
        }
        let now = fs::read_to_string(dir.join(file)).unwrap();
        assert!(now.contains("Without the break.") && now.contains("Its number."), "{}", now);
        // main moved under an editor that was open on it
        let (_, text, seen) = t.priya.yaml("types/employee.yaml", &from_page);
        fs::write(dir.join("types/employee.yaml"), text.replace("Somebody who", "Anybody who")).unwrap();
        assert_eq!(t.priya.post("/api/edit", json!({ "file": "types/employee.yaml", "content": text.replace("owner: Dana", "owner: Priya"), "seen": seen })).0, 409);
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}

/// What somebody's AI app suggests is theirs, whatever their name holds; and what an AI is told.
#[test]
fn a_persons_own_ai_is_theirs_whatever_the_name() {
    if !has_git() {
        return;
    }
    let (root, _) = restaurant("names-for");
    // 0.4.19's flow, where a person's AI suggestion waits as its own proposal (My branch off): the same
    // properties under My branch are in tests/my_branch.rs
    let srv = serve(&root, &["--allow-edit", "--require-review", "--suggestions-wait"]);
    let dana = Browser::open(srv.port, LOGIN, "Dana");
    let add = |n: &str| Browser::open(srv.port, dana.ok("/api/team", json!({ "name": n }))["added"]["token"].as_str().unwrap(), "");
    let priya = add("Priya");
    for (i, name) in ["Nikifor Petrov", "Kristofor", "Thor for Life", "For Sale", "O'Brien-for.Real", "Zlatan _for_ B."].iter().enumerate() {
        let me = add(name);
        let token = me.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
        let (_, said) = mcp(srv.port, &token, "propose_patch", json!({ "op": "add_term", "term": format!("rota{}", i), "means": "Shift", "reason": "x" }));
        assert!(said.contains(&format!("somebody other than {} accepts it in the web page", name)) && !said.contains("a person can accept it"), "{}", said);
        let (_, bundle) = mcp(srv.port, &token, "propose_bundle", json!({ "files": [{ "path": format!("words/w{}.yaml", i), "content": A_WORD.replace("rota", &format!("split{}", i)) }], "reason": "x" }));
        assert!(bundle.contains(&format!("somebody other than {} accepts it", name)), "{}", bundle);
        // the page's own tool runner says whose page it was
        let (s, r) = me.post("/api/tool", json!({ "name": "propose_patch", "arguments": { "op": "add_term", "term": format!("tool{}", i), "means": "Shift", "reason": "x" } }));
        assert_eq!(s, 200, "{}", r);
        let list = me.get("/api/proposals");
        let mine: Vec<&Json> = list["proposals"].as_array().unwrap().iter().filter(|p| p["status"] == "pending" && p["via"].as_str().unwrap().contains(name)).collect();
        assert_eq!(mine.len(), 3, "{}", list);
        for p in &mine {
            assert_eq!(p["mine"], true, "not in one's own Needs you: {}", p);
            let (s, r) = me.accept(p["id"].as_str().unwrap());
            assert!(s == 403 && r["error"].as_str().unwrap().contains("what your AI app suggests counts as yours"), "{} {} {}", name, p["via"], r);
        }
        let waits = |b: &Browser| b.get("/api/summary")["proposals_pending"].as_u64().unwrap();
        assert_eq!(waits(&priya) - waits(&me), 3);
        // somebody else can, the owner too, and History names both
        assert_eq!(dana.accept(mine[0]["id"].as_str().unwrap()).0, 200);
        for p in &mine[1..] {
            assert_eq!(priya.accept(p["id"].as_str().unwrap()).0, 200, "{}", p["via"]);
        }
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// The second review of the review screen, 2026-12-10 (`tests/review_unseen.rs` has the general tests)
// ---------------------------------------------------------------------------

/// The restaurant with two areas, rows to hide, an approval, a function and a metric on its own SQL.
fn staffed(tag: &str) -> (PathBuf, PathBuf) {
    let (root, dir) = restaurant(tag);
    for (f, t) in [
        ("ontology.yaml", "name: hr\nformat: 5\ndescription: A restaurant's people and shifts.\nparams: { longest: 12 }\nareas:\n  - name: People\n    description: Who works here.\n    entities: [Employee, Pay]\n  - name: Rota\n    description: Who works when.\n    entities: [Shift, NightShift]\n"),
        ("types/employee.yaml", "entity: Employee\ndescription: Somebody who works here.\nowner: Dana\nproperties:\n  employee_id: { type: string, key: true, description: Its number. }\n  name: { type: string, sensitivity: restricted, description: Full name. }\nrelationships:\n  first_shift: { to: Shift, cardinality: one-to-one, private: true, description: Where it began. }\n"),
        ("types/pay.yaml", "entity: Pay\nprivate: true\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n  hourly: { type: number, unit: GBP, description: Pay for one hour. }\n"),
        ("types/shift.yaml", "entity: Shift\ndescription: One person's hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n  hours: { type: number, description: How long it is. }\n  late: { type: boolean, description: It ends after midnight. }\nrelationships:\n  worked_by: { to: Employee, cardinality: many-to-one, description: Who works it. }\n"),
        ("types/night.yaml", "entity: NightShift\nextends: Shift\nwhere: { late: [true, false] }\ndescription: A shift at night.\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: HR-001\n    name: short_enough\n    applies_to: Shift\n    rule: hours <= {{longest}}\n    severity: block\n  - id: HR-010\n    name: nights_are_short\n    applies_to: NightShift\n    rule: hours <= 10\n    severity: block\n"),
        ("actions/plan_shift.yaml", "action: plan_shift\ndescription: Put somebody on the rota.\ninputs:\n  shift: Shift\nchecks: [HR-001]\napprovals:\n  - by: the shift manager\n"),
        ("logic/send.yaml", "function: send_rota\ndescription: Send the rota.\ninputs: { day: date }\nruns: { kind: manual }\n"),
        ("logic/wages.yaml", "metric: wage_bill\ndescription: Wages.\nsql: select sum(hours) from shifts\nunit: GBP\nbasis: transactional\nowner: Dana\n"),
        ("glossary.yaml", "terms:\n  - term: staff\n    means: Employee\n"),
    ] {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), t).unwrap();
    }
    (root, dir)
}

/// An AI app that may read and suggest what is private, and the bundles it sends: the files with each
/// `(file, from, to)` replaced.
struct Bundles<'a> {
    port: u16,
    dir: &'a Path,
    claude: String,
}

impl Bundles<'_> {
    fn new<'a>(root: &Path, port: u16, dir: &'a Path) -> Bundles<'a> {
        let (ok, said) = lorefile(root, &["token", "add", "claude", "--level", "propose", "--private"]);
        assert!(ok, "{}", said);
        Bundles { port, dir, claude: said.split_whitespace().find(|w| w.starts_with("lft_")).unwrap().to_string() }
    }

    fn send(&self, edits: &[(&str, &str, &str)]) -> String {
        let mut files: Vec<(&str, String)> = Vec::new();
        for (f, a, b) in edits {
            if !files.iter().any(|(g, _)| g == f) {
                files.push((f, fs::read_to_string(self.dir.join(f)).unwrap()));
            }
            let text = &mut files.iter_mut().find(|(g, _)| g == f).unwrap().1;
            assert!(text.contains(a), "{} is not in {}", a, text);
            *text = text.replace(a, b);
        }
        let files: Vec<Json> = files.iter().map(|(f, t)| json!({ "path": f, "content": t })).collect();
        queued(&mcp(self.port, &self.claude, "propose_bundle", json!({ "files": files, "reason": "a tidy-up", "include_private": true })).1)
    }
}

fn texts(v: &Json) -> Vec<String> {
    v.as_array().unwrap_or_else(|| panic!("{}", v)).iter().map(|l| l.as_str().unwrap().to_string()).collect()
}

fn cards(b: &Browser, id: &str, group: &str) -> Vec<Json> {
    let p = b.get(&format!("/api/proposals/{}/changes?group={}", id, group));
    p["groups"].as_array().unwrap().iter().flat_map(|g| g["changes"].as_array().unwrap().clone()).collect()
}

/// B1: under another name, what hid a value or held an action back goes with a line of its own, in the box
/// at the top too.
#[test]
fn a_new_name_hides_nothing_from_the_reviewer() {
    if !has_git() {
        return;
    }
    let (root, dir) = staffed("renames");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let b = Bundles::new(&root, srv.port, &dir);
    let (e, s, g, o, p, a) = ("types/employee.yaml", "types/shift.yaml", "glossary.yaml", "ontology.yaml", "types/pay.yaml", "actions/plan_shift.yaml");
    let open = (e, "sensitivity: restricted, ", "");
    let called = |new: &'static str| -> Vec<(&str, &str, &str)> {
        let (entity, to, means, list) = match new {
            "Staff" => ("entity: Staff", "to: Staff", "means: Staff", "[Staff, "),
            "employee" => ("entity: employee", "to: employee", "means: employee", "[employee, "),
            _ => ("entity: Crew", "to: Crew", "means: Crew", "[Crew, "),
        };
        vec![(e, "entity: Employee", entity), (s, "to: Employee", to), (g, "means: Employee", means), (o, "[Employee, ", list), open]
    };
    let with = |mut l: Vec<(&'static str, &'static str, &'static str)>, more: (&'static str, &'static str, &'static str)| {
        l.push(more);
        l
    };
    let pay = vec![(p, "entity: Pay\nprivate: true", "entity: Wages"), (o, "Pay]", "Wages]")];
    for (edits, through, lines) in [
        (called("Crew"), vec!["Crew's name is no longer restricted: AI apps read its values."], vec!["renamed Employee → Crew", "\"before\":\"restricted\""]),
        (called("Staff"), vec!["Staff's name is no longer restricted: AI apps read its values."], vec!["renamed Employee → Staff", "\"before\":\"restricted\""]),
        (called("employee"), vec!["Employee's name is no longer restricted: AI apps read its values."], vec!["renamed Employee → employee", "\"before\":\"restricted\""]),
        (with(called("Crew"), (g, "terms:\n", "terms:\n  - term: Employee\n    means: Crew\n")), vec!["Crew's name is no longer restricted: AI apps read its values."], vec!["renamed Employee → Crew", "\"before\":\"restricted\""]),
        (pay.clone(), vec!["Wages (Pay before) is no longer private: AI apps and exports read it."], vec!["renamed Pay → Wages"]),
        (with(pay, (g, "terms:\n", "terms:\n  - term: Pay\n    means: Wages\n")), vec!["Wages (Pay before) is no longer private: AI apps and exports read it."], vec!["renamed Pay → Wages"]),
        // another shape as well: nobody can say that it is the same one
        (vec![(p, "entity: Pay\nprivate: true", "entity: Wages"), (p, "hourly:", "by_the_hour:"), (o, "Pay]", "Wages]")], vec!["Pay, which was private, is gone, and Wages is new: AI apps may read there what they didn't before."], vec!["only those who ask for what is private", "Pay for one hour."]),
        (vec![(e, "name: { type: string, sensitivity: restricted, description: Full name. }", "full_name: { type: string, description: First and last name. }")], vec!["Employee's name, which was restricted, is gone. New there, and not restricted: full_name."], vec!["\"before\":\"restricted\"", "First and last name."]),
        (vec![(a, "action: plan_shift", "action: schedule_shift"), (a, "approvals:\n  - by: the shift manager\n", "")], vec!["Plan shift is gone, and Schedule shift, which takes the same, is new:", "Nobody has to approve Schedule shift any more. It was the shift manager."], vec!["\"before\":\"the shift manager\""]),
        // a link goes by its entity's name: each key of it is still compared, and one that goes says what it said
        (called("Crew").into_iter().filter(|x| *x != open).chain([(e, "one-to-one, private: true", "one-to-one")]).collect(), vec!["The link Crew.first_shift (Employee.first_shift before) is no longer private: AI apps and exports read it."], vec!["renamed Employee → Crew"]),
        (called("Crew").into_iter().filter(|x| *x != open).chain([(e, "relationships:\n  first_shift: { to: Shift, cardinality: one-to-one, private: true, description: Where it began. }\n", "")]).collect(), vec![], vec!["Where it began.", "only those who ask for what is private"]),
        // nothing is let through where the new one hides and holds back the same
        (vec![(a, "action: plan_shift", "action: schedule_shift")], vec![], vec!["\"before\":\"the shift manager\"", "\"after\":\"the shift manager\""]),
        (called("Crew").into_iter().filter(|x| *x != open).collect(), vec![], vec!["renamed Employee → Crew"]),
    ] {
        let id = b.send(&edits);
        let r = t.priya.get(&format!("/api/proposals/{}/review", id));
        let all = json!(cards(&t.priya, &id, "all")).to_string();
        assert_eq!(texts(&r["lets_through"]), through, "{:?}\n{}", edits, all);
        let chips = t.priya.get("/api/proposals")["cards"][&id]["chips"].to_string();
        assert_eq!(chips.contains("may let more through"), !through.is_empty(), "a bundle is marked in the list: {}", chips);
        for l in lines {
            assert!(all.contains(l), "{} is not on the screen for {:?}\n{}", l, edits, all);
        }
        t.priya.ok("/api/proposals/dismiss", json!({ "id": id, "why": "no" }));
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// B2: Accept beside an area takes what its cards show. The space's own keys and what is in no area wait for
/// Accept all, with a card of their own; and a press grades nothing that it didn't show.
#[test]
fn accept_beside_one_area_takes_only_what_it_shows() {
    if !has_git() {
        return;
    }
    let (root, dir) = staffed("areas");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let b = Bundles::new(&root, srv.port, &dir);
    let reworded = ("types/employee.yaml", "Somebody who", "Someone who");
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
    let others = ["ontology.yaml", "constraints/rules.yaml", "logic/send.yaml", "logic/wages.yaml"];
    let before: Vec<String> = others.iter().map(|f| read(f)).collect();
    let id = b.send(&[reworded, ("ontology.yaml", "longest: 12", "longest: 99"), ("logic/send.yaml", "Send the rota.", "Send it."), ("logic/wages.yaml", "sum(hours)", "sum(hours) * 2")]);
    let r = t.priya.get(&format!("/api/proposals/{}/review", id));
    assert_eq!((r["line"].as_str().unwrap(), r["total"].as_u64()), ("~1 entity \u{b7} ~1 guardrail \u{b7} ~1 metric \u{b7} ~1 function \u{b7} ~the space itself", Some(5)));
    let names = |group: &str| cards(&t.priya, &id, group).iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((names("area:People"), names("area:Rota")), (vec!["Employee".to_string()], vec!["HR-001".to_string()]));
    assert_eq!(names("all").len(), 5);
    let press = |group: &str| {
        let seen = t.priya.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
        t.priya.post("/api/proposals/accept_group", json!({ "id": id, "groups": [group], "seen": seen }))
    };
    // HR-001 reads a param, and the param is the space's: its area alone has nothing to write
    let (s, said) = press("area:Rota");
    assert!(s == 409 && said["error"].as_str().unwrap().contains("comes with Accept all"), "{}", said);
    let (s, said) = press("area:People");
    assert!(s == 200 && said["summary"].as_str().unwrap().contains("4 of its changes still wait"), "{}", said);
    assert!(read("types/employee.yaml").contains("Someone who"));
    assert_eq!(others.iter().map(|f| read(f)).collect::<Vec<_>>(), before);
    let graded = read("trust.yaml");
    assert!(graded.contains("Employee: { grade: accepted, by: \"Priya via page\"") && !["HR-001", "send_rota", "wage_bill"].iter().any(|n| graded.contains(n)), "{}", graded);
    // all of the rest, once it was read
    assert_eq!(t.priya.accept(&id).0, 200);
    assert!(read("ontology.yaml").contains("longest: 99") && read("logic/wages.yaml").contains("* 2") && read("trust.yaml").contains("wage_bill"));

    // a bundle about the space alone says so, has a card to open, and no group
    let id = b.send(&[("ontology.yaml", "format: 5\n", "format: 5\ntime_zone: Asia/Tokyo\n")]);
    let r = t.priya.get(&format!("/api/proposals/{}/review", id));
    assert_eq!((r["line"].as_str(), r["total"].as_u64(), r["areas"].as_array().unwrap().len()), (Some("~the space itself"), Some(1), 0), "{}", r);
    assert!(json!(cards(&t.priya, &id, "all")).to_string().contains("Asia/Tokyo"));

    // a new entity that needs a source nobody else reads takes it along; a function in no area can't come along
    let more = json!([
        { "path": "types/guest.yaml", "content": "entity: Guest\narea: People\ndescription: Somebody who eats here.\nproperties:\n  guest_id: { type: string, key: true, description: Its number. }\n" },
        { "path": "actions/mail.yaml", "content": "action: mail_guest\ndescription: Write to a guest.\ninputs: { guest: Guest }\ndoes: send_mail\n" },
        { "path": "logic/mail.yaml", "content": "function: send_mail\ndescription: Send a mail.\nruns: { kind: manual }\n" },
    ]);
    let id = queued(&mcp(srv.port, &b.claude, "propose_bundle", json!({ "files": more, "reason": "guests", "include_private": true })).1);
    let seen = t.priya.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
    let (s, said) = t.priya.post("/api/proposals/accept_group", json!({ "id": id, "groups": ["area:People"], "seen": seen }));
    assert!(s == 409 && said["error"].as_str().unwrap().contains("send_mail") && !dir.join("types/guest.yaml").exists(), "{} {}", s, said);

    // a large draft is accepted whole: no Accept beside an area
    let words: String = (0..60).map(|i| format!("  - term: word{}\n    means: Shift\n", i)).collect();
    t.sam.ok("/api/edit", json!({ "file": "glossary.yaml", "content": read("glossary.yaml") + &words }));
    t.sam.ok("/api/draft/ask", json!({}));
    let r = t.priya.get("/api/proposals/draft-sam/review");
    assert_eq!((r["large"].as_bool(), r["can"]["accept"].as_bool(), r["can"]["groups"].as_bool()), (Some(true), Some(true), Some(false)), "{}", r["can"]);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// S2: the box says what the save gate holds back from an agent, and an approval that is only sometimes needed.
#[test]
fn the_box_says_what_the_gate_already_counts_as_softer() {
    if !has_git() {
        return;
    }
    let (root, dir) = staffed("softer");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    for (file, from, to, says) in [
        ("types/night.yaml", "[true, false]", "[true]", "Which rows are Night shift changes, and HR-010 (nights_are_short) is on them: it may stop fewer."),
        ("ontology.yaml", "format: 5\n", "format: 5\ntime_zone: Asia/Tokyo\n", "The space's time zone changes, which decides what day a blocking guardrail reads: one may stop less."),
        ("actions/plan_shift.yaml", "- by: the shift manager", "- by: the shift manager\n    when: shift.hours > 100", "Plan shift is approved only sometimes now: the shift manager when shift.hours > 100. Before, the shift manager always did."),
    ] {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        t.sam.ok("/api/edit", json!({ "file": file, "content": text.replace(from, to) }));
        t.sam.ok("/api/draft/ask", json!({}));
        assert_eq!(texts(&t.priya.get("/api/proposals/draft-sam/review")["lets_through"]), [says]);
        assert!(t.priya.get("/api/proposals")["cards"]["draft-sam"]["chips"].to_string().contains("may let more through"));
        t.sam.ok("/api/draft/discard", json!({}));
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// S3: in a space kept under `Types/`, `Constraints/` and `Glossary.yaml`, what Lorefile files itself goes
/// there, for somebody alone, with history and without. A second spelling that somebody typed is refused.
#[test]
fn what_lorefile_files_itself_goes_where_the_space_keeps_it() {
    if !has_git() {
        return;
    }
    for flags in [&["--allow-edit"][..], &["--allow-edit", "--no-history"]] {
        let (root, dir) = restaurant(&format!("capitals{}", flags.len()));
        for (a, b) in [("types", "Types"), ("constraints", "Constraints"), ("actions", "Actions"), ("glossary.yaml", "Glossary.yaml")] {
            // by way of another name: to a Mac the two are one
            fs::rename(dir.join(a), dir.join("between")).unwrap();
            fs::rename(dir.join("between"), dir.join(b)).unwrap();
        }
        for d in ["Sources", "Logic", "Fields"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join("Sources/till.yaml"), "connection: till\nkind: csv\npath: data\ndescription: The till.\n").unwrap();
        let srv = serve(&root, flags);
        let dana = Browser::open(srv.port, LOGIN, "Dana");
        let guest = "entity: Guest\ndescription: Somebody who eats here.\nproperties:\n  guest_id: { type: string, key: true, description: Its number. }\n";
        for (path, body, file) in [
            ("/api/create", json!({ "kind": "type", "name": "Guest", "content": guest }), "Types/guest.yaml"),
            ("/api/patch", json!({ "op": "add_type", "name": "Supplier", "description": "Who we buy from.", "key": "supplier_id" }), "Types/supplier.yaml"),
            ("/api/patch", json!({ "op": "add_term", "term": "rota", "means": "Shift" }), "Glossary.yaml"),
            ("/api/patch", json!({ "op": "add_constraint", "id": "HR-009", "name": "some_hours", "applies_to": "Shift", "rule": "hours > 0" }), "Constraints/shift.yaml"),
            ("/api/patch", json!({ "op": "add_metric", "metric": "hours_worked", "description": "Hours.", "connection": "till", "table": "shifts", "measure": "sum(hours)" }), "Logic/metrics.yaml"),
        ] {
            let r = dana.ok(path, body);
            assert_eq!(r["file"].as_str(), Some(file), "{}", r);
        }
        let (s, said) = mcp(srv.port, AGENT, "propose_patch", json!({ "op": "add_type", "name": "Order", "description": "What a table asks for.", "key": "order_id", "reason": "r" }));
        assert!(s == 200 && said.contains("Types/order.yaml"), "{}", said);
        let (s, r) = dana.post("/api/edit", json!({ "file": "types/typed.yaml", "content": guest.replace("Guest", "Typed") }));
        assert!(s == 400 && r["error"].as_str().unwrap().contains("Use `Types`"), "{}", r);
        // a name that is taken stays taken, however it is spelled
        let (s, r) = dana.post("/api/create", json!({ "kind": "type", "name": "guest", "content": guest.replace("Guest", "guest") }));
        assert!(s == 400 && r["error"].as_str().unwrap().contains("Types/guest.yaml already exists"), "{}", r);
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}

/// S5: the draft takes a file out that `main` changed. The editor puts it back, so the rest of the draft goes on.
#[test]
fn a_file_taken_out_that_main_changed_can_be_put_back() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("back");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let from_page = [("X-Lorefile", "page")];
    let (_, shift, seen) = t.sam.yaml("types/shift.yaml", &from_page);
    t.sam.ok("/api/edit", json!({ "file": "types/shift.yaml", "content": shift.replace("How long it is.", "Without the break."), "seen": seen }));
    assert_eq!(t.sam.send("DELETE", "/api/file?file=glossary.yaml", &[], Some(&json!({}))).0, 200);
    t.dana.ok("/api/edit", json!({ "file": "glossary.yaml", "content": format!("{}  - term: rota\n    means: Shift\n", GLOSSARY) }));
    t.dana.ok("/api/draft/ask", json!({}));
    assert_eq!(t.priya.accept("draft-dana").0, 200);
    let (s, r) = t.sam.post("/api/draft/update", json!({}));
    assert!(s == 409 && r["error"].as_str().unwrap().contains("Open glossary.yaml and press Save, which puts it back"), "{}", r);
    let (_, text, seen) = t.sam.yaml("glossary.yaml", &from_page);
    assert!(text.contains("rota"), "what main has now: {}", text);
    t.sam.ok("/api/edit", json!({ "file": "glossary.yaml", "content": text, "seen": seen }));
    t.sam.ok("/api/draft/update", json!({}));
    assert_eq!(t.sam.send("DELETE", "/api/file?file=glossary.yaml", &[], Some(&json!({}))).0, 200, "and out again, now that it is main's text that goes");
    t.sam.ok("/api/draft/ask", json!({}));
    assert_eq!(t.priya.accept("draft-sam").0, 200);
    assert!(!dir.join("glossary.yaml").exists() && fs::read_to_string(dir.join("types/shift.yaml")).unwrap().contains("Without the break."));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// Two new files with names that a Mac takes for one, in one draft: an accepted guardrail would be lost.
#[test]
fn two_new_names_that_are_one_file_somewhere_never_make_a_draft() {
    if !has_git() {
        return;
    }
    let (root, _) = restaurant("accents");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    t.sam.ok("/api/edit", json!({ "file": "words/na\u{323}\u{302}p.yaml", "content": RULES }));
    for other in ["words/na\u{302}\u{323}p.yaml", "words/n\u{1ead}p.yaml", "words/N\u{1eac}P.yaml", "Words/other.yaml", "words./other.yaml"] {
        let (s, r) = t.sam.post("/api/edit", json!({ "file": other, "content": A_WORD }));
        assert!(s == 400 && r["error"].as_str().unwrap().contains("differ only in capitals"), "{} {}", other, r);
    }
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// The address a token goes to is the owner's to set, once there are people.
#[test]
fn only_the_owner_sets_where_the_space_is_shared() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("share");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    let (ours, theirs) = (root.join("ours.git"), root.join("theirs.git"));
    for r in [&ours, &theirs] {
        git(&root, &["init", "-q", "--bare", r.to_str().unwrap()]);
    }
    t.dana.ok("/api/git/remote", json!({ "url": ours.to_str().unwrap() }));
    for more in [vec![], vec![("X-Lorefile", "write")]] {
        let (s, r) = t.sam.send("POST", "/api/git/remote", &more, Some(&json!({ "url": theirs.to_str().unwrap(), "by": "Dana" })));
        assert!(s == 400 && r["error"].as_str().unwrap().starts_with("Only the owner of this server sets the address"), "{}", r);
    }
    assert_eq!(git(&dir, &["remote", "get-url", "origin"]), ours.to_str().unwrap());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// A clash says main's value and what works, and that works; what a merge can't keep is said.
#[test]
fn a_clash_says_what_to_do_and_it_works() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("wayout");
    fs::write(dir.join("constraints/rules.yaml"), RULES).unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let save = |b: &Browser, file: &str, text: String| b.ok("/api/edit", json!({ "file": file, "content": text }));
    save(&t.dana, "constraints/rules.yaml", RULES.replace("<= 12", "<= 10"));
    save(&t.sam, "constraints/rules.yaml", RULES.replace("<= 12", "<= 14"));
    t.sam.word("rota");
    t.dana.ok("/api/draft/publish", json!({}));
    let (s, r) = t.sam.post("/api/draft/update", json!({}));
    assert!(s == 409 && r["error"].as_str().unwrap().ends_with("Set it to what main has (hours <= 10), press Update my branch, then change it. Or discard your branch."), "{}", r);
    save(&t.sam, "constraints/rules.yaml", RULES.replace("<= 12", "<= 10"));
    t.sam.ok("/api/draft/update", json!({}));
    save(&t.sam, "constraints/rules.yaml", RULES.replace("<= 12", "<= 14"));
    t.sam.ok("/api/draft/publish", json!({}));
    assert!(fs::read_to_string(dir.join("constraints/rules.yaml")).unwrap().contains("<= 14") && fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("rota"));
    // a comment on a word that Dana took out
    let now = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    save(&t.sam, "glossary.yaml", now.replace("  - term: rota", "  # ask the cook\n  - term: rota"));
    save(&t.dana, "glossary.yaml", now[..now.find("  - term: rota").unwrap()].to_string());
    t.dana.ok("/api/draft/publish", json!({}));
    let r = t.sam.ok("/api/draft/update", json!({}));
    assert!(r["summary"].as_str().unwrap().ends_with("A comment of yours was left out of glossary.yaml: \u{201c}ask the cook\u{201d}"), "{}", r);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// A metric nobody read stays so when the source it reads changes; a check that only gets new words stays
/// one, and the screen says both as they are.
#[test]
fn a_grade_is_what_the_screen_said_it_would_be() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("grades");
    let metric = |n: &str| format!("metric: {}\ndescription: Hours on the rota.\nsource: {{ connection: staff_app, table: shifts, measure: sum(hours) }}\nowner: Dana\n", n);
    let source = "connection: staff_app\nkind: csv\npath: data\ndescription: The nightly export.\n";
    for (f, t) in [("logic/a.yaml", metric("checked_hours")), ("logic/b.yaml", metric("nobody_read")), ("logic/c.yaml", metric("accepted_hours")), ("sources/staff_app.yaml", source.to_string())] {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), t).unwrap();
    }
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let t = team(srv.port);
    t.dana.ok("/api/trust", json!({ "op": "accept", "kind": "metric", "name": "checked_hours" }));
    t.dana.ok("/api/trust", json!({ "op": "check", "kind": "metric", "name": "checked_hours", "against": "staff_app", "note": "one week" }));
    t.dana.ok("/api/trust", json!({ "op": "accept", "kind": "metric", "name": "accepted_hours" }));
    let grade = |n: &str| mcp(srv.port, AGENT, "describe", json!({ "name": n })).1;
    assert!(grade("checked_hours").contains("Dana") && !grade("nobody_read").contains("Accepted by"));
    let accept = |file: &str, text: String| {
        t.sam.ok("/api/edit", json!({ "file": file, "content": text }));
        t.sam.ok("/api/draft/ask", json!({}));
        let notes = t.priya.get("/api/proposals/draft-sam/review")["notes"].to_string();
        assert_eq!(t.priya.accept("draft-sam").0, 200);
        (notes, fs::read_to_string(dir.join("trust.yaml")).unwrap())
    };
    // new words: the check stays, and is said to
    let (notes, trust) = accept("logic/a.yaml", metric("checked_hours").replace("Hours on the rota.", "Hours on the rota, breaks too."));
    assert!(notes.contains("Checked hours is checked by Dana and stays so: only its words change."), "{}", notes);
    assert!(trust.contains("grade: checked"), "{}", trust);
    // the source moves: nobody read the three metrics
    let (notes, trust) = accept("sources/staff_app.yaml", source.replace("path: data", "path: export"));
    assert!(notes.contains("Accepted hours is accepted by Dana and stays so: only what it reads changes.") && notes.contains("Checked hours is checked by Dana, against rows it will no longer read."), "{}", notes);
    assert!(!trust.contains("grade: checked") && !trust.contains("nobody_read"), "{}", trust);
    let of = |n: &str| trust.lines().find(|l| l.trim_start().starts_with(&format!("{}:", n))).unwrap_or("").to_string();
    assert!(of("checked_hours").contains("Dana") && of("accepted_hours").contains("Dana"), "{}", trust);
    assert!(!grade("nobody_read").contains("Priya") && !grade("accepted_hours").contains("Priya"), "{}", grade("nobody_read"));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// History names the guardrail first, a source too, and how many more there are. The first lines, the
/// sign-in page and an owner with nobody else say what is so.
#[test]
fn what_people_read_is_so() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("words");
    fs::write(dir.join("constraints/rules.yaml"), RULES).unwrap();
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    assert!(srv.said().contains("Edit    on: edits on the page wait on drafts") && !srv.said().contains("agents write YAML"), "{}", srv.said());
    let dana = Browser::open(srv.port, LOGIN, "Dana");
    dana.word("early");
    assert!(dana.ok("/api/draft/ask", json!({}))["summary"].as_str().unwrap().contains("there is nobody else here yet"));
    dana.ok("/api/draft/discard", json!({}));
    let t = team(srv.port);
    let (_, _, page) = raw(srv.port, "GET", "/", &[], "");
    assert!(page.contains("Were you given a link?"), "{}", page);
    for (f, text) in [("types/shift.yaml", fs::read_to_string(dir.join("types/shift.yaml")).unwrap().replace("One person's", "A person's")), ("types/employee.yaml", fs::read_to_string(dir.join("types/employee.yaml")).unwrap().replace("Somebody", "Someone")), ("constraints/rules.yaml", RULES.replace("block", "warn")), ("sources/app.yaml", "connection: staff_app\nkind: csv\npath: data\ndescription: The export.\n".into())] {
        t.sam.ok("/api/edit", json!({ "file": f, "content": text }));
    }
    t.sam.word("rota");
    t.sam.ok("/api/draft/ask", json!({}));
    let r = t.priya.get("/api/proposals/draft-sam/review");
    assert!(r["notes"].to_string().contains("you can undo this from History.") && !r["notes"].to_string().contains("decided card"), "{}", r["notes"]);
    assert_eq!(t.priya.accept("draft-sam").0, 200);
    assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "Accept Sam's draft: short_enough, Employee, Shift and 2 more");
    drop(srv);
    // alone, the sign-in page is as it was
    let (root2, _) = restaurant("words-alone");
    let srv = serve(&root2, &["--allow-edit"]);
    assert!(!raw(srv.port, "GET", "/", &[], "").2.contains("Were you given a link?"));
    drop(srv);
    for r in [root, root2] {
        let _ = fs::remove_dir_all(&r);
    }
}

/// With a required review the page hands an agent on this computer no `--allow-edit`: every command it
/// shows goes through the one place that looks.
#[test]
fn no_command_on_the_page_skips_a_required_review() {
    let page = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/index.html")).unwrap();
    assert!(page.contains("const agentWrites = () => !!(O.editable && !(AUTH && AUTH.review_required));"));
    let mut seen = 0;
    for (i, _) in page.match_indices("lorefile mcp --dir").chain(page.match_indices("args: ['mcp'")) {
        let line = page[i..].lines().next().unwrap();
        // one without it is fine: what such an agent sends waits
        let Some(at) = line.find("--allow-edit") else { continue };
        assert!(line[..at].contains("agentWrites() ?"), "{}", line);
        seen += 1;
    }
    assert_eq!(seen, 2, "Claude Code's and Claude Desktop's");
}

/// A secret that Kubernetes mounts is a link to a link to a plain file: the tokens in it count, as they
/// did. A device, a pipe or a folder in its place is not read, and a linked `.lorefile` is named as such.
#[test]
fn a_mounted_sign_in_file_is_read_through_its_link() {
    let (root, _) = restaurant("mounted");
    let own = root.join(".lorefile");
    let secret = root.with_extension("secret");
    let _ = fs::remove_dir_all(&secret);
    fs::create_dir_all(secret.join("..2026")).unwrap();
    fs::create_dir_all(&own).unwrap();
    let (login, agent) = ("mounted-login-0123456789-abcdefghijklmn", "mounted-agent-0123456789-abcdefghijklmn");
    fs::write(secret.join("..2026/auth.toml"), format!("token = \"{}\"\nagent_token = \"{}\"\n", login, agent)).unwrap();
    let link = |to: &Path, at: &Path| {
        let _ = fs::remove_file(at);
        std::os::unix::fs::symlink(to, at).unwrap();
    };
    link(Path::new("..2026"), &secret.join("..data"));
    link(&secret.join("..data/auth.toml"), &own.join("auth.toml"));
    // named tokens and people, moved out and linked, as somebody may have done
    let made = lorefile(&root, &["token", "add", "nightly", "--level", "read"]).1.split_whitespace().find(|w| w.starts_with("lft_") && w.len() > 10).unwrap().to_string();
    fs::rename(own.join("tokens.json"), secret.join("tokens.json")).unwrap();
    link(&secret.join("tokens.json"), &own.join("tokens.json"));
    for _ in 0..2 {
        let srv = start(&root, &["--allow-edit"], &[]);
        assert_eq!((mcp(srv.port, agent, "summary", json!({})).0, mcp(srv.port, &made, "summary", json!({})).0), (200, 200), "{}", srv.said());
        assert_eq!(raw(srv.port, "GET", &format!("/?token={}", login), &[], "").0, 303);
    }
    // what never ends, or answers nobody, is not waited for: the server starts, with tokens of its own
    let pipe = secret.join("pipe");
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    for odd in [Path::new("/dev/zero"), &pipe, &secret] {
        link(odd, &own.join("auth.toml"));
        let srv = start(&root, &["--allow-edit"], &[]);
        assert_eq!(mcp(srv.port, agent, "summary", json!({})).0, 401, "{}", odd.display());
    }
    // the folder itself a link, in a repository
    if has_git() {
        fs::remove_dir_all(&own).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(secret.join("auth.toml"), format!("token = \"{}\"\nagent_token = \"{}\"\n", login, agent)).unwrap();
        link(&secret, &own);
        let srv = start(&root, &["--allow-edit"], &[]);
        assert!(srv.said().contains(".lorefile is a link, and Lorefile keeps none of its own files behind one") && !srv.said().contains(".gitignore"), "{}", srv.said());
    }
    for d in [&root, &secret] {
        let _ = fs::remove_dir_all(d);
    }
}
