//! Review at size (specs/2026-11-28-readiness-build-spec.md, Part 7 "Reviewing a bundle", Part 8
//! and work package 10), end to end with the real binary: a bundle opens on a summary; accepting
//! one area merges its files into main (graded accepted by the person in the same write) and leaves
//! the rest waiting on its branch, rebased onto the new main; a group that needs another names it,
//! and taking both works; the folder never leaves `main`, and an agent reading during an accept
//! sees main from before it or after it, never half; History pages a commit of 2,800 files; a
//! large proposal is listed without its texts and drawn as no ghost.
//!
//! The size check itself (a 1,953-change bundle opens in under 2 s, and one area's accept) is
//! release-only and ignored:
//!
//!     cargo test --release --test review_big -- --ignored --nocapture
//!
//! `LOREFILE_REVIEW_MAIN=2000` sets the size of the space the bundle lands on (500 by default);
//! `LOREFILE_REVIEW_COPY=<dir>` copies the space with the bundle still waiting there, for
//! `scripts/page-check.py --review`.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-review-big-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

/// The starter space, with no repository (the server starts its history).
fn starter(dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), dir);
    let _ = fs::remove_dir_all(dir.join("templates"));
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn lorefile(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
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

fn serve(root: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, port }
}

/// One request: (status, body as JSON, body size in bytes).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json, usize) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(300))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    let n = rest.len();
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)), n)
}

fn dechunk(body: &str) -> String {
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
}

/// A decision from the page, as this person.
fn page(port: u16, path: &str, who: &str, body: Json) -> (u16, Json) {
    let (s, j, _) = http(port, "POST", path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who)], Some(&body));
    (s, j)
}

/// A read from the page as this person.
fn page_get(port: u16, path: &str, who: &str) -> Json {
    let (s, j, _) = http(port, "GET", path, &[("X-Lorefile-Me", who)], None);
    assert_eq!(s, 200, "{} {}", path, j);
    j
}

/// An agent over stdio: `initialize` with its name, then these tool calls; the tool results' texts.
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

fn queued_id(text: &str) -> String {
    let j: Json = serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON: {}", text));
    j["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", text)).to_string()
}

fn proposal(dir: &Path, id: &str) -> Json {
    serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap()
}

/// Watches the folder's checked-out branch the whole time: it must always be `main`.
struct OnMain {
    stop: Arc<AtomicBool>,
    seen: std::thread::JoinHandle<(usize, Vec<String>)>,
}

impl OnMain {
    fn watch(dir: &Path) -> OnMain {
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s) = (dir.to_path_buf(), stop.clone());
        let seen = std::thread::spawn(move || {
            let (mut looks, mut other) = (0usize, Vec::new());
            while !s.load(Ordering::Relaxed) {
                let b = git(&d, &["rev-parse", "--abbrev-ref", "HEAD"]);
                looks += 1;
                if b != "main" {
                    other.push(b);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (looks, other)
        });
        OnMain { stop, seen }
    }

    fn check(self) {
        self.stop.store(true, Ordering::Relaxed);
        let (looks, other) = self.seen.join().unwrap();
        assert!(looks > 0, "the watcher looked");
        assert!(other.is_empty(), "the folder left main: {:?}", other);
    }
}

// ---------------------------------------------------------------------------
// A small airside bundle: three areas, one shared glossary, one source two areas read
// ---------------------------------------------------------------------------

const STAND: &str = "entity: Stand\ndescription: One place an aircraft parks on the apron.\narea: Stands\nproperties:\n  stand_id: { type: string, key: true, description: \"The stand's code, e.g. B22\" }\n  status: { type: enum, values: [open, closed], description: \"Open or closed\" }\nrelationships:\n  nearest_runway: { to: Runway, cardinality: many-to-one, description: \"The runway a stand's aircraft use\" }\nsource:\n  connection: aodb\n  table: airside.stands\n  key: stand_id\nowner: Apron lead\n";
const ALLOCATION: &str = "entity: StandAllocation\ndescription: One flight given one stand for a time.\narea: Stands\nproperties:\n  allocation_id: { type: string, key: true, description: \"The allocation's id\" }\n  minutes: { type: integer, description: \"Scheduled minutes on stand\" }\nrelationships:\n  on_stand: { to: Stand, cardinality: many-to-one, description: \"The stand it uses\" }\nowner: Apron lead\n";
const RUNWAY: &str = "entity: Runway\ndescription: One strip aircraft land on and take off from.\narea: Runways\nproperties:\n  runway_id: { type: string, key: true, description: \"The runway's designator, e.g. 27L\" }\nowner: Airfield lead\n";
const TAXIWAY: &str = "entity: Taxiway\ndescription: One path aircraft taxi along.\narea: Taxiways\nproperties:\n  taxiway_id: { type: string, key: true, description: \"The taxiway's letter, e.g. K\" }\n  open: { type: boolean, description: \"False while closed\" }\nsource:\n  connection: aodb\n  table: airside.taxiways\n  key: taxiway_id\nowner: Airfield lead\n";
const CLOSURE: &str = "entity: TaxiwayClosure\ndescription: One taxiway closed for a time.\narea: Taxiways\nproperties:\n  closure_id: { type: string, key: true, description: \"The closure's id\" }\nrelationships:\n  closes: { to: Taxiway, cardinality: many-to-one, description: \"The taxiway it closes\" }\nowner: Airfield lead\n";
const STAND_RULES: &str = "constraints:\n  - id: STA-001\n    name: A stand must be open\n    applies_to: Stand\n    rule: status == \"open\"\n    severity: block\n    owner: Apron lead\n";
const TAXIWAY_RULES: &str = "constraints:\n  - id: TWY-001\n    name: A taxiway must be open to use\n    applies_to: Taxiway\n    rule: open == true\n    severity: block\n    rationale: Aircraft can't taxi on a closed taxiway.\n    owner: Airfield lead\n";
const CLOSE_TAXIWAY: &str = "action: close_taxiway\ndescription: Close one taxiway for works.\ninputs:\n  taxiway: Taxiway\nchecks: [TWY-001]\napprovals: [{ by: Airfield lead }]\nside_effects: The taxiway shows as closed.\n";
const WORDS: &str = "terms:\n  - term: bay\n    means: Stand\n  - term: strip\n    means: Runway\n  - term: twy\n    means: Taxiway\n";
const AODB: &str = "connection: aodb\nkind: postgres\ndescription: The airport operational database.\n";

fn airside(dir: &Path) -> Vec<Json> {
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    let areas = "  - name: Stands\n    description: Where aircraft park.\n  - name: Runways\n    description: Where aircraft land and take off.\n  - name: Taxiways\n    description: How aircraft get between the two.\n";
    let manifest = manifest.replacen("    entities: [Customer, Account]\n", &format!("    entities: [Customer, Account]\n{}", areas), 1);
    assert!(manifest.contains("Taxiways"), "the starter's areas list moved: {}", manifest);
    [
        ("ontology.yaml", manifest.as_str()),
        ("types/stands/stand.yaml", STAND),
        ("types/stands/stand_allocation.yaml", ALLOCATION),
        ("types/runways/runway.yaml", RUNWAY),
        ("types/taxiways/taxiway.yaml", TAXIWAY),
        ("types/taxiways/taxiway_closure.yaml", CLOSURE),
        ("constraints/stands/rules.yaml", STAND_RULES),
        ("constraints/taxiways/rules.yaml", TAXIWAY_RULES),
        ("actions/taxiways/close_taxiway.yaml", CLOSE_TAXIWAY),
        ("glossary/airside.yaml", WORDS),
        ("sources/aodb.yaml", AODB),
    ]
    .iter()
    .map(|(p, c)| json!({ "path": p, "content": c }))
    .collect()
}

/// A space with the airside bundle waiting: (scratch, root, space folder, server, proposal id).
fn waiting(tag: &str, port: u16) -> (PathBuf, PathBuf, PathBuf, Server, String) {
    let s = scratch(tag);
    let root = s.join("spaces");
    let dir = root.join("airport");
    starter(&dir);
    let srv = serve(&root, port);
    assert!(dir.join(".git").exists(), "history started at start-up");
    let r = agent(&root, "Claude Code", &[("propose_bundle", json!({ "files": airside(&dir), "reason": "airside draft 2" }))]);
    let id = queued_id(&r[0]);
    (s, root, dir, srv, id)
}

fn key_of(j: &Json, name: &str) -> Json {
    j["areas"].as_array().unwrap().iter().find(|a| a["name"] == name).cloned().unwrap_or_else(|| panic!("no area {} in {}", name, j["areas"]))
}

#[test]
fn accepting_one_area_leaves_the_rest_waiting_on_its_branch_and_main_valid() {
    if !has_git() {
        return;
    }
    let (s, _root, dir, srv, id) = waiting("one-area", 7901);
    let port = srv.port;
    let on_main = OnMain::watch(&dir);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    // the summary first: what it adds, by area, what to look at first
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    assert_eq!(rv["large"], true, "{}", rv);
    assert_eq!(rv["title"], "Bundle \u{201c}airside draft 2\u{201d}");
    assert_eq!(rv["context"]["agent"], "Claude Code");
    assert!(rv["line"].as_str().unwrap().starts_with("+5 entities \u{b7} +3 links \u{b7} +2 guardrails \u{b7} +1 action"), "{}", rv["line"]);
    assert_eq!(rv["errors_count"], 0);
    let names: Vec<&str> = rv["areas"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["Stands", "Taxiways", "Runways"], "by area, most entities first");
    assert_eq!(key_of(&rv, "Stands")["entities"], 2);
    assert_eq!(key_of(&rv, "Taxiways")["needs"], json!([]));
    let first = rv["first"].as_array().unwrap();
    assert!(first.iter().any(|f| f["code"] == "W102" && f["names"] == json!(["STA-001"])), "a blocking guardrail with no rationale: {}", rv["first"]);
    assert!(rv["fingerprint"].as_str().map(|f| !f.is_empty()).unwrap_or(false));
    assert!(rv.get("files").is_none() && rv.get("changes").is_none(), "the summary carries no file texts or cards");
    // the cards of one area, grouped by entity
    let cards = page_get(port, &format!("/api/proposals/{}/changes?group=area:Taxiways", id), "Priya");
    let groups: Vec<&str> = cards["groups"].as_array().unwrap().iter().map(|g| g["of"].as_str().unwrap_or("")).collect();
    assert_eq!(groups, vec!["Taxiway", "TaxiwayClosure", ""], "its entities, then what serves the whole space (its area, a source): {}", cards);
    let taxiway: Vec<(&str, &str)> = cards["groups"][0]["changes"].as_array().unwrap().iter().map(|c| (c["kind"].as_str().unwrap(), c["name"].as_str().unwrap())).collect();
    assert_eq!(taxiway, vec![("entity", "Taxiway"), ("rule", "TWY-001"), ("action", "close_taxiway"), ("word", "twy")], "an entity's card, then what belongs to it");

    // Accept Taxiways: its files as one merge commit on main
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": ["area:Taxiways"], "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", r);
    assert!(r["summary"].as_str().unwrap().starts_with("Accepted Taxiways (2 entities and what belongs to them)."), "{}", r["summary"]);
    assert!(dir.join("types/taxiways/taxiway.yaml").is_file() && dir.join("actions/taxiways/close_taxiway.yaml").is_file() && dir.join("sources/aodb.yaml").is_file());
    assert!(!dir.join("types/stands").exists() && !dir.join("types/runways").exists(), "the rest is not on main");
    let glossary = fs::read_to_string(dir.join("glossary/airside.yaml")).unwrap();
    assert!(glossary.contains("twy") && !glossary.contains("bay") && !glossary.contains("strip"), "a shared file takes only the area's items: {}", glossary);
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("Taxiways") && !manifest.contains("Runways"), "{}", manifest);
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%cn"]), "Priya via page|Priya via page");
    assert!(git(&dir, &["log", "-1", "--format=%s"]).starts_with("Accept Taxiways (2 entities"), "{}", git(&dir, &["log", "-1", "--format=%s"]));
    assert_eq!(git(&dir, &["rev-parse", "HEAD^1"]), head, "on main as it was");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "everything committed");
    // graded accepted by the person, in the same write (the merge commit holds trust.yaml)
    let trust = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    assert!(trust.contains("TWY-001: { grade: accepted, by: \"Priya via page\""), "{}", trust);
    assert!(git(&dir, &["show", "--name-only", "--format=", "HEAD"]).contains("trust.yaml") || git(&dir, &["diff", "--name-only", "HEAD^1", "HEAD"]).contains("trust.yaml"), "the grades are in the merge");
    assert!(!trust.contains("STA-001"), "nothing of the rest is graded");
    // main is valid
    let (ok, out, err) = lorefile(&["validate", "--no-examples", "--dir", dir.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    // the rest waits on its branch, rebased onto the new main
    let p = proposal(&dir, &id);
    assert_eq!(p["status"], "pending");
    assert_eq!(p["accepted_groups"].as_array().unwrap().len(), 1);
    let left: Vec<&str> = p["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap()).collect();
    assert!(!left.iter().any(|f| f.contains("taxiways") || *f == "sources/aodb.yaml"), "{:?}", left);
    assert!(left.contains(&"glossary/airside.yaml") && left.contains(&"types/stands/stand.yaml"), "{:?}", left);
    let branch = format!("imports/{}", id);
    assert_eq!(git(&dir, &["rev-parse", &format!("{}^", branch)]), git(&dir, &["rev-parse", "HEAD"]), "rebased onto the new main");
    let diff: Vec<String> = git(&dir, &["diff", "--name-only", "HEAD", &branch]).lines().map(str::to_string).collect();
    assert!(diff.iter().all(|f| left.contains(&f.as_str())) && !diff.iter().any(|f| f.contains("taxiways")), "the branch holds only what is left: {:?}", diff);
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    // the review of what is left
    let rv2 = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    let names: Vec<&str> = rv2["areas"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert!(!names.contains(&"Taxiways"), "{:?}", names);
    assert!(rv2["line"].as_str().unwrap().starts_with("+3 entities"), "{}", rv2["line"]);
    assert_eq!(rv2["accepted_groups"][0]["words"], "Taxiways (2 entities and what belongs to them)");
    // History lists the merge with the files it brought in
    let log = page_get(port, "/api/git/log?limit=5", "Priya");
    assert_eq!(log["commits"][0]["merged"], branch, "{}", log["commits"][0]);
    on_main.check();
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_group_that_needs_another_names_it_and_taking_both_works() {
    if !has_git() {
        return;
    }
    let (s, _root, dir, srv, id) = waiting("needs", 7902);
    let port = srv.port;
    let on_main = OnMain::watch(&dir);
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    // the summary says it before anyone presses Accept
    let stands = key_of(&rv, "Stands");
    assert_eq!(stands["needs"][0]["name"], "Runways", "{}", stands);
    assert_eq!(stands["needs"][0]["why"], "1 link points at entities in Runways");
    assert_eq!(stands["take"], json!(["area:Stands", "area:Runways"]));
    let head = git(&dir, &["rev-parse", "HEAD"]);
    // Stands alone: refused, nothing written, the other group named
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": ["area:Stands"], "seen": rv["fingerprint"] }));
    assert_eq!(status, 409, "{}", r);
    assert!(r["error"].as_str().unwrap().contains("Runways"), "{}", r);
    assert_eq!(r["take"], json!(["area:Stands", "area:Runways"]));
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "nothing merged");
    assert!(!dir.join("types/stands").exists());
    // both: one merge, and what is left is Taxiways
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": ["area:Stands", "area:Runways"], "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", r);
    assert!(dir.join("types/stands/stand.yaml").is_file() && dir.join("types/runways/runway.yaml").is_file());
    assert!(!dir.join("types/taxiways").exists());
    let (ok, out, err) = lorefile(&["validate", "--no-examples", "--dir", dir.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    // a kind of thing: the guardrails left need their entity, which sits with the entities
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    let rules = rv["kinds"].as_array().unwrap().iter().find(|k| k["key"] == "kind:rule").cloned().unwrap();
    assert_eq!(rules["take"], json!(["kind:rule", "kind:entity"]), "{}", rules);
    // the last area: everything is merged, the proposal is accepted and its branch closed
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": ["area:Taxiways"], "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(r["rest"]["files"], 0, "{}", r);
    let p = proposal(&dir, &id);
    assert_eq!((p["status"].as_str(), p["accepted_groups"].as_array().map(|a| a.len())), (Some("accepted"), Some(2)));
    assert!(!git(&dir, &["branch", "--list"]).contains("imports/"), "merged, so no longer an open branch");
    for f in airside(&dir) {
        let path = f["path"].as_str().unwrap();
        if path != "ontology.yaml" {
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), f["content"].as_str().unwrap(), "{} as proposed", path);
        }
    }
    let (ok, out, err) = lorefile(&["validate", "--no-examples", "--dir", dir.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    // taking back the whole proposal is refused: each group's merge is undone from History
    let (status, r) = page(port, "/api/proposals/take_back", "Priya", json!({ "id": id }));
    assert_eq!(status, 409, "{}", r);
    on_main.check();
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// An agent asking for `summary` again and again; every answer, until stopped.
fn reader(root: &Path, stop: Arc<AtomicBool>, count: Arc<std::sync::atomic::AtomicUsize>) -> std::thread::JoinHandle<Vec<String>> {
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Reader","version":"1"}}})).unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let mut answers = Vec::new();
        let mut i = 1;
        while !stop.load(Ordering::Relaxed) {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":"summary","arguments":{}}})).unwrap();
            line.clear();
            if out.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let j: Json = serde_json::from_str(&line).unwrap_or(Json::Null);
            answers.push(j["result"]["content"][0]["text"].as_str().unwrap_or("").to_string());
            count.fetch_add(1, Ordering::SeqCst);
            i += 1;
        }
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        answers
    })
}

/// Before or after, never half: Taxiway and TaxiwayClosure arrive in the same accept.
fn whole(answer: &str) -> Option<bool> {
    let has = |n: &str| regex::Regex::new(&format!(r"\b{}\b", n)).unwrap().is_match(answer);
    match (has("Taxiway"), has("TaxiwayClosure")) {
        (true, true) => Some(true),
        (false, false) => Some(false),
        _ => None,
    }
}

#[test]
fn an_agent_reading_during_an_accept_sees_main_from_before_or_after_never_half() {
    if !has_git() {
        return;
    }
    let (s, root, dir, srv, id) = waiting("reader", 7903);
    let port = srv.port;
    let on_main = OnMain::watch(&dir);
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    // an agent in its own process (stdio), and one on the server's own MCP, both reading all along
    let stop = Arc::new(AtomicBool::new(false));
    let (n_stdio, n_http) = (Arc::new(std::sync::atomic::AtomicUsize::new(0)), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let stdio = reader(&root, stop.clone(), n_stdio.clone());
    let (hs, hp, hn) = (stop.clone(), port, n_http.clone());
    let over_http = std::thread::spawn(move || {
        let mut answers = Vec::new();
        while !hs.load(Ordering::Relaxed) {
            let (_, r, _) = http(hp, "POST", "/mcp", &[], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "summary", "arguments": {} } })));
            answers.push(r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string());
            hn.fetch_add(1, Ordering::SeqCst);
        }
        answers
    });
    // both are reading before the accept starts
    let deadline = Instant::now() + Duration::from_secs(120);
    while (n_stdio.load(Ordering::SeqCst) < 2 || n_http.load(Ordering::SeqCst) < 2) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": ["area:Taxiways"], "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", r);
    // and go on reading until each has read main from after it, a few times
    let (s0, h0) = (n_stdio.load(Ordering::SeqCst), n_http.load(Ordering::SeqCst));
    let deadline = Instant::now() + Duration::from_secs(120);
    while (n_stdio.load(Ordering::SeqCst) < s0 + 3 || n_http.load(Ordering::SeqCst) < h0 + 3) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::Relaxed);
    for (who, answers) in [("the stdio agent", stdio.join().unwrap()), ("the agent over HTTP", over_http.join().unwrap())] {
        let seen: Vec<Option<bool>> = answers.iter().map(|a| whole(a)).collect();
        assert!(seen.len() > 3, "{} read {} times", who, seen.len());
        assert!(seen.iter().all(|x| x.is_some()), "{} saw half an accept: {:?}", who, answers.iter().zip(&seen).filter(|(_, x)| x.is_none()).map(|(a, _)| a.chars().take(400).collect::<String>()).next());
        assert_eq!(seen.first(), Some(&Some(false)), "{} first read main from before", who);
        assert_eq!(seen.last(), Some(&Some(true)), "{} last read main from after", who);
        let flips = seen.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(flips, 1, "{}: old, then new, once", who);
    }
    on_main.check();
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_large_proposal_is_listed_without_its_texts_and_drawn_as_no_ghost_and_a_small_one_as_before() {
    if !has_git() {
        return;
    }
    let (s, root, dir, srv, id) = waiting("listed", 7904);
    let port = srv.port;
    // a small proposal next to it: one word
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_term", "term": "punter", "means": "Customer" }))]);
    assert!(r[0].contains("queued as p-") || r[0].contains("\"queued\""), "{}", r[0]);
    let props = page_get(port, "/api/proposals", "Priya");
    let all = props["proposals"].as_array().unwrap();
    let big = all.iter().find(|p| p["id"] == id.as_str()).unwrap();
    assert_eq!(big["slim"], true);
    assert_eq!(big["files_count"], 11);
    assert!(big["files"].as_array().unwrap().iter().all(|f| f.get("content").is_none() && f.get("before").is_none()), "no texts: {}", big);
    assert_eq!(big["content"], "");
    let small = all.iter().find(|p| p["id"] != id.as_str()).unwrap();
    assert!(small.get("slim").is_none() && small["content"].as_str().unwrap().contains("punter"), "a small one as before: {}", small);
    assert_eq!(props["cards"][&id]["large"], true);
    // its title keeps the agent's words; its headline is its review's, the same everywhere (0.4.16)
    assert!(props["cards"][&id]["title"].as_str().unwrap().contains("airside draft 2"), "{}", props["cards"][&id]);
    assert_eq!(props["cards"][&id]["headline"], page_get(port, &format!("/api/proposals/{}/review", id), "Priya")["headline"], "{}", props["cards"][&id]);
    // a small proposal's review is today's, cards and all
    let sid = small["id"].as_str().unwrap();
    let srv_small = page_get(port, &format!("/api/proposals/{}/review", sid), "Priya");
    assert!(srv_small.get("large").is_none() && srv_small["changes"].is_array() && srv_small["files"].is_array(), "{}", srv_small);
    // the files a page at a time, and one file's texts on demand
    let files = page_get(port, &format!("/api/proposals/{}/files", id), "Priya");
    assert_eq!(files["total"], 11);
    assert!(files["files"][0].get("after").is_none());
    let one = page_get(port, &format!("/api/proposals/{}/files?file=types/stands/stand.yaml", id), "Priya");
    assert_eq!(one["after"], STAND);
    assert_eq!(one["before"], "");
    // the plane: the bundle is not drawn as a ghost; the small one is
    let plane = page_get(port, "/api/plane", "Priya");
    let w = plane["waiting"].as_array().unwrap();
    let wb = w.iter().find(|x| x["id"] == id.as_str()).unwrap();
    assert_eq!(wb["drawn"], false, "{}", wb);
    assert!(wb["why"].as_str().unwrap().contains("too large to draw"), "{}", wb);
    assert_eq!(w.iter().find(|x| x["id"] == sid).unwrap()["drawn"], true);
    // an agent's error naming what the bundle adds is told it waits there, without compiling it
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_relationship", "type": "Customer", "name": "parks_at", "to": "Stand" }))]);
    assert!(r[0].contains(&id), "the hint names the bundle: {}", r[0]);
    let _ = dir;
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn an_import_from_the_command_line_is_worded_as_the_persons() {
    if !has_git() {
        return;
    }
    let s = scratch("cli-import");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7906);
    let port = srv.port;
    let sheets = s.join("sheets");
    fs::create_dir_all(&sheets).unwrap();
    fs::write(sheets.join("areas.csv"), "area,sub_area,description,owner\nBaggage,Bags,The bag itself.,Baggage lead\n").unwrap();
    fs::write(sheets.join("entities.csv"), "name,area,description,owner,key\nBag,Baggage / Bags,\"One bag: from check-in to the hold.\",Baggage lead,bag_id\n").unwrap();
    fs::write(sheets.join("fields.csv"), "entity,field,type,description\nBag,bag_id,string,The bag's id\nBag,weight_kg,number,\"Weight: in kg\"\n").unwrap();
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", dir.to_str().unwrap(), "--by", "Priya", "--reason", "The baggage draft"]);
    assert!(ok, "{}", err);
    let id = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().next().unwrap().unwrap().path().file_stem().unwrap().to_string_lossy().to_string();
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Vinay");
    assert_eq!(rv["large"], true, "an import opens on its summary");
    assert_eq!(rv["title"], "Import \u{201c}The baggage draft\u{201d}");
    assert_eq!((rv["context"]["agent"].as_str(), rv["context"]["how"].as_str(), rv["context"]["by_person"].as_bool()), (Some("Priya"), Some("from the command line"), Some(true)), "{}", rv["context"]);
    let props = page_get(port, "/api/proposals", "Vinay");
    // one headline, the review's, on its card too (0.4.16): the person's, never an agent's
    assert_eq!(props["cards"][&id]["headline"], rv["headline"], "{}", props["cards"][&id]);
    assert!(rv["headline"].as_str().is_some_and(|h| h.starts_with("Priya suggests ")), "{}", rv["headline"]);
    assert_eq!(props["cards"][&id]["title"], "Import \u{201c}The baggage draft\u{201d}");
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn history_of_a_2800_file_commit_answers_page_by_page() {
    if !has_git() {
        return;
    }
    let s = scratch("history");
    let root = s.join("spaces");
    let dir = root.join("big");
    starter(&dir);
    let srv = serve(&root, 7905);
    let port = srv.port;
    assert!(dir.join(".git").exists());
    // one commit of 2,800 files (rows the loader never reads, so the space stays small)
    for i in 0..2800 {
        let p = dir.join(format!("data/bulk/part_{:02}/rows_{:04}.csv", i / 100, i));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, format!("id,value\n{},{}\n", i, i * 7)).unwrap();
    }
    // a new history leaves data/ out, so these are added on purpose, as someone sharing rows would
    git(&dir, &["add", "-f", "-A", "data"]);
    let o = Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=Loader", "-c", "user.email=loader@localhost", "commit", "-q", "-m", "Load 2,800 files"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let hash = git(&dir, &["rev-parse", "HEAD"]);
    // the log lists its first files and how many there are
    let (status, log, bytes) = http(port, "GET", "/api/git/log?limit=5", &[], None);
    assert_eq!(status, 200);
    let c = &log["commits"][0];
    assert_eq!((c["files"].as_array().unwrap().len(), c["files_total"].as_u64()), (50, Some(2800)), "{}", c["message"]);
    assert!(bytes < 64 * 1024, "the log answer is small: {} bytes", bytes);
    // Show: the files first, 200 at a time
    let t = Instant::now();
    let (status, show, bytes) = http(port, "GET", &format!("/api/git/show?hash={}", hash), &[], None);
    assert_eq!(status, 200, "{}", show);
    assert_eq!((show["paged"].as_bool(), show["files_total"].as_u64(), show["files"].as_array().map(|f| f.len()), show["next"].as_u64()), (Some(true), Some(2800), Some(200), Some(200)));
    assert!(show.get("diff").is_none(), "no diff of 2,800 files in one answer");
    assert!(bytes < 64 * 1024, "one page is small: {} bytes", bytes);
    assert_eq!(show["files"][0]["status"], "added");
    assert_eq!(show["files"][0]["added"], 2);
    let first_page = t.elapsed();
    let (_, last, _) = http(port, "GET", &format!("/api/git/show?hash={}&offset=2600", hash), &[], None);
    assert_eq!((last["files"].as_array().map(|f| f.len()), last["next"].is_null()), (Some(200), true));
    // one file's diff, on click
    let f = last["files"][5]["file"].as_str().unwrap().to_string();
    let (_, one, _) = http(port, "GET", &format!("/api/git/show?hash={}&file={}", hash, f), &[], None);
    assert!(one["diff"].as_str().unwrap_or("").contains("+id,value"), "{}", one);
    let (status, _, _) = http(port, "GET", &format!("/api/git/show?hash={}&file=../outside.yaml", hash), &[], None);
    assert_eq!(status, 404, "never a file outside the space");
    assert_eq!(one["file"], f.as_str());
    // a small commit shows as before: the whole diff at once
    let small = git(&dir, &["rev-parse", "HEAD~1"]);
    let (_, sm, _) = http(port, "GET", &format!("/api/git/show?hash={}", small), &[], None);
    assert!(sm["diff"].is_string() && sm.get("paged").is_none(), "{}", sm);
    eprintln!("history of a 2,800-file commit: first page in {} ms", first_page.as_millis());
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

// ---------------------------------------------------------------------------
// The size check: release only
// ---------------------------------------------------------------------------

fn factor() -> f64 {
    std::env::var("LOREFILE_BUDGET_FACTOR").ok().and_then(|v| v.parse::<f64>().ok()).filter(|f| *f > 0.0).unwrap_or(1.0)
}

/// Part 7's example: +312 entities, about +1,040 links, +505 guardrails and +96 actions in one
/// bundle onto a space with content. Its review answers in under 2 s from a cold server (the page
/// draws the summary from that one answer; `scripts/page-check.py --review` times the click), and
/// accepting one area leaves the rest waiting and main valid.
#[test]
#[ignore]
fn a_1953_change_bundle_opens_in_under_2s_and_one_area_is_accepted() {
    if cfg!(debug_assertions) {
        eprintln!("skipped: timings mean something in a release build only (cargo test --release --test review_big -- --ignored)");
        return;
    }
    if !has_git() {
        return;
    }
    let main_n: usize = std::env::var("LOREFILE_REVIEW_MAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(500);
    let s = scratch("size");
    let root = s.join("spaces");
    let dir = root.join("airport");
    let main = synth::readiness(main_n, 7);
    copy_dir(&main.dir, &dir);
    let (draft, areas) = synth::draft(312, 11, "Air");
    eprintln!("{}", draft.line());
    // the bundle: the draft's files, and main's ontology.yaml with the draft's areas added
    let mut files: Vec<Json> = Vec::new();
    let mut todo = vec![draft.dir.clone()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                files.push(json!({ "path": p.strip_prefix(&draft.dir).unwrap().to_string_lossy(), "content": fs::read_to_string(&p).unwrap() }));
            }
        }
    }
    let mut manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    for a in &areas {
        manifest.push_str(&format!("  - name: {}\n    description: The {} of the airside draft.\n", a, a.to_lowercase()));
    }
    files.push(json!({ "path": "ontology.yaml", "content": manifest }));
    let srv = serve(&root, 7910);
    let port = srv.port;
    let _ = page_get(port, "/api/summary", "Priya");
    let t = Instant::now();
    let r = agent(&root, "Claude Code", &[("propose_bundle", json!({ "files": files, "reason": "airside draft 2" }))]);
    let queued = t.elapsed();
    let id = queued_id(&r[0]);
    // the review, cold: compiled and checked once
    let t = Instant::now();
    let (status, rv, bytes) = http(port, "GET", &format!("/api/proposals/{}/review", id), &[("X-Lorefile-Me", "Priya")], None);
    let cold = t.elapsed();
    assert_eq!(status, 200, "{}", rv);
    assert_eq!(rv["large"], true);
    let total = rv["total"].as_u64().unwrap();
    eprintln!("bundle: {} files, {} changes: {}", files.len(), total, rv["line"]);
    let t = Instant::now();
    let (_, _, _) = http(port, "GET", &format!("/api/proposals/{}/review", id), &[("X-Lorefile-Me", "Priya")], None);
    let warm = t.elapsed();
    let t = Instant::now();
    let (_, cards, cards_bytes) = http(port, "GET", &format!("/api/proposals/{}/changes?group=area:{}", id, areas[0]), &[("X-Lorefile-Me", "Priya")], None);
    let page_t = t.elapsed();
    assert!(cards["cards_to"].as_u64().unwrap() >= 50 || cards["next"].is_null(), "{}", cards["cards_to"]);
    let t = Instant::now();
    let (_, props, props_bytes) = http(port, "GET", "/api/proposals", &[("X-Lorefile-Me", "Priya")], None);
    let list_t = t.elapsed();
    assert!(props["proposals"][0]["slim"] == true);
    if let Ok(copy) = std::env::var("LOREFILE_REVIEW_COPY") {
        let to = PathBuf::from(copy);
        let _ = fs::remove_dir_all(&to);
        copy_dir(&root, &to);
        eprintln!("copied the space with the bundle waiting to {}", to.display());
    }
    // one area with nothing to take from the others: the most entities first
    let area = rv["areas"].as_array().unwrap().iter().find(|a| a["needs"].as_array().map(|n| n.is_empty()).unwrap_or(false) && a["entities"].as_u64().unwrap_or(0) > 0).cloned().expect("an area that stands on its own");
    let needing = rv["areas"].as_array().unwrap().iter().filter(|a| !a["needs"].as_array().unwrap().is_empty()).count();
    let on_main = OnMain::watch(&dir);
    let t = Instant::now();
    let (status, acc) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": [area["key"]], "seen": rv["fingerprint"] }));
    let accept_t = t.elapsed();
    on_main.check();
    assert_eq!(status, 200, "{}", acc);
    let (ok, out, err) = lorefile(&["validate", "--no-examples", "--dir", dir.to_str().unwrap()]);
    assert!(ok, "main is valid: {}{}", out, err);
    let p = proposal(&dir, &id);
    assert_eq!(p["status"], "pending", "the rest waits");
    assert!(git(&dir, &["branch", "--list"]).contains(&format!("imports/{}", id)));
    assert_eq!(git(&dir, &["rev-parse", &format!("imports/{}^", id)]), git(&dir, &["rev-parse", "HEAD"]), "rebased onto the new main");
    let t = Instant::now();
    let (_, rv2, _) = http(port, "GET", &format!("/api/proposals/{}/review", id), &[("X-Lorefile-Me", "Priya")], None);
    let again = t.elapsed();
    let numbers = json!({
        "main_entities": main_n, "bundle_files": files.len(), "changes": total, "line": rv["line"],
        "queue_s": queued.as_secs_f64(), "review_cold_s": cold.as_secs_f64(), "review_warm_s": warm.as_secs_f64(), "review_kb": bytes / 1024,
        "cards_page_s": page_t.as_secs_f64(), "cards_page_kb": cards_bytes / 1024, "proposals_list_s": list_t.as_secs_f64(), "proposals_list_kb": props_bytes / 1024,
        "accepted_area": area["name"], "area_entities": area["entities"], "area_changes": area["things"], "areas_needing_another": needing,
        "accept_area_s": accept_t.as_secs_f64(), "review_after_accept_s": again.as_secs_f64(), "left": rv2["total"],
    });
    println!("{}", numbers);
    eprintln!("{}", numbers);
    assert!((1800..=2200).contains(&total), "about 1,953 changes: {}", total);
    assert!(cold.as_secs_f64() < 2.0 * factor(), "the review answers in under 2 s: {:?}", cold);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
    let _ = (main, draft);
}
