//! My branch (specs/2026-12-15-my-branch.md), end to end with the real binary: a person's own AI saves to
//! that person's branch, they and their AIs read it at once, everyone else reads main, and one Publish
//! (or another person's Accept, part of it or all) takes it to main. The made-up team: Dana owns the
//! server, Sam and Priya are on it, Sam connects Claude.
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
    let root = std::env::temp_dir().join(format!("lorefile-my-branch-{}-{}", tag, std::process::id()));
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


fn text_of(said: &str) -> Json {
    serde_json::from_str(said).unwrap_or_else(|_| panic!("not JSON: {}", said))
}

/// Sam's Claude: a token Sam made on the page, which suggests for Sam.
fn sams_claude(t: &Team) -> String {
    t.sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string()
}

fn priyas_claude(t: &Team) -> String {
    t.priya.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string()
}

/// Publish as this person, sending what their Publish screen shows (the branch's tip).
fn publish(who: &Browser) -> (u16, Json) {
    let tip = who.get("/api/draft/saves")["tip"].clone();
    who.post("/api/draft/publish", json!({ "tip": tip }))
}

/// A save that went to the branch: its id.
fn saved(said: &str) -> String {
    let j = text_of(said);
    assert_eq!(j["saved_to"], "your branch", "{}", said);
    j["queued"].as_str().unwrap().to_string()
}

#[test]
fn sams_ai_saves_to_sams_branch_builds_on_it_and_one_publish_takes_it_to_main() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("story");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    let theirs = priyas_claude(&t);

    // save 1: a new entity, at once in Sam's branch
    let (s, said) = mcp(port, &claude, "propose_patch", json!({ "op": "add_type", "name": "Station", "description": "Where a person works in the kitchen.", "key": "station_id", "reason": "Sam said the kitchen has stations" }));
    assert_eq!(s, 200, "{}", said);
    let one = saved(&said);
    let j = text_of(&said);
    assert!(one.starts_with("s-") && one.len() == 12, "{}", one);
    assert_eq!((j["branch"].as_str(), j["unpublished"].as_u64()), (Some("drafts/sam"), Some(1)), "{}", said);
    assert!(j["note"].as_str().unwrap().contains("saved to Sam's branch as") && j["note"].as_str().unwrap().contains("in your branch, not yet published"), "{}", said);
    assert!(j["review_at"].as_str().unwrap().ends_with(&format!("?publish={}", one)), "{}", said);
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the folder never switches");
    assert!(!dir.join("types/station.yaml").exists(), "main is unchanged");

    // save 2 builds on save 1: a link to Station (today it was refused: Station waited in a proposal)
    let (_, said) = mcp(port, &claude, "propose_patch", json!({ "op": "add_relationship", "type": "Employee", "name": "works_at", "to": "Station", "cardinality": "many-to-one", "description": "The station an employee is on today.", "reason": "x" }));
    let two = saved(&said);
    // save 3, elsewhere
    let (_, said) = mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "One person's hours on one day, at one station.", "reason": "x" }));
    let three = saved(&said);
    assert_eq!(text_of(&said)["unpublished"], 3);

    // Sam's AI reads it, marked; the agent token and Priya's AI read main
    let d = text_of(&mcp(port, &claude, "describe", json!({ "name": "Station" })).1);
    assert_eq!((d["unpublished"]["save"].as_str(), d["unpublished"]["words"].as_str()), (Some(one.as_str()), Some("in your branch, not yet published")), "{}", d);
    let sum = mcp(port, &claude, "summary", json!({})).1;
    assert!(sum.starts_with("Your branch: 3 saves not published (") && sum.contains("Station"), "{}", &sum[..sum.len().min(400)]);
    for other in [AGENT, theirs.as_str()] {
        let (_, said) = mcp(port, other, "describe", json!({ "name": "Station" }));
        assert!(!said.contains("Where a person works"), "{}", said);
    }
    // Sam's page sees what Sam's AI saved: the same branch
    let page = t.sam.get("/api/draft");
    assert_eq!((page["branch"].as_str(), page["draft"]["saves"].as_u64(), page["draft"]["by_ai"].as_bool()), (Some("drafts/sam"), Some(3), Some(true)), "{}", page);
    assert!(t.sam.get("/api/summary")["types"].as_array().unwrap().iter().any(|t| t["name"] == "Station"));
    assert!(!t.priya.get("/api/summary")["types"].as_array().unwrap().iter().any(|t| t["name"] == "Station"));

    // the Publish screen: three cards, by Sam's Claude (0.4.21: whose AI it is, too)
    let screen = t.sam.get("/api/draft/saves");
    let cards = screen["saves"].as_array().unwrap();
    assert_eq!(cards.iter().map(|c| (c["n"].as_u64().unwrap(), c["id"].as_str().unwrap().to_string(), c["who"].as_str().unwrap().to_string())).collect::<Vec<_>>(), vec![(1, one.clone(), "Claude for Sam".to_string()), (2, two.clone(), "Claude for Sam".into()), (3, three.clone(), "Claude for Sam".into())]);
    assert_eq!(screen["branch_words"], "Your branch");

    // Take out: refused, naming both, when a later save needs it; a save nothing needs goes, and comes back
    let (s, r) = t.sam.post("/api/draft/take_out", json!({ "save": one }));
    assert_eq!(s, 409, "{}", r);
    assert!(r["error"].as_str().unwrap().starts_with("Save 2 needs save 1 (") && r["error"].as_str().unwrap().ends_with("take both out, or neither."), "{}", r);
    t.sam.ok("/api/draft/take_out", json!({ "save": three }));
    assert!(!mcp(port, &claude, "describe", json!({ "name": "Shift" })).1.contains("at one station"), "taken out: Sam's AI no longer reads it");
    let screen = t.sam.get("/api/draft/saves");
    assert_eq!((screen["unpublished"].as_u64(), screen["saves"][2]["out"].as_bool()), (Some(2), Some(true)), "{}", screen);
    t.sam.ok("/api/draft/bring_back", json!({ "save": three }));
    assert!(mcp(port, &claude, "describe", json!({ "name": "Shift" })).1.contains("at one station"));

    // one Publish: one merge commit on main, by Sam; each save's commit stays, by Claude; graded accepted by Sam
    let (st, r) = publish(&t.sam);
    assert_eq!(st, 200, "{}", r);
    assert!(r["summary"].as_str().unwrap().starts_with("Published 3 saves"), "{}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%s|%an"]), "Publish 3 saves|Sam via page");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge of the branch");
    let authors = git(&dir, &["log", "--no-merges", "-6", "--format=%an"]);
    assert!(authors.lines().filter(|a| a.contains("token \"Claude\"") && a.contains("for Sam")).count() >= 3, "{}", authors);
    let trust = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    assert!(trust.contains("Station: { grade: accepted, by: \"Sam via page\""), "{}", trust);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/sam"), "the branch goes after Publish");
    assert!(mcp(port, AGENT, "describe", json!({ "name": "Station" })).1.contains("Where a person works"), "every agent reads it now");
    assert!(text_of(&mcp(port, &claude, "describe", json!({ "name": "Station" })).1).get("unpublished").is_none());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_error_commits_nothing_a_warning_commits_with_its_fix_and_a_correction_is_one_card() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("fix");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    // an error: nothing is committed, no branch is made
    let (_, said) = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "pass", "means": "Nowhere", "reason": "x" }));
    assert!(said.contains("Nowhere") && !said.contains("saved_to"), "{}", said);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/sam"));
    // a warning commits, and the answer says the fix and to send the corrected save with `replaces`
    let said = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "cover", "means": "Shift", "reason": "x", "decided": [{ "status": "open", "statement": "Open: is cover a shift or a person?", "by": "Sam" }] })).1;
    let j = text_of(&said);
    let before = j["unpublished"].as_u64().unwrap_or(0);
    if j["warnings"].as_u64().unwrap_or(0) > 0 {
        let fix_said = j["note"].as_str().unwrap();
        assert!(j["saved_to"] == "your branch" && fix_said.contains("replaces"), "{}", said);
        assert!(j["diagnostics"].as_array().unwrap().iter().any(|d| d["fix"].is_string()), "{}", said);
    }
    // a save, then its correction (`replaces`): one card, corrected once, and the AI reads the corrected text
    let one = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "Hours.", "reason": "x" })).1);
    let (_, said) = mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "One person's hours on one day.", "reason": "better words", "replaces": one }));
    let j = text_of(&said);
    assert_eq!((j["queued"].as_str(), j["unpublished"].as_u64()), (Some(one.as_str()), Some(before + 1)), "{}", said);
    assert!(j["note"].as_str().unwrap().starts_with(&format!("saved: it corrects {}", one)), "{}", said);
    let cards = t.sam.get("/api/draft/saves");
    let card = cards["saves"].as_array().unwrap().iter().find(|c| c["id"] == one.as_str()).cloned().unwrap();
    assert_eq!(cards["saves"].as_array().unwrap().len() as u64, before + 1, "one card for the save and its correction: {}", cards);
    assert_eq!(card["corrected"].as_array().unwrap().len(), 1);
    assert!(mcp(port, &claude, "describe", json!({ "name": "Shift" })).1.contains("One person's hours on one day."));
    // `replaces` names only a save of its own still on the branch
    let theirs = priyas_claude(&t);
    let (_, said) = mcp(port, &theirs, "propose_patch", json!({ "op": "add_term", "term": "x", "means": "Shift", "reason": "x", "replaces": one }));
    assert!(said.contains("`replaces` must name"), "{}", said);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn with_a_required_review_a_reviewer_accepts_two_saves_and_says_not_now_on_the_third() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("review");
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    let one = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    let said = mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Employee", "text": "Somebody on the payroll.", "reason": "x" })).1;
    assert_eq!(text_of(&said)["review_required"], true, "{}", said);
    let two = saved(&said);
    let three = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": "x" })).1);
    // Publish is refused: the branch waits for another person
    assert_eq!(t.sam.post("/api/draft/publish", json!({})).0, 403);
    t.sam.ok("/api/draft/ask", json!({ "says": "Claude wrote these." }));
    // nobody accepts their own branch, and no token publishes, accepts or takes out anything
    let own = t.sam.get("/api/draft/saves?draft=sam");
    let (s, r) = t.sam.post("/api/proposals/accept", json!({ "id": "draft-sam", "seen": own["seen"] }));
    assert_eq!((s, r["own"].as_bool()), (403, Some(true)), "{}", r);
    for token in [claude.as_str(), AGENT, LOGIN] {
        let auth = format!("Bearer {}", token);
        for (path, body) in [("/api/draft/publish", json!({})), ("/api/proposals/accept", json!({ "id": "draft-sam", "seen": own["seen"] })), ("/api/draft/take_out", json!({ "save": one })), ("/api/draft/bring_back", json!({ "save": one }))] {
            let (st, _, b) = raw(port, "POST", path, &[("Authorization", &auth), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Priya"), ("Content-Type", "application/json")], &body.to_string());
            assert!(st == 401 || st == 403, "{} with a token: {} {}", path, st, b);
        }
    }
    let tools = raw(port, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", claude)), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string()).2;
    assert!(!tools.contains("\"name\":\"publish") && !tools.contains("\"name\":\"accept"), "no MCP tool publishes or accepts");
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("double"), "nothing reached main yet");
    let screen = t.priya.get("/api/draft/saves?draft=sam");
    assert_eq!(screen["saves"].as_array().unwrap().len(), 3, "{}", screen);
    let seen = screen["seen"].clone();
    let rv = t.priya.get("/api/proposals/draft-sam/review");
    assert_eq!(rv["fingerprint"], seen, "the same look as the review's");
    let (s, r) = t.priya.post("/api/proposals/accept", json!({ "id": "draft-sam", "seen": seen, "left": [{ "save": three, "why": "is split really a shift?" }] }));
    assert_eq!(s, 200, "{}", r);
    let glossary = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    assert!(glossary.contains("double") && !glossary.contains("split"), "{}", glossary);
    assert!(fs::read_to_string(dir.join("types/employee.yaml")).unwrap().contains("Somebody on the payroll."));
    // the third stays on Sam's branch, lined up on the new main, with Priya's reason; Sam's AI still reads it
    let left = t.sam.get("/api/draft/saves");
    let cards = left["saves"].as_array().unwrap();
    let live: Vec<&Json> = cards.iter().filter(|c| !c["published"].as_bool().unwrap() && !c["out"].as_bool().unwrap()).collect();
    assert_eq!(live.len(), 1, "{}", left);
    assert_eq!((live[0]["id"].as_str(), live[0]["not_now"]["why"].as_str()), (Some(three.as_str()), Some("is split really a shift?")), "{}", left);
    assert!(cards.iter().any(|c| c["id"] == one.as_str() && c["published"] == true) && cards.iter().any(|c| c["id"] == two.as_str() && c["published"] == true));
    assert_eq!(left["draft"]["behind"], false, "lined up on the new main");
    assert!(mcp(port, &claude, "search", json!({ "query": "split" })).1.contains("split"));
    assert!(!mcp(port, AGENT, "search", json!({ "query": "split" })).1.contains("\"split\""));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn when_main_moves_a_save_lines_the_branch_up_or_says_it_overlaps() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("moves");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    // Dana publishes a change elsewhere: main moves
    t.dana.ok("/api/patch", json!({ "op": "set_type_description", "type": "Employee", "text": "Somebody on the payroll.", "by": "Dana" }));
    t.dana.ok("/api/draft/publish", json!({}));
    assert!(t.sam.get("/api/draft")["draft"]["behind"].as_bool().unwrap());
    // a clean save lines the branch up by itself
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": "x" })).1);
    let d = t.sam.get("/api/draft")["draft"].clone();
    assert_eq!(d["behind"], false, "{}", d);
    assert!(git(&dir, &["log", "drafts/sam", "--merges", "-1", "--format=%s"]).starts_with("Update the branch with main"));
    assert!(mcp(port, &claude, "describe", json!({ "name": "Employee" })).1.contains("Somebody on the payroll."), "it reads today's main");
    // an overlap: both changed Shift's description; the save still goes in, and says so
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "Sam's AI's words.", "reason": "x" })).1);
    t.dana.ok("/api/patch", json!({ "op": "set_type_description", "type": "Shift", "text": "Dana's words.", "by": "Dana" }));
    t.dana.ok("/api/draft/publish", json!({}));
    let said = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "cover", "means": "Shift", "reason": "x" })).1;
    saved(&said);
    assert!(text_of(&said)["note"].as_str().unwrap().contains("must press Update my branch on the page before Publish"), "{}", said);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn suggestions_wait_keeps_todays_flow_and_older_suggestions_are_reviewed_as_before() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("wait");
    let srv = serve(&root, &["--allow-edit", "--suggestions-wait"]);
    let t = team(srv.port);
    let claude = sams_claude(&t);
    let id = queued(&mcp(srv.port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    assert!(id.starts_with("p-"), "{}", id);
    let other = queued(&mcp(srv.port, &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": "x" })).1);
    drop(srv);
    // the release: the waiting suggestions stay, and Priya accepts one as before
    let srv = serve(&root, &["--allow-edit"]);
    let dana = Browser::open(srv.port, LOGIN, "Dana");
    let sam = Browser::open(srv.port, &t.sams_token, "");
    assert_eq!(dana.accept(&id).0, 200);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("double"));
    // a correction of one goes to the branch, and sets it aside
    let said = mcp(srv.port, &claude, "propose_patch", json!({ "op": "add_term", "term": "splits", "means": "Shift", "reason": "plural", "replaces": other }));
    let j = text_of(&said.1);
    assert_eq!((j["saved_to"].as_str(), j["replaced"].as_str()), (Some("your branch"), Some(other.as_str())), "{}", said.1);
    assert_eq!(sam.get("/api/draft/saves")["unpublished"], 1);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// The example shop, copied into a folder of spaces with a history of its own.
fn shop(tag: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("lorefile-my-branch-shop-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("shop");
    fs::create_dir_all(&root).unwrap();
    let ok = Command::new("cp").arg("-R").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce")).arg(&dir).status().unwrap().success();
    assert!(ok);
    (root, dir)
}

#[test]
fn a_skip_in_a_branch_decides_nothing_until_it_is_published() {
    if !has_git() {
        return;
    }
    let (root, _dir) = shop("skip");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    let check = json!({ "action": "cancel_order", "inputs": { "order": { "order_id": "O-9", "status": "delivered", "total_usd": 50.0, "is_first_order": true } } });
    assert_eq!(text_of(&mcp(port, &claude, "validate", check.clone()).1)["verdict"], "fail");
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_skip", "action": "cancel_order", "id": "EC-001", "reason": "Sam says stores cancel after delivery" })).1);
    // the verdict is main's; what the branch would say is beside it
    let v = text_of(&mcp(port, &claude, "validate", check.clone()).1);
    assert_eq!(v["verdict"], "fail", "{}", v);
    let words = v["unpublished"]["words"].as_str().unwrap();
    assert!(words.contains("not yet published") && words.contains("EC-001") && words.contains("decides nothing until it is published"), "{}", v);
    // the Publish screen lists it at the top, among what changes what agents may do
    let screen = t.sam.get("/api/draft/saves");
    assert!(screen["lets_through"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("EC-001")), "{}", screen["lets_through"]);
    // everyone else's check is main's, with nothing said of Sam's branch
    let other = text_of(&mcp(port, AGENT, "validate", check).1);
    assert!(other.get("unpublished").is_none());
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

/// One JSON-RPC message to `/mcp` with this bearer: the whole answer.
fn rpc(port: u16, bearer: &str, method: &str, params: Json) -> Json {
    let auth = format!("Bearer {}", bearer);
    let (_, _, b) = raw(port, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string());
    serde_json::from_str(&b).unwrap_or_else(|_| panic!("{}", b))
}

/// Every value of the card is in the text at the same key (lists cut, objects with fewer keys); `counts.<k>` is
/// the length of the text's list `k`; `waiting` may be the length of the text's list (chat cards, rule 4).
fn subset(card: &Json, text: &Json) {
    fn sub(a: &Json, b: &Json, at: &str) {
        match (a, b) {
            (Json::Object(x), Json::Object(y)) => x.iter().for_each(|(k, v)| sub(v, y.get(k).unwrap_or_else(|| panic!("{}.{} is not in the text", at, k)), &format!("{}.{}", at, k))),
            (Json::Array(x), Json::Array(y)) => {
                assert!(x.len() <= y.len(), "{} is longer than the text's", at);
                x.iter().zip(y).enumerate().for_each(|(i, (v, w))| sub(v, w, &format!("{}[{}]", at, i)));
            }
            _ => assert_eq!(a, b, "{}", at),
        }
    }
    for (k, v) in card.as_object().unwrap() {
        match k.as_str() {
            "card" | "v" => {}
            "counts" => v.as_object().unwrap().iter().for_each(|(l, n)| assert_eq!(text[l].as_array().map(|a| a.len() as u64), n.as_u64(), "counts.{}", l)),
            "waiting" if text[k].is_array() => assert_eq!(text[k].as_array().unwrap().len() as u64, v.as_u64().unwrap()),
            _ => sub(v, text.get(k).unwrap_or_else(|| panic!("{} is not in the text", k)), k),
        }
    }
}

#[test]
fn cards_are_declared_over_http_drawn_from_the_text_and_never_over_stdio() {
    if !has_git() {
        return;
    }
    let (root, dir) = shop("cards");
    // a private entity: no card of a caller who may not see it shows it
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/payroll.yaml"), "entity: Payroll\ndescription: What each person is paid.\nproperties:\n  payroll_id: { type: string, key: true, description: Its number. }\n").unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    // tools/list: the eight card tools say which page draws them; nothing else does
    let list = rpc(port, &claude, "tools/list", json!({}));
    let with: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().filter(|x| x["_meta"]["ui"]["resourceUri"].is_string()).map(|x| x["name"].as_str().unwrap()).collect();
    let mut want = vec!["propose_patch", "propose_change", "propose_bundle", "describe", "summary", "needs_you", "can_answer", "learn_schema"];
    want.sort();
    let mut got = with.clone();
    got.sort();
    assert_eq!(got, want);
    let uri = list["result"]["tools"].as_array().unwrap().iter().find(|x| x["name"] == "describe").unwrap()["_meta"]["ui"]["resourceUri"].as_str().unwrap().to_string();
    assert_eq!(uri, format!("ui://lorefile/card-{}.html", env!("CARGO_PKG_VERSION")));
    assert!(list["result"]["tools"].as_array().unwrap().iter().all(|x| x["_meta"]["ui"]["visibility"].as_array().is_none_or(|v| !v.iter().any(|w| w == "app"))), "no tool only a card may call");
    // resources/read: the card, today's for any version, with no CSP of its own
    for asked in [uri.as_str(), "ui://lorefile/card-0.4.19.html"] {
        let r = rpc(port, &claude, "resources/read", json!({ "uri": asked }));
        let c = &r["result"]["contents"][0];
        assert_eq!((c["uri"].as_str(), c["mimeType"].as_str()), (Some(asked), Some("text/html;profile=mcp-app")), "{}", r);
        assert!(c["text"].as_str().unwrap().contains("ui/initialize") && c["_meta"]["ui"].get("csp").is_none());
    }
    // a save's card is a subset of its text, and says it is in Sam's branch
    let r = rpc(port, &claude, "tools/call", json!({ "name": "propose_patch", "arguments": { "op": "set_row", "type": "Customer", "key": "C-ACME", "set": { "name": "Acme Outfitters", "email": "orders@acme.example" }, "reason": "x" } }));
    let text = text_of(r["result"]["content"][0]["text"].as_str().unwrap());
    let card = &r["result"]["structuredContent"];
    if text["saved_to"].is_string() {
        assert_eq!((card["card"].as_str(), card["saved_to"].as_str(), card["v"].as_u64()), (Some("save"), Some("your branch"), Some(1)), "{}", card);
    }
    subset(card, &text);
    // describe, summary and needs_you, each a subset; none names the private entity
    for (tool, args) in [("describe", json!({ "name": "Order" })), ("summary", json!({})), ("summary", json!({ "task": "refund an order" })), ("needs_you", json!({}))] {
        let r = rpc(port, &claude, "tools/call", json!({ "name": tool, "arguments": args }));
        let card = r["result"]["structuredContent"].clone();
        assert!(card.is_object(), "{} has a card: {}", tool, r);
        assert!(!card.to_string().contains("Payroll"), "{}: {}", tool, card);
        let words = r["result"]["content"][0]["text"].as_str().unwrap();
        match serde_json::from_str::<Json>(words) {
            Ok(j) if j.is_object() => subset(&card, &j),
            // summary is Markdown: every number on the card is in its text
            _ => {
                for n in card.as_object().unwrap().iter().filter(|(k, _)| !["v", "build"].contains(&k.as_str())).filter_map(|(_, v)| v.as_u64()) {
                    assert!(words.contains(&n.to_string()), "{} is not in the summary", n);
                }
            }
        }
    }
    // rows are data: instances and query get no card
    let r = rpc(port, &claude, "tools/call", json!({ "name": "instances", "arguments": { "type": "Order", "limit": 2 } }));
    assert!(r["result"].get("structuredContent").is_none());
    // over stdio: no `_meta.ui`, no card, and the card resource is not there
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", root.to_str().unwrap(), "mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut i = child.stdin.take().unwrap();
        for m in [json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }), json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Order" } } }), json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": uri } })] {
            writeln!(i, "{}", m).unwrap();
        }
    }
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    let _ = child.wait();
    let lines: Vec<Json> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(!lines[0].to_string().contains("resourceUri") && lines[1]["result"].get("structuredContent").is_none(), "{}", out);
    assert!(lines[2]["error"].is_object(), "{}", lines[2]);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_owners_chatgpt_saves_to_the_branch_of_the_name_typed_at_allow_or_answered_later() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("owner");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let dana = Browser::open(port, LOGIN, "Dana");
    let (host, origin) = ("hr.example", "https://hr.example");
    let (verifier, challenge, back) = ("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", "http://127.0.0.1:33418/callback");
    let at = |method: &str, path: &str, more: &[(&str, &str)], body: &str| {
        let mut h = vec![("Host", host), ("X-Forwarded-Proto", "https")];
        h.extend_from_slice(more);
        raw(port, method, path, &h, body)
    };
    let form = ("Content-Type", "application/x-www-form-urlencoded");
    let connect = |whose: &str| {
        let (_, _, b) = at("POST", "/oauth/register", &[("Content-Type", "application/json")], &json!({ "client_name": "ChatGPT", "redirect_uris": [back] }).to_string());
        let client = serde_json::from_str::<Json>(&b).unwrap()["client_id"].as_str().unwrap().to_string();
        let (s, _, page) = at("GET", &format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&scope=lorefile:read%20lorefile:propose", client, back.replace(':', "%3A").replace('/', "%2F"), challenge), &[("Cookie", &dana.cookie)], "");
        assert_eq!(s, 200, "{}", page);
        assert!(page.contains("name=\"whose\""), "the Allow page keeps the name typed in this browser");
        let request = page.split("name=\"request\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let (s, head, b) = at("POST", "/oauth/authorize", &[form, ("Cookie", &dana.cookie), ("Origin", origin)], &format!("request={}&decision=allow&propose=on&whose={}", request, whose));
        assert_eq!(s, 302, "{}", b);
        let code = head.split("code=").nth(1).unwrap().split(['&', '\r']).next().unwrap().to_string();
        let (s, _, b) = at("POST", "/oauth/token", &[form], &format!("grant_type=authorization_code&code={}&client_id={}&code_verifier={}&redirect_uri={}", code, client, verifier, back.replace(':', "%3A").replace('/', "%2F")));
        assert_eq!(s, 200, "{}", b);
        serde_json::from_str::<Json>(&b).unwrap()["access_token"].as_str().unwrap().to_string()
    };
    let call = |token: &str, args: Json| {
        let (_, _, b) = at("POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": args } }).to_string());
        serde_json::from_str::<Json>(&b).ok().and_then(|j| j["result"]["content"][0]["text"].as_str().map(str::to_string)).unwrap_or(b)
    };
    // typed at Allow: Dana's branch, the one her page edits use
    let hers = connect("Dana");
    let said = call(&hers, json!({ "op": "add_term", "term": "rota", "means": "Shift", "reason": "x" }));
    assert_eq!(text_of(&said)["branch"], "drafts/dana", "{}", said);
    assert_eq!(dana.get("/api/draft")["draft"]["saves"], 1);
    // a connection that says no name (one allowed before 0.4.20): it waits, until "Whose AI is this?" is answered
    let older = connect("");
    let id = queued(&call(&older, json!({ "op": "add_term", "term": "cover", "means": "Shift", "reason": "x" })));
    assert!(id.starts_with("p-"), "{}", id);
    let conns = dana.get("/api/oauth/connections")["connections"].clone();
    let c = conns.as_array().unwrap().iter().find(|c| c["whose"].is_null()).unwrap()["id"].as_str().unwrap().to_string();
    dana.ok(&format!("/api/oauth/connections/{}/whose", c), json!({ "whose": "Dana" }));
    assert_eq!(text_of(&call(&older, json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": "x" })))["branch"], "drafts/dana");
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn what_the_spaces_policy_denies_an_agent_stays_on_the_branch_at_publish() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("policy");
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\ndescription: A restaurant's people and shifts.\npreview: [origin-policy]\npolicy:\n  - when: { entity: Employee }\n    deny: true\n").unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    let said = mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Employee", "text": "Somebody on the payroll.", "reason": "x" })).1;
    let held = saved(&said);
    assert!(text_of(&said)["note"].as_str().unwrap().contains("Publish can't land it"), "{}", said);
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    let cards = t.sam.get("/api/draft/saves");
    let card = cards["saves"].as_array().unwrap().iter().find(|c| c["id"] == held.as_str()).unwrap().clone();
    assert!(card["denied"].is_array(), "{}", card);
    let (st, r) = publish(&t.sam);
    assert_eq!(st, 200, "{}", r);
    assert!(r["summary"].as_str().unwrap().contains("held by the space's policy"), "{}", r);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("double"));
    assert!(!fs::read_to_string(dir.join("types/employee.yaml")).unwrap().contains("payroll"));
    assert_eq!(t.sam.get("/api/draft/saves")["unpublished"], 1, "the held save stays on Sam's branch");
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn learn_file_and_a_bundle_go_to_the_branch_and_each_save_is_an_event() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("learn");
    let log = root.with_extension("events.jsonl");
    let srv = serve(&root, &["--allow-edit", "--events-log", log.to_str().unwrap()]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    // a bundle of two files: one save
    let station = "entity: Station\ndescription: Where a person works in the kitchen.\nproperties:\n  station_id: { type: string, key: true, description: Its number. }\n";
    let table = "entity: Table\ndescription: Where guests sit.\nproperties:\n  table_id: { type: string, key: true, description: Its number on the floor plan. }\n";
    let said = mcp(port, &claude, "propose_bundle", json!({ "files": [{ "path": "types/station.yaml", "content": station }, { "path": "types/table.yaml", "content": table }], "reason": "the floor" })).1;
    let one = saved(&said);
    assert!(!dir.join("types/station.yaml").exists());
    // learn_file: the file's shape and its meaning, saved to the branch
    let cols = json!([{ "name": "supplier_id", "examples": ["SU-1"] }, { "name": "name", "examples": ["Globex Foods"] }]);
    let said = mcp(port, &claude, "learn_file", json!({ "file_name": "suppliers.csv", "columns": cols, "answers": {}, "skip_because": "the user said there is no number yet", "reason": "Sam's export" })).1;
    let j = text_of(&said);
    assert!(j["saved"] == true && j["saved_to"] == "your branch", "{}", said);
    let screen = t.sam.get("/api/draft/saves");
    assert!(screen["saves"].as_array().unwrap().iter().any(|c| c["id"] == one.as_str()), "{}", screen);
    // each save is a `branch_saved` event, never a proposal_created
    let events = fs::read_to_string(&log).unwrap_or_default();
    assert!(events.lines().filter(|l| l.contains("\"kind\":\"branch_saved\"")).count() >= 2, "{}", events);
    assert!(!events.contains("proposal_created"), "{}", events);
    assert!(events.contains(&format!("\"save\":\"{}\"", one)) && events.contains("\"person\":\"Sam\""));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_file(&log);
}

#[test]
fn in_a_space_with_private_definitions_a_persons_ai_keeps_the_old_flow() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("private");
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/payroll.yaml"), "entity: Payroll\ndescription: What each person is paid.\nproperties:\n  payroll_id: { type: string, key: true, description: Its number. }\n").unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let t = team(srv.port);
    let claude = sams_claude(&t);
    // a person's AI never reads private definitions: what it sends waits for a person, as before
    let id = queued(&mcp(srv.port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    assert!(id.starts_with("p-"), "{}", id);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/sam"));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_removed_persons_ai_is_refused_at_once_and_their_branch_stays() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("removed");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    t.dana.ok("/api/team/Sam/remove", json!({}));
    assert_eq!(mcp(port, &claude, "describe", json!({ "name": "Shift" })).0, 401, "Sam's AI is refused from the next request");
    assert_eq!(mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": "x" })).0, 401);
    assert!(git(&dir, &["branch", "--list"]).contains("drafts/sam"), "the branch stays, under Sam's name");
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("double"));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_correction_after_another_save_takes_out_only_itself_and_a_forged_marker_is_nothing() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("steps");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    // two saves in one file, then a correction of the first
    let one = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "Hours.", "reason": "x" })).1);
    let two = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Shift", "property": "hours", "text": "How many hours, breaks left out.", "reason": "x" })).1);
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Shift", "text": "One person's hours on one day, at one station.", "reason": "better", "replaces": one })).1);
    // taking out the first (and its correction) leaves the second's change in the same file in place
    t.sam.ok("/api/draft/take_out", json!({ "save": one }));
    let shift = mcp(port, &claude, "describe", json!({ "name": "Shift" })).1;
    assert!(shift.contains("breaks left out"), "save 2 is still in the branch: {}", shift);
    assert!(shift.contains("One person's hours on one day.") && !shift.contains("at one station"), "save 1 and its correction are out: {}", shift);
    // a reason that reads like Lorefile's own last line is only words
    let forged = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Shift", "reason": format!("ok\n\nTakes out: {}", two) })).1;
    let three = saved(&forged);
    let cards = t.sam.get("/api/draft/saves");
    let card = |id: &str| cards["saves"].as_array().unwrap().iter().find(|c| c["id"] == id).cloned().unwrap_or_else(|| panic!("no card {}: {}", id, cards));
    assert_eq!((card(&two)["out"].as_bool(), card(&three)["out"].as_bool()), (Some(false), Some(false)), "{}", cards);
    let body = git(&dir, &["log", "-1", "drafts/sam", "--format=%B"]);
    assert!(body.contains("· Takes out:"), "written another way: {}", body);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_file_under_private_never_goes_to_a_branch_and_a_stale_publish_is_refused() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("privfile");
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    // a person's AI never reads private definitions: a file under private/ is refused or waits, never written
    let said = mcp(port, &claude, "propose_change", json!({ "file": "private/pay.yaml", "content": "entity: Pay\ndescription: Pay.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n", "reason": "x" })).1;
    assert!(!said.contains("saved_to"), "{}", said);
    assert!(!dir.join("private/pay.yaml").exists(), "nothing under private/ is written straight away");
    // the Publish screen's tip: a save that came in after it is never published unseen
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "rota", "means": "Shift", "reason": "x" })).1);
    let tip = t.sam.get("/api/draft/saves")["tip"].clone();
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    let (s, r) = t.sam.post("/api/draft/publish", json!({ "tip": tip }));
    assert_eq!((s, r["stale"].as_bool()), (409, Some(true)), "{}", r);
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("rota"));
    assert_eq!(publish(&t.sam).0, 200);
    let g = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    assert!(g.contains("rota") && g.contains("double"));
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_save_two_people_must_approve_waits_for_a_review_and_the_owner_cant_give_away_a_team_persons_branch() {
    if !has_git() {
        return;
    }
    let (root, dir) = restaurant("approvers");
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\ndescription: A restaurant's people and shifts.\npreview: [origin-policy]\npolicy:\n  - when: { entity: Employee }\n    approvers: 2\n").unwrap();
    let srv = serve(&root, &["--allow-edit"]);
    let port = srv.port;
    let t = team(port);
    let claude = sams_claude(&t);
    let held = saved(&mcp(port, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Employee", "text": "Somebody on the payroll.", "reason": "x" })).1);
    saved(&mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Shift", "reason": "x" })).1);
    // Sam's own Publish leaves it on the branch: a second person must say yes
    let (s, r) = publish(&t.sam);
    assert_eq!(s, 200, "{}", r);
    assert!(!fs::read_to_string(dir.join("types/employee.yaml")).unwrap().contains("payroll"));
    let left = t.sam.get("/api/draft/saves");
    assert!(left["saves"].as_array().unwrap().iter().any(|c| c["id"] == held.as_str() && c["approvers"] == 2 && c["published"] == false), "{}", left);
    // asked for a review, Priya's Accept is the second person: it lands
    t.sam.ok("/api/draft/ask", json!({}));
    let seen = t.priya.get("/api/draft/saves?draft=sam")["seen"].clone();
    let (s, r) = t.priya.post("/api/proposals/accept", json!({ "id": "draft-sam", "seen": seen }));
    assert_eq!(s, 200, "{}", r);
    assert!(fs::read_to_string(dir.join("types/employee.yaml")).unwrap().contains("payroll"));
    // the owner can't make their connection save to a team person's branch
    let (s, r) = t.dana.post("/api/oauth/connections/c1/whose", json!({ "whose": "Sam" }));
    assert!(s == 400 && (r["error"].as_str().unwrap_or("").contains("on the team") || r["error"].as_str().unwrap_or("").contains("OAuth")), "{} {}", s, r);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
