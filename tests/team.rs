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
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(root: &Path, extra: &[&str]) -> Server {
    let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    cmd.args(["serve", "--dir", root.to_str().unwrap(), "--port", &port.to_string(), "--no-examples"]).args(extra).stdout(Stdio::null()).stderr(Stdio::null());
    if !extra.contains(&"--no-auth") {
        cmd.args(["--token", LOGIN, "--agent-token", AGENT]);
    }
    let child = cmd.env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_AGENT_TOKEN").env_remove("LOREFILE_PUBLIC_URL").spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, port }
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
    let srv = serve(&root, &["--allow-edit"]);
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
    let srv = serve(&root, &["--allow-edit"]);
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
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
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
    assert!(s == 409 && r["error"].as_str().unwrap().contains("the word \"rota\" (its description) was changed on main and in your draft"), "{}", r);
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
    let srv = serve(&root, &["--allow-edit"]);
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
    assert!(!dir.join(".lorefile/draft-reviews.json").exists());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
