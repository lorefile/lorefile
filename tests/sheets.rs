//! Bulk in (specs/2026-11-28-readiness-build-spec.md, work package 8), end to end with the real
//! binary: the sheets template imports into a valid space, an import onto a space with content is
//! one proposal on its own `imports/<id>` branch that Accept merges, `propose_bundle` makes one
//! proposal of 500 files and refuses more in words, and `add_action` saves an action. Through all
//! of it `main` and the folder stay as they are until a person accepts.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-sheets-it-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&name)); } else { fs::copy(e.path(), dst.join(&name)).unwrap(); }
    }
}

fn starter(dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), dir);
    let _ = fs::remove_dir_all(dir.join("skeletons"));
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

fn serve(root: &Path, port: u16, extra: &[&str]) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples"])
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, port }
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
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

fn page(port: u16, method: &str, path: &str, who: &str, body: Json) -> (u16, Json) {
    http(port, method, path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who)], Some(&body))
}

fn page_get(port: u16, path: &str, who: &str) -> Json {
    let (s, j) = http(port, "GET", path, &[("X-Lorefile-Me", who)], None);
    assert_eq!(s, 200, "{} {}", path, j);
    j
}

/// An agent over stdio: `initialize` with its name, then these tool calls; the tool results' texts.
fn agent(root: &Path, client: &str, calls: &[(&str, Json)], extra: &[&str]) -> Vec<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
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

fn proposal(dir: &Path, id: &str) -> Json {
    serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap()
}

/// 500 entity files, each a small entity in its own sub-area folder.
fn five_hundred() -> Vec<Json> {
    (0..500)
        .map(|i| json!({ "path": format!("types/airside/stands/stand_{:03}.yaml", i), "content": format!("entity: Stand{:03}\ndescription: \"Stand {:03}: one place an aircraft parks.\"\narea: Airside\nproperties:\n  stand_code: {{ type: string, key: true }}\n", i, i) }))
        .collect()
}

#[test]
fn the_template_imports_and_validates_with_the_layout_quiet() {
    let s = scratch("template");
    let sheets = s.join("sheets");
    let (ok, _, err) = lorefile(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", err);
    for f in ["entities.csv", "fields.csv", "links.csv", "guardrails.csv", "actions.csv", "words.csv", "metrics.csv", "functions.csv", "sources.csv", "field_sets.csv", "areas.csv", "instances.csv", "space.csv"] {
        assert!(sheets.join(f).is_file(), "{}", f);
    }
    let into = s.join("space");
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--report", "--by", "Priya"]);
    assert!(ok, "{}", err);
    assert!(err.contains("graded \"proposed\""), "{}", err);
    let (ok, out, err) = lorefile(&["validate", "--dir", into.to_str().unwrap(), "--layout", "--json"]);
    assert!(ok, "{}{}", out, err);
    let v: Json = serde_json::from_str(&out).unwrap();
    assert_eq!(v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W124").count(), 0, "{}", v);
    let (ok, out, _) = lorefile(&["describe", "Gate", "--dir", into.to_str().unwrap(), "--json"]);
    assert!(ok);
    assert!(out.contains("\"domain\": \"Operations / Gates\""), "{}", out);
    // a second template into the same folder writes over nothing
    let (ok, _, err) = lorefile(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(!ok && err.contains("never writes over"), "{}", err);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_persons_import_is_worded_as_theirs_and_the_same_sheets_again_propose_no_guardrail() {
    let s = scratch("theirs");
    let sheets = s.join("sheets");
    let (ok, _, err) = lorefile(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", err);
    // a second guardrail with no id, as a person's own sheet has it
    let g = fs::read_to_string(sheets.join("guardrails.csv")).unwrap();
    fs::write(sheets.join("guardrails.csv"), format!("{},Gate,A gate code is short,\"size(gate_code) < 8\",warn,,,,,,\n", g)).unwrap();
    let into = s.join("space");
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya", "--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("had no id; it is OPS-002"), "{}", err);
    let dir = into.to_str().unwrap();

    // still proposed, since nobody has reviewed it, but Priya's import, never an agent's
    let (ok, out, err) = lorefile(&["summary", "--dir", dir]);
    assert!(ok, "{}", err);
    assert!(out.contains("5 imported by Priya and not reviewed"), "{}", out);
    assert!(out.contains("[data binding UNVERIFIED: imported by Priya, nobody has reviewed it]"), "{}", out);
    assert!(out.contains("UNVERIFIED warnings and notes (Priya imported them, nobody has reviewed them): OPS-002"), "{}", out);
    assert!(!out.contains("by an agent") && !out.contains("an agent proposed"), "{}", out);
    let (ok, out, _) = lorefile(&["trust", "--dir", dir]);
    assert!(ok);
    // the four first kinds and, in format 5, the entity, link, action, function and source it brought (D5)
    assert!(out.contains("imported, not reviewed (10)") && !out.contains("proposed by an agent"), "{}", out);
    assert!(out.contains("Unverified: Priya imported this guardrail on"), "{}", out);
    let (ok, out, _) = lorefile(&["describe", "OPS-001", "--dir", dir, "--json"]);
    assert!(ok);
    let d: Json = serde_json::from_str(&out).unwrap();
    assert_eq!(d["trust"]["grade"], "proposed");
    assert!(d["trust"]["say"].as_str().unwrap().starts_with("Unverified: Priya imported this guardrail on"), "{}", d["trust"]);
    // the Overview's reasons say so too
    {
        let srv = serve(&s, 7859, &["--no-auth"]);
        let plane = page_get(srv.port, "/api/plane?space=space", "Vinay").to_string();
        assert!(plane.contains("unverified: imported by Priya on"), "{}", plane);
        assert!(!plane.contains("proposed it on"), "{}", plane);
        let trust = page_get(srv.port, "/api/trust?space=space", "Vinay");
        assert_eq!(trust["counts"]["imported"], 5, "{}", trust["counts"]);
    }

    // the same sheets again: the guardrails are the space's own, so none is proposed
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", dir, "--by", "Priya", "--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("\"A gate code is short\" had no id; Gate already has it with the same rule, so it is OPS-002"), "{}", err);
    assert!(!err.contains("OPS-003"), "{}", err);
    let queued: Vec<Json> = fs::read_dir(into.join(".lorefile/proposals")).map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()).collect()).unwrap_or_default();
    for p in &queued {
        let files: Vec<&str> = p["files"].as_array().map(|a| a.iter().filter_map(|f| f["file"].as_str()).collect()).unwrap_or_default();
        assert!(!files.iter().any(|f| f.starts_with("constraints/")), "no guardrail proposed again: {:?}", files);
    }
    // an import waiting for review is Priya's on the Overview too, never "an agent"
    let more = s.join("more");
    copy_dir(&sheets, &more);
    let e = fs::read_to_string(more.join("entities.csv")).unwrap();
    fs::write(more.join("entities.csv"), format!("{}Stand,Operations / Gates,,,Where an aircraft parks beside a gate.,Gate operations lead,,,,stand_code,,,,,,\n", e)).unwrap();
    let f = fs::read_to_string(more.join("fields.csv")).unwrap();
    fs::write(more.join("fields.csv"), format!("{}Stand,stand_code,string,\"The stand's code, e.g. 214\",,,true,,,,\n", f)).unwrap();
    let (ok, _, err) = lorefile(&["import", "--from-sheets", more.to_str().unwrap(), "--into", dir, "--by", "Priya"]);
    assert!(ok && err.contains("Queued as one proposal"), "{}", err);
    {
        let srv = serve(&s, 7859, &["--no-auth"]);
        let plane = page_get(srv.port, "/api/plane?space=space", "Vinay");
        let w = &plane["waiting"][0];
        assert_eq!((w["agent"].as_str(), w["monogram"].as_str(), w["by_person"].as_bool()), (Some("Priya"), Some("P"), Some(true)), "{}", w);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_name_given_with_by_is_who_the_grades_say_imported_it_even_an_agents() {
    let s = scratch("by");
    let sheets = s.join("sheets");
    let (ok, _, err) = lorefile(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", err);
    // into a new folder, by an agent that names itself: the grades carry that name
    let into = s.join("space");
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "assets drafting agent"]);
    assert!(ok, "{}", err);
    let trust = fs::read_to_string(into.join("trust.yaml")).unwrap();
    assert!(trust.contains("by: \"assets drafting agent via CLI\"") && !trust.contains("person via CLI"), "{}", trust);
    let dir = into.to_str().unwrap();
    let (ok, out, err) = lorefile(&["check", "close_gate", "gate=A12", "--dir", dir, "--no-examples"]);
    assert!(ok, "{}", err);
    assert!(out.contains("rule OPS-001: imported by assets drafting agent (") && out.contains("Gate rows were read through a data binding nobody has reviewed (imported by assets drafting agent,"), "{}", out);
    assert!(!out.contains("imported by a person"), "{}", out);
    let (ok, out, _) = lorefile(&["trust", "--dir", dir]);
    assert!(ok);
    assert!(out.contains("Unverified: assets drafting agent imported this guardrail on"), "{}", out);
    let (ok, out, _) = lorefile(&["summary", "--dir", dir]);
    assert!(ok);
    assert!(out.contains("imported by assets drafting agent and not reviewed"), "{}", out);
    // a person's name, as before; a name that is not a short plain one is set aside, and said so
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", s.join("p").to_str().unwrap(), "--by", "Priya"]);
    assert!(ok, "{}", err);
    assert!(fs::read_to_string(s.join("p/trust.yaml")).unwrap().contains("by: \"Priya via CLI\""));
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", s.join("q").to_str().unwrap(), "--by", "Priya via Slack"]);
    assert!(ok, "{}", err);
    assert!(err.contains("is not a short plain name") && fs::read_to_string(s.join("q/trust.yaml")).unwrap().contains("by: \"person via CLI\""), "{}", err);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn an_import_onto_a_space_with_content_is_a_branch_that_accept_merges() {
    if !has_git() {
        return;
    }
    let s = scratch("onto");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7930, &["--allow-edit", "--no-auth"]);
    let port = srv.port;
    assert!(dir.join(".git").exists(), "history started at start-up");
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let sheets = s.join("sheets");
    fs::create_dir_all(&sheets).unwrap();
    fs::write(sheets.join("areas.csv"), "area,sub_area,description,owner\nBaggage,Bags,The bag itself.,Baggage lead\n").unwrap();
    fs::write(sheets.join("entities.csv"), "name,area,description,owner,key\nBag,Baggage / Bags,\"One bag: from check-in to the hold.\",Baggage lead,bag_id\n").unwrap();
    fs::write(sheets.join("fields.csv"), "entity,field,type,description\nBag,bag_id,string,The bag's id\nBag,weight_kg,number,\"Weight: in kg\"\n").unwrap();
    fs::write(sheets.join("guardrails.csv"), "applies_to,name,rule,severity,rationale,owner\nBag,A bag weighs something,weight_kg > 0,warn,\"Same reason: a scale can't read zero.\",Baggage lead\n").unwrap();
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", dir.to_str().unwrap(), "--by", "Priya", "--reason", "The baggage draft"]);
    assert!(ok, "{}", err);
    assert!(err.contains("on its own branch imports/"), "{}", err);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "main did not move");
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "nothing written into the folder");
    let ps: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).unwrap()).unwrap()).collect();
    assert_eq!(ps.len(), 1, "one proposal");
    let id = ps[0]["id"].as_str().unwrap().to_string();
    assert_eq!(ps[0]["branch"], format!("imports/{}", id));
    // agents read main: the bag is not there for them yet
    let r = agent(&root, "Claude Code", &[("describe", json!({ "name": "Bag" }))], &[]);
    assert!(r[0].to_lowercase().contains("nothing named") || r[0].contains("No ") || r[0].contains("not found"), "{}", r[0]);
    // History › Branches lists it, with who made it
    let b = page_get(port, "/api/git/branches", "Vinay");
    let row = b["branches"].as_array().unwrap().iter().find(|r| r["name"] == format!("imports/{}", id)).cloned().unwrap_or_else(|| panic!("{}", b));
    assert_eq!((row["kind"].as_str(), row["who"].as_str(), row["state"].as_str()), (Some("import"), Some("Priya"), Some("open")), "{}", row);
    // the review shows it as one proposal, and Accept all merges it
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Vinay");
    let (status, ok) = page(port, "POST", "/api/proposals/accept", "Vinay", json!({ "id": id, "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", ok);
    assert!(dir.join("types/baggage/bags/bag.yaml").is_file());
    assert!(fs::read_to_string(dir.join("people.yaml")).unwrap().contains("Baggage lead"), "the owner is a team");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");
    assert!(!git(&dir, &["branch", "--list"]).contains("imports/"), "merged, so no longer an open branch");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "everything committed");
    let r = agent(&root, "Claude Code", &[("describe", json!({ "name": "Bag" }))], &[]);
    assert!(r[0].contains("Baggage / Bags"), "agents read it now: {}", r[0]);
    let (ok, out, _) = lorefile(&["validate", "--dir", dir.to_str().unwrap(), "--json"]);
    assert!(ok, "{}", out);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_bundle_of_500_files_is_one_proposal_on_one_branch_and_accept_all_merges_it() {
    if !has_git() {
        return;
    }
    let s = scratch("bundle");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7931, &["--allow-edit", "--no-auth"]);
    let port = srv.port;
    let head = git(&dir, &["rev-parse", "HEAD"]);
    // even with edits allowed, a bundle is never written straight away
    let r = agent(&root, "Claude Code", &[("propose_bundle", json!({ "files": five_hundred(), "reason": "The stands, all of them." }))], &["--allow-edit"]);
    let j: Json = serde_json::from_str(&r[0]).unwrap_or_else(|_| panic!("{}", r[0]));
    assert_eq!((j["ok"].as_bool(), j["written"].as_bool(), j["files"].as_u64()), (Some(true), Some(false), Some(500)), "{}", j);
    let id = j["queued"].as_str().unwrap().to_string();
    assert_eq!(j["branch"], format!("imports/{}", id), "one branch");
    assert!(j["summary"].as_str().unwrap().contains("+500 entities"), "{}", j);
    let branches: Vec<String> = git(&dir, &["branch", "--list"]).lines().map(|l| l.trim().to_string()).filter(|l| l.contains("imports/") || l.contains("proposals/")).collect();
    assert_eq!(branches, vec![format!("imports/{}", id)], "exactly one branch");
    assert_eq!(fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count(), 1, "exactly one proposal");
    let p = proposal(&dir, &id);
    assert_eq!((p["kind"].as_str(), p["via"].as_str()), (Some("bundle"), Some("agent via MCP (Claude Code)")));
    assert_eq!(p["files"].as_array().unwrap().len(), 500);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "main untouched");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "the folder untouched");
    assert!(!dir.join("types/airside").exists());
    assert_eq!(git(&dir, &["ls-tree", "-r", "--name-only", &format!("imports/{}", id), "types/airside/stands"]).lines().count(), 500, "all 500 on the branch");
    // the page's review and History › Branches show it as one
    let b = page_get(port, "/api/git/branches", "Vinay");
    let row = b["branches"].as_array().unwrap().iter().find(|r| r["name"] == format!("imports/{}", id)).cloned().unwrap_or_else(|| panic!("{}", b));
    assert_eq!((row["files"].as_u64(), row["who"].as_str(), row["state"].as_str()), (Some(500), Some("Claude Code"), Some("open")), "{}", row);
    let props = page_get(port, "/api/proposals", "Vinay");
    let pending: Vec<&Json> = props["proposals"].as_array().map(|a| a.iter().filter(|p| p["status"] == "pending").collect()).unwrap_or_default();
    assert_eq!(pending.len(), 1, "one proposal to review: {}", props);
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Vinay");
    let (status, ok) = page(port, "POST", "/api/proposals/accept", "Vinay", json!({ "id": id, "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", ok);
    assert_eq!(fs::read_dir(dir.join("types/airside/stands")).unwrap().count(), 500, "Accept all wrote all 500");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "one merge commit");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert!(!git(&dir, &["branch", "--list"]).contains("imports/"));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_bundle_over_the_limits_or_outside_the_space_is_refused_in_words() {
    let s = scratch("limits");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let mut many = five_hundred();
    many.push(json!({ "path": "types/one_more.yaml", "content": "entity: OneMore\n" }));
    let big = vec![json!({ "path": "types/big.yaml", "content": format!("entity: Big\ndescription: \"{}\"\n", "x".repeat(5 * 1024 * 1024)) })];
    let r = agent(&root, "Claude Code", &[
        ("propose_bundle", json!({ "files": many })),
        ("propose_bundle", json!({ "files": big })),
        ("propose_bundle", json!({ "files": [{ "path": "../outside.yaml", "content": "entity: X\n" }] })),
        ("propose_bundle", json!({ "files": [{ "path": "people.yaml", "content": "people: []\n" }] })),
        ("propose_bundle", json!({ "files": [{ "path": "types/x.yaml", "content": "entity: X\nrelationships:\n  to: { to: Nowhere }\n" }] })),
    ], &[]);
    assert!(r[0].contains("501 files") && r[0].contains("at most 500"), "{}", r[0]);
    assert!(r[1].contains("at most 5 MB"), "{}", r[1]);
    assert!(r[2].contains("..") && r[2].contains("inside the space"), "{}", r[2]);
    assert!(r[3].contains("people.yaml is written by Lorefile only"), "{}", r[3]);
    assert!(r[4].contains("does not compile") && r[4].contains("nothing was queued"), "{}", r[4]);
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing queued");
    // shipped examples stay read-only
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_bundle","arguments":{ "space": "@supply-chain", "files": [{ "path": "types/x.yaml", "content": "entity: X\n" }] }}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let last: Json = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().last().unwrap()).unwrap();
    let text = last["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(text.contains("read-only"), "{}", text);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_tool_list_and_instructions_name_propose_bundle_and_add_action_saves_an_action() {
    let s = scratch("tools");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let lines: Vec<Json> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(lines[0]["result"]["instructions"].as_str().unwrap().contains("propose_bundle"));
    let tools = lines[1]["result"]["tools"].as_array().unwrap();
    let b = tools.iter().find(|t| t["name"] == "propose_bundle").expect("propose_bundle is listed");
    assert_eq!(b["annotations"]["destructiveHint"], false, "it only queues");
    let patch = tools.iter().find(|t| t["name"] == "propose_patch").unwrap();
    assert!(patch["inputSchema"]["properties"]["op"]["enum"].as_array().unwrap().iter().any(|o| o == "add_action"));

    let ont = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_action", "action": "refund_customer", "description": "Refund a customer's last payment.", "inputs": { "customer": "Customer" }, "requires_approval_from": "Finance lead", "side_effects": "Sends money back.", "reason": "We refund." }))], &[]);
    let j: Json = serde_json::from_str(&r[0]).unwrap_or_else(|_| panic!("{}", r[0]));
    assert!(j["queued"].is_string(), "{}", j);
    let p = proposal(&dir, j["queued"].as_str().unwrap());
    assert!(p["content"].as_str().unwrap().contains("action: refund_customer"), "{}", p);
    assert!(p["summary"].as_str().unwrap().contains("added the action refund_customer"), "{}", p);
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_action", "action": "x", "inputs": { "thing": "Nope" } }))], &[]);
    assert!(r[0].contains("needs an entity"), "{}", r[0]);
    assert_eq!(fs::read_to_string(dir.join("ontology.yaml")).unwrap(), ont);
    let _ = fs::remove_dir_all(&s);
}

/// A name with no Latin letter can't name its file: `出発ゲート` gave `types/…/.yaml`, a hidden
/// name the loader never reads, so the entity was dropped without a word (0.3.0 release review,
/// E6). Refused in words naming the row, as the page refuses it; nothing is written.
#[test]
fn a_name_with_no_latin_letter_is_refused_naming_its_row() {
    let s = scratch("latin");
    let sheets = s.join("sheets");
    let (ok, _, err) = lorefile(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let e = fs::read_to_string(sheets.join("entities.csv")).unwrap();
    fs::write(sheets.join("entities.csv"), format!("{}出発ゲート,Operations / Gates,,,A departure gate.,Gate operations lead,,,,,,,,,,\n", e)).unwrap();
    let a = fs::read_to_string(sheets.join("actions.csv")).unwrap();
    fs::write(sheets.join("actions.csv"), format!("{}ゲートを開く,Open a gate.,gate: Gate,,,,,,,\n", a)).unwrap();
    let into = s.join("space");
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    let said = format!("{}{}", out, err);
    assert!(!ok, "refused: {}", said);
    assert!(said.contains("entities.csv:3: the entity name `出発ゲート` has no Latin letter (a to z), so it can't name its file"), "{}", said);
    assert!(said.contains("actions.csv:3: the action name `ゲートを開く` has no Latin letter"), "{}", said);
    assert!(!into.join("ontology.yaml").exists(), "nothing written");
    // a name with a Latin letter beside others is kept, as before
    fs::write(sheets.join("entities.csv"), format!("{}Café 出発,Operations / Gates,,,A departure café.,Gate operations lead,,,,,,,,,,\n", e)).unwrap();
    fs::write(sheets.join("actions.csv"), a).unwrap();
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    assert!(ok, "{}{}", out, err);
    let (ok, out, _) = lorefile(&["describe", "Café 出発", "--dir", into.to_str().unwrap(), "--json"]);
    assert!(ok && out.contains("A departure café"), "{}", out);
    let _ = fs::remove_dir_all(&s);
}

/// A file the import wrote, as JSON.
fn yaml_at(path: &Path) -> Json {
    serde_yaml::from_str(&fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))).unwrap()
}

/// Format 5 (format freeze spec, 3b, "Sheets"): a column named `extra.icon` reads into that row's
/// `extra: {icon: …}`, on the entities and the guardrails sheets alike. A list cell is a list, a
/// number and a yes keep their type, an empty cell adds nothing, and `--report` no longer lists the
/// columns as not read.
#[test]
fn extra_columns_land_in_the_yaml_as_extra() {
    let s = scratch("extra");
    let sheets = s.join("sheets");
    fs::create_dir_all(&sheets).unwrap();
    fs::write(sheets.join("entities.csv"), "name,area,description,key,extra.icon,extra.erp_table,Colour of the sky\nOrder,Sales,One order from the shop.,order_id,cart,VBAK,blue\nCustomer,Sales,One customer of the shop.,customer_id,,KNA1,\n").unwrap();
    fs::write(sheets.join("fields.csv"), "entity,field,type,extra.tabs\nOrder,order_id,string,\"[summary, lines]\"\nCustomer,customer_id,string,\n").unwrap();
    fs::write(sheets.join("guardrails.csv"), "id,applies_to,name,rule,severity,extra.icon,extra.erp_table,extra.pinned,extra.weight\nOR-001,Order,An order has its id,order_id != \"\",block,shield,VBAK,true,3\n").unwrap();
    let into = s.join("space");
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya", "--json"]);
    assert!(ok, "{}{}", out, err);
    let done: Json = serde_json::from_str(&out).unwrap();
    let dropped = done["notes"]["dropped"].to_string();
    assert!(dropped.contains("Colour of the sky"), "an unknown column is still not read: {}", dropped);
    assert!(!dropped.contains("extra."), "the extra columns are read: {}", dropped);

    let order = yaml_at(&into.join("types/sales/order.yaml"));
    assert_eq!(order["extra"], json!({ "icon": "cart", "erp_table": "VBAK" }), "{}", order);
    assert_eq!(order["properties"]["order_id"]["extra"], json!({ "tabs": ["summary", "lines"] }), "a list cell is a list: {}", order);
    let customer = yaml_at(&into.join("types/sales/customer.yaml"));
    assert_eq!(customer["extra"], json!({ "erp_table": "KNA1" }), "an empty cell adds nothing: {}", customer);
    assert!(customer["properties"]["customer_id"].get("extra").is_none(), "{}", customer);
    let rules = yaml_at(&into.join("constraints/sales.yaml"));
    assert_eq!(rules["constraints"][0]["extra"], json!({ "icon": "shield", "erp_table": "VBAK", "pinned": true, "weight": 3 }), "{}", rules);
    // kept, and shown as `extra` by describe
    let (ok, out, _) = lorefile(&["describe", "Order", "--dir", into.to_str().unwrap(), "--json"]);
    assert!(ok, "{}", out);
    assert_eq!(serde_json::from_str::<Json>(&out).unwrap()["extra"], json!({ "icon": "cart", "erp_table": "VBAK" }), "{}", out);
    let _ = fs::remove_dir_all(&s);
}

/// `extra:` holds at most 20 keys: a 21st `extra.` column is E038 when the import validates what it
/// would write, and nothing is written.
#[test]
fn a_21st_extra_column_is_e038_and_nothing_is_written() {
    let s = scratch("extra21");
    let sheets = s.join("sheets");
    fs::create_dir_all(&sheets).unwrap();
    let keys: Vec<String> = (1..=21).map(|i| format!("extra.k{}", i)).collect();
    let values: Vec<String> = (1..=21).map(|i| format!("v{}", i)).collect();
    fs::write(sheets.join("entities.csv"), format!("name,description,{}\nOrder,One order.,{}\n", keys.join(","), values.join(","))).unwrap();
    let into = s.join("space");
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    let said = format!("{}{}", out, err);
    assert!(!ok, "refused: {}", said);
    assert!(said.contains("does not compile, so nothing was written") && said.contains("E038") && said.contains("`extra:` on entity Order holds 21 keys. It takes up to 20."), "{}", said);
    assert!(!into.join("ontology.yaml").exists(), "nothing written");
    // 20 are fine
    fs::write(sheets.join("entities.csv"), format!("name,description,{}\nOrder,One order.,{}\n", keys[..20].join(","), values[..20].join(","))).unwrap();
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    assert!(ok, "{}{}", out, err);
    assert_eq!(yaml_at(&into.join("types/order.yaml"))["extra"].as_object().map(|m| m.len()), Some(20));
    let _ = fs::remove_dir_all(&s);
}
