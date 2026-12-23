//! History, branches and names (specs/2026-11-28-history-branches-identity.md, "Checks for the
//! build", and the readiness spec's work package 9), end to end with the real binary: history
//! starts by itself, an agent's proposal is a branch that Accept merges, two people each see their
//! own draft while agents see neither until Publish, a page write needs a name, agents are named by
//! `clientInfo.name`, and a git that stops answering leaves no branch half made. Through all of it
//! the space's folder never leaves `main`.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-branches-{}-{}", tag, std::process::id()));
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

/// The starter space, with no repository.
fn starter(dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), dir);
    let _ = fs::remove_dir_all(dir.join("skeletons"));
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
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

fn serve(root: &Path, port: u16, extra: &[&str], env: &[(&str, String)]) -> Server {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    cmd.args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples"]).args(extra).stdout(Stdio::null()).stderr(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, port }
}

/// One request: (status, body as JSON, the response's head).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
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
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)), head.to_string())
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

/// A write from the page: `X-Lorefile: page` and the person's name in the header.
fn page(port: u16, method: &str, path: &str, who: &str, body: Json) -> (u16, Json) {
    let (s, j, _) = http(port, method, path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who)], Some(&body));
    (s, j)
}

/// A read from the page as this person.
fn page_get(port: u16, path: &str, who: &str) -> Json {
    let (s, j, _) = http(port, "GET", path, &[("X-Lorefile-Me", who)], None);
    assert_eq!(s, 200, "{} {}", path, j);
    j
}

/// An MCP tool call over HTTP (the login token's agent; no name).
fn mcp_tool(port: u16, name: &str, args: Json) -> String {
    let (s, r, _) = http(port, "POST", "/mcp", &[], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })));
    assert_eq!(s, 200, "{}", r);
    r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// An agent over stdio: `initialize` with its name, then these tool calls; the tool results' texts.
fn agent(root: &Path, client: &str, calls: &[(&str, Json)], extra: &[&str], env: &[(&str, String)]) -> Vec<String> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    cmd.args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).args(extra).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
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

/// Watches the folder's checked-out branch the whole time a test runs: it must always be `main`.
struct OnMain {
    stop: Arc<AtomicBool>,
    seen: std::thread::JoinHandle<Vec<String>>,
}

impl OnMain {
    fn watch(dir: &Path) -> OnMain {
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s) = (dir.to_path_buf(), stop.clone());
        let seen = std::thread::spawn(move || {
            let mut other = Vec::new();
            while !s.load(Ordering::Relaxed) {
                let b = git(&d, &["rev-parse", "--abbrev-ref", "HEAD"]);
                if b != "main" {
                    other.push(b);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            other
        });
        OnMain { stop, seen }
    }

    fn check(self) {
        self.stop.store(true, Ordering::Relaxed);
        let other = self.seen.join().unwrap();
        assert!(other.is_empty(), "the folder left main: {:?}", other);
    }
}

#[test]
fn history_starts_by_itself_at_start_up_unless_told_not_to_or_inside_another_project() {
    if !has_git() {
        return;
    }
    let s = scratch("startup");
    // a folder of spaces with none of them in a repository: each gets its own, with one line each
    let root = s.join("spaces");
    starter(&root.join("branda"));
    starter(&root.join("acme"));
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--allow-edit", "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    for id in ["branda", "acme"] {
        let dir = root.join(id);
        assert!(said.contains(&format!("History started for {} (its own repository in", id)), "{}", said);
        assert_eq!(git(&dir, &["rev-parse", "--show-toplevel"]), fs::canonicalize(&dir).unwrap().to_string_lossy(), "{} is its own repository", id);
        assert_eq!(git(&dir, &["log", "--format=%an|%s"]), "Lorefile|Start history");
        assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    }
    // started again, nothing more happens
    let again = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--allow-edit", "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    assert!(!String::from_utf8_lossy(&again.stderr).contains("History started"));
    assert_eq!(git(&root.join("branda"), &["rev-list", "--count", "HEAD"]), "1");

    // --no-history leaves it, and so does a read-only server
    let off = s.join("off");
    starter(&off.join("quiet"));
    Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", off.to_str().unwrap(), "--allow-edit", "--no-history", "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", off.to_str().unwrap(), "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    assert!(!off.join("quiet/.git").exists(), "--no-history and a read-only server start no history");

    // a space inside another project's repository is untouched: no repository inside theirs, no commit in it
    let proj = s.join("project");
    fs::create_dir_all(&proj).unwrap();
    git(&proj, &["init", "-q", "-b", "main"]);
    starter(&proj.join("spaces/inside"));
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", proj.join("spaces").to_str().unwrap(), "--allow-edit", "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("History started"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!proj.join("spaces/inside/.git").exists());
    assert_eq!(git(&proj, &["rev-list", "--all", "--count"]), "0", "nothing was committed into the project");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn an_agents_proposal_is_a_branch_that_accept_merges_and_the_folder_never_leaves_main() {
    if !has_git() {
        return;
    }
    let s = scratch("proposal");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7852, &["--allow-edit", "--no-auth"], &[]);
    let port = srv.port;
    assert!(dir.join(".git").exists(), "history started at start-up");
    let watch = OnMain::watch(&dir);
    let glossary = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    let head = git(&dir, &["rev-parse", "HEAD"]);

    // an agent on this machine (edit mode off): its save waits, and is a branch from main's tip, by its name
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "description": "A regular customer.", "reason": "The shop says patron." }))], &[], &[]);
    let id = queued_id(&r[0]);
    assert!(r[0].contains(&format!("on its own branch proposals/{}", id)), "{}", r[0]);
    let p = proposal(&dir, &id);
    assert_eq!(p["via"], "agent via MCP (Claude Code)", "named by clientInfo.name");
    assert_eq!(p["branch"], format!("proposals/{}", id));
    assert!(git(&dir, &["branch", "--list"]).contains(&format!("proposals/{}", id)), "in `git branch`");
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%P", &format!("proposals/{}", id)]), format!("agent via MCP (Claude Code)|{}", head), "made from main's tip by the agent");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "main did not move");
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "nothing written into the folder");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    // agents read main: the word is not there for them
    assert!(mcp_tool(port, "search", json!({ "query": "patron" })).starts_with("No matches"), "MCP reads main");

    // on the History page's Branches
    let b = page_get(port, "/api/git/branches", "Vinay");
    let row = b["branches"].as_array().unwrap().iter().find(|r| r["name"] == format!("proposals/{}", id)).cloned().unwrap_or_else(|| panic!("{}", b));
    assert_eq!((row["kind"].as_str(), row["who"].as_str(), row["state"].as_str()), (Some("proposal"), Some("Claude Code"), Some("open")), "{}", row);
    assert_eq!(b["main"]["name"], "main");
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Vinay");
    assert_eq!(rv["branch"], format!("proposals/{}", id));

    // Accept: a merge commit on main, by the person; the branch goes, the agent's commit stays reachable
    let (status, ok) = page(port, "POST", "/api/proposals/accept", "Vinay", json!({ "id": id, "seen": rv["fingerprint"] }));
    assert_eq!(status, 200, "{}", ok);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("patron"));
    let parents = git(&dir, &["log", "-1", "--format=%P"]);
    assert_eq!(parents.split_whitespace().count(), 2, "a merge commit");
    assert_eq!(parents.split_whitespace().nth(1), p["branch_commit"].as_str(), "its second parent is the proposal's commit");
    let line = git(&dir, &["log", "-1", "--format=%an|%cn|%s"]);
    assert!(line.starts_with("Vinay via page|Vinay via page|Accept: "), "{}", line);
    assert!(!git(&dir, &["branch", "--list"]).contains("proposals/"), "merged, so no longer an open branch");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "everything committed");
    let log = page_get(port, "/api/git/log", "Vinay");
    assert_eq!(log["commits"][0]["merged"], format!("proposals/{}", id), "History says which branch it merged: {}", log["commits"][0]);
    assert!(!mcp_tool(port, "search", json!({ "query": "patron" })).starts_with("No matches"), "agents read it now");

    // Take it back: undone on main, and the proposal (with its branch) waits again
    let (status, r) = page(port, "POST", "/api/proposals/take_back", "Vinay", json!({ "id": id }));
    assert_eq!(status, 200, "{}", r);
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("patron"));
    assert!(git(&dir, &["branch", "--list"]).contains(&format!("proposals/{}", id)), "its branch is back");
    assert_eq!(proposal(&dir, &id)["status"], "pending");
    // Not now: the branch stays, set aside
    let (status, r) = page(port, "POST", "/api/proposals/dismiss", "Vinay", json!({ "id": id, "why": "later" }));
    assert_eq!(status, 200, "{}", r);
    let b = page_get(port, "/api/git/branches", "Vinay");
    let row = b["branches"].as_array().unwrap().iter().find(|r| r["name"] == format!("proposals/{}", id)).cloned().unwrap();
    assert_eq!(row["state"], "set aside");
    watch.check();
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn two_people_each_see_their_own_draft_and_agents_see_neither_until_publish() {
    if !has_git() {
        return;
    }
    let s = scratch("drafts");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7853, &["--allow-edit", "--no-auth"], &[]);
    let port = srv.port;
    let watch = OnMain::watch(&dir);
    let original = fs::read_to_string(dir.join("types/customer.yaml")).unwrap();
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let describe = |who: Option<&str>, name: &str| -> String {
        let h: Vec<(&str, &str)> = who.map(|w| vec![("X-Lorefile-Me", w)]).unwrap_or_default();
        let (_, j, _) = http(port, "GET", &format!("/api/describe?name={}", name), &h, None);
        j["description"].as_str().unwrap_or("").to_string()
    };

    // Vinay and Priya each edit from the page: each edit lands on their own draft branch
    let (status, v) = page(port, "POST", "/api/patch", "Vinay", json!({ "op": "set_type_description", "type": "Customer", "text": "Someone who pays us, said Vinay." }));
    assert_eq!(status, 200, "{}", v);
    assert_eq!((v["written"].as_bool(), v["draft"]["branch"].as_str(), v["draft"]["changes"].as_u64()), (Some(true), Some("drafts/vinay"), Some(1)), "{}", v);
    assert!(v.get("commit").is_none(), "not a commit on main: {}", v);
    let (status, p) = page(port, "POST", "/api/patch", "Priya", json!({ "op": "set_type_description", "type": "Account", "text": "Where the money sits, said Priya." }));
    assert_eq!(status, 200, "{}", p);
    assert_eq!(p["draft"]["branch"], "drafts/priya");
    assert_eq!(fs::read_to_string(dir.join("types/customer.yaml")).unwrap(), original, "the folder is main, untouched");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "main did not move");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    let branches = git(&dir, &["branch", "--list"]);
    assert!(branches.contains("drafts/vinay") && branches.contains("drafts/priya"), "{}", branches);

    // each sees their own draft, nobody else's; MCP and a page with no name see main
    assert_eq!(describe(Some("Vinay"), "Customer"), "Someone who pays us, said Vinay.");
    assert_eq!(describe(Some("Vinay"), "Account"), "A balance-holding account owned by exactly one customer.");
    assert_eq!(describe(Some("Priya"), "Account"), "Where the money sits, said Priya.");
    assert_eq!(describe(Some("Priya"), "Customer"), "A person or company that has signed up with us.");
    assert_eq!(describe(None, "Customer"), "A person or company that has signed up with us.");
    let seen_by_agent = mcp_tool(port, "describe", json!({ "name": "Customer" })) + &mcp_tool(port, "describe", json!({ "name": "Account" }));
    assert!(!seen_by_agent.contains("said Vinay") && !seen_by_agent.contains("said Priya"), "MCP reads main only:\n{}", seen_by_agent);
    let d = page_get(port, "/api/draft", "Vinay");
    // the entity's file, and trust.yaml with the edit's grade of it (format 5 grades entities, D5)
    let files: Vec<&str> = d["draft"]["files"].as_array().unwrap().iter().filter_map(|f| f["file"].as_str()).collect();
    assert_eq!((d["draft"]["changes"].as_u64(), files), (Some(1), vec!["trust.yaml", "types/customer.yaml"]), "{}", d);
    assert_eq!(page_get(port, "/api/summary", "Vinay")["types"].as_array().map(|t| t.len()), Some(2));

    // Vinay publishes: one merge commit on main, by him; agents read it now; his draft is gone
    let (status, r) = page(port, "POST", "/api/draft/publish", "Vinay", json!({}));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%s"]), "Vinay via page|Publish 1 change");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/vinay"));
    assert!(mcp_tool(port, "describe", json!({ "name": "Customer" })).contains("said Vinay"), "agents read the published change");
    assert_eq!(describe(None, "Customer"), "Someone who pays us, said Vinay.");
    assert_eq!(page_get(port, "/api/git/log", "Vinay")["commits"][0]["merged"], "drafts/vinay");
    // Priya sees main with her draft laid over it: her draft holds the whole file, as it was when she edited it
    assert_eq!(describe(Some("Priya"), "Account"), "Where the money sits, said Priya.");
    assert_eq!(describe(Some("Priya"), "Customer"), "A person or company that has signed up with us.");

    // the same file changed on main since her draft began: Publish is refused, naming it; Update lines them up
    let (status, r) = page(port, "POST", "/api/draft/publish", "Priya", json!({}));
    assert_eq!(status, 400, "{}", r);
    assert!(r["error"].as_str().unwrap().contains("types/customer.yaml changed on main since your branch began") && r["error"].as_str().unwrap().contains("Update my branch"), "{}", r);
    assert_eq!(page_get(port, "/api/draft", "Priya")["draft"]["conflicts"], json!(["types/customer.yaml"]));
    let (status, r) = page(port, "POST", "/api/draft/update", "Priya", json!({}));
    assert_eq!(status, 200, "{}", r);
    assert_eq!((r["draft"]["behind"].as_bool(), r["draft"]["changes"].as_u64()), (Some(false), Some(1)), "{}", r);
    assert_eq!(describe(Some("Priya"), "Customer"), "Someone who pays us, said Vinay.", "after Update her draft has main's change too");
    assert_eq!(describe(Some("Priya"), "Account"), "Where the money sits, said Priya.");
    assert_eq!(describe(None, "Account"), "A balance-holding account owned by exactly one customer.", "still not on main");
    let (status, r) = page(port, "POST", "/api/draft/publish", "Priya", json!({}));
    assert_eq!(status, 200, "{}", r);
    let both = fs::read_to_string(dir.join("types/customer.yaml")).unwrap();
    assert!(both.contains("said Vinay") && both.contains("said Priya"), "both changes are on main:\n{}", both);

    // Discard throws a draft away and leaves main alone
    let (status, _) = page(port, "POST", "/api/patch", "Vinay", json!({ "op": "set_type_description", "type": "Customer", "text": "Second thoughts." }));
    assert_eq!(status, 200);
    assert_eq!(describe(Some("Vinay"), "Customer"), "Second thoughts.");
    let (status, r) = page(port, "POST", "/api/draft/discard", "Vinay", json!({}));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(describe(Some("Vinay"), "Customer"), "Someone who pays us, said Vinay.");
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/"));
    watch.check();
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_page_write_with_no_name_is_refused_and_a_script_write_still_works() {
    if !has_git() {
        return;
    }
    let s = scratch("names");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let srv = serve(&root, 7854, &["--allow-edit", "--no-auth"], &[]);
    let port = srv.port;
    let body = json!({ "op": "set_type_description", "type": "Customer", "text": "Written by a script." });
    // the page's header and no name: refused, nothing written
    let (status, r, _) = http(port, "POST", "/api/patch", &[("X-Lorefile", "page")], Some(&body));
    assert_eq!((status, r["error"].as_str().map(|e| e.starts_with("Say who you are first"))), (400, Some(true)), "{}", r);
    let (status, r, _) = http(port, "POST", "/api/patch", &[("X-Lorefile", "page")], Some(&json!({ "op": "set_type_description", "type": "Customer", "text": "x", "by": "agent smith" })));
    assert_eq!(status, 400, "a name that can't stand in history is no name: {}", r);
    assert!(!git(&dir, &["branch", "--list"]).contains("drafts/"));
    // a read sent as POST needs no name (`/api/query` needs the `duckdb` feature, tests/README.md)
    if cfg!(feature = "duckdb") {
        let (status, _, _) = http(port, "POST", "/api/query", &[("X-Lorefile", "page")], Some(&json!({ "sql": "select 1" })));
        assert_eq!(status, 200);
    }
    // a script (the `write` header) keeps today's behaviour: straight to main, as "person via page"
    let (status, r, _) = http(port, "POST", "/api/patch", &[("X-Lorefile", "write")], Some(&body));
    assert_eq!(status, 200, "{}", r);
    assert!(r.get("draft").is_none() && r["commit"].is_string(), "{}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%s"]), "person via page|Described Customer");
    drop(srv);

    // history off (--no-history): a page edit with a name is saved straight to the files, as before
    let off = s.join("off");
    starter(&off.join("quiet"));
    let srv = serve(&off, 7855, &["--allow-edit", "--no-auth", "--no-history"], &[]);
    let (status, r) = page(7855, "POST", "/api/patch", "Vinay", json!({ "op": "set_type_description", "type": "Customer", "text": "Straight in." }));
    assert_eq!(status, 200, "{}", r);
    assert!(r.get("draft").is_none(), "{}", r);
    assert!(fs::read_to_string(off.join("quiet/types/customer.yaml")).unwrap().contains("Straight in."));
    assert_eq!(page_get(7855, "/api/draft", "Vinay")["on"], false);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn agents_on_the_agent_token_are_named_by_the_name_they_give_when_they_connect() {
    let s = scratch("client");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    let token = "branches-test-token-0123456789-abcdefghij";
    // agents connect with their own token since 0.3.6; the login token is the page's
    let agent = "branches-test-agent-0123456789-abcdefghij";
    let srv = serve(&root, 7856, &["--token", token, "--agent-token", agent], &[]);
    let port = srv.port;
    let bearer = format!("Bearer {}", agent);
    let (status, r, head) = http(port, "POST", "/mcp", &[("Authorization", &bearer)], Some(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Claude Code", "version": "2" } } })));
    assert_eq!(status, 200, "{}", r);
    assert!(r["result"]["instructions"].as_str().unwrap().contains("You always read `main`"), "the server instructions say agents read main");
    let sid = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Mcp-Session-Id")).map(|(_, v)| v.trim().to_string())).unwrap_or_else(|| panic!("no session id:\n{}", head));
    let propose = |term: &str, session: Option<&str>| -> String {
        let mut h = vec![("Authorization", bearer.as_str())];
        if let Some(sid) = session {
            h.push(("Mcp-Session-Id", sid));
        }
        let (status, r, _) = http(port, "POST", "/mcp", &h, Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": term, "means": "Customer", "reason": "test" } } })));
        assert_eq!(status, 200, "{}", r);
        queued_id(r["result"]["content"][0]["text"].as_str().unwrap())
    };
    let named = propose("patron", Some(&sid));
    assert_eq!(proposal(&dir, &named)["via"], "agent via MCP (Claude Code)");
    let plain = propose("shopper", None);
    assert_eq!(proposal(&dir, &plain)["via"], "agent via MCP", "with no session, as before");
    // the session ends: its name is forgotten, and its id is unknown from then on (404: the client
    // starts again, as MCP says, #61)
    let (status, _, _) = http(port, "DELETE", "/mcp", &[("Authorization", &bearer), ("Mcp-Session-Id", &sid)], None);
    assert_eq!(status, 204);
    let (status, r, _) = http(port, "POST", "/mcp", &[("Authorization", &bearer), ("Mcp-Session-Id", &sid)], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })));
    assert_eq!(status, 404, "{}", r);
    let after = propose("buyer", None);
    assert_eq!(proposal(&dir, &after)["via"], "agent via MCP");
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// A `git` that runs `rule` (a line of shell) first, then the real git; it goes first on PATH.
fn fake_git(dir: &Path, rule: &str) -> String {
    let real = String::from_utf8_lossy(&Command::new("sh").args(["-c", "command -v git"]).output().unwrap().stdout).trim().to_string();
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let p = bin.join("git");
    fs::write(&p, format!("#!/bin/sh\n{}\nexec '{}' \"$@\"\n", rule, real)).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default())
}

/// Which history backend the library runs in this test build (#54): the built-in with the
/// `git-builtin` feature, unless the test-only `test-history` build was told `LOREFILE_HISTORY=shell`.
fn history_backend() -> &'static str {
    let shell = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell");
    if cfg!(feature = "git-builtin") && !shell { "builtin" } else { "shell" }
}

/// The git program's time limit (the built-in waits on no program: there, a git that hangs on
/// PATH plays no part and the save is made at once).
#[test]
fn a_git_that_stops_answering_leaves_no_branch_half_made_and_nobody_waits() {
    if !has_git() {
        return;
    }
    let s = scratch("freeze");
    let root = s.join("spaces");
    let dir = root.join("branda");
    starter(&dir);
    // history first, with the real git
    Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--allow-edit", "--no-examples"]).stdin(Stdio::null()).output().unwrap();
    assert!(dir.join(".git").exists());
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let wait = vec![("LOREFILE_GIT_WAIT", "1".to_string()), ("LOREFILE_GIT_RETRY", "2".to_string())];

    // a draft: git hangs on the very last step, moving the branch
    let mut env = wait.clone();
    env.push(("PATH", fake_git(&s.join("hang-ref"), "case \"$*\" in *update-ref*) sleep 30;; esac")));
    let srv = serve(&root, 7857, &["--allow-edit", "--no-auth"], &env);
    let t = Instant::now();
    let (status, r) = page(srv.port, "POST", "/api/patch", "Vinay", json!({ "op": "set_type_description", "type": "Customer", "text": "Never saved." }));
    let took = t.elapsed().as_secs_f64();
    assert!(took < 5.0, "the save waited {:.1} s", took);
    if history_backend() == "builtin" {
        assert_eq!(status, 200, "the built-in runs no git, hanging or not: {}", r);
        return;
    }
    assert!(status >= 400 && r["error"].as_str().unwrap_or("").contains("git did not answer"), "{} {}", status, r);
    // meanwhile and after, a read answers
    let t = Instant::now();
    let (status, _, _) = http(srv.port, "GET", "/api/search?q=customer", &[("X-Lorefile-Me", "Vinay")], None);
    assert!(status == 200 && t.elapsed().as_secs_f64() < 5.0);
    drop(srv);
    assert_eq!(git(&dir, &["for-each-ref", "refs/heads/drafts"]), "", "no draft branch, half made or whole");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "main did not move");
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert!(!fs::read_to_string(dir.join("types/customer.yaml")).unwrap().contains("Never saved."));

    // a proposal: git hangs making the branch's commit; the proposal waits all the same, with no branch
    let mut env = wait.clone();
    env.push(("PATH", fake_git(&s.join("hang-commit"), "case \"$*\" in *commit-tree*) sleep 30;; esac")));
    let t = Instant::now();
    let r = agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "test" }))], &[], &env);
    assert!(t.elapsed().as_secs_f64() < 5.0, "the agent waited {:.1} s", t.elapsed().as_secs_f64());
    let id = queued_id(&r[0]);
    assert!(proposal(&dir, &id).get("branch").is_none(), "no branch recorded");
    assert_eq!(git(&dir, &["for-each-ref", "refs/heads/proposals"]), "", "no proposal branch");
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head);
    let _ = fs::remove_dir_all(&s);
}
