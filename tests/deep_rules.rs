//! A rule nested too deep or too long is refused in words before it is parsed, on every path that
//! takes one: validate and check (CLI and MCP), propose_patch and propose_change, the page's save
//! and Try it, and the sheet import. One MCP request with a rule 30,000 brackets deep overflowed
//! the stack and took the whole server down (0.3.0 release review, E1).
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&name)); } else { fs::copy(e.path(), dst.join(&name)).unwrap(); }
    }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-deep-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// ecommerce, copied into `dir`.
fn ecommerce(dir: &Path) -> PathBuf {
    let space = dir.join("ecommerce");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &space);
    space
}

fn nested(depth: usize) -> String {
    format!("{}order_id != \"\"{}", "(".repeat(depth), ")".repeat(depth))
}

/// A process that ended on its own, never killed by a signal (a stack overflow aborts).
fn run(args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    assert!(o.status.signal().is_none(), "lorefile {:?} was killed by signal {:?}: {}", args, o.status.signal(), String::from_utf8_lossy(&o.stderr));
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// JSON-RPC lines to `lorefile mcp`, one reply per request; the server must outlive them all.
fn talk(dir: &Path, extra: &[&str], requests: &[Json]) -> Vec<Json> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.signal().is_none(), "the MCP server was killed by signal {:?}: {}", out.status.signal(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn call(id: u64, name: &str, args: Json) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}

fn text(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn deep_constraint(rule: &str) -> Json {
    json!({ "op": "add_constraint", "applies_to": "Order", "name": "Deep", "rule": rule, "severity": "block", "rationale": "A test.", "reason": "A test." })
}

/// 30,000 brackets deep is 60,000 characters long: refused for its length first.
const TOO_DEEP: &str = "characters long; a rule may be 4096 at most";

#[test]
fn an_agent_sending_a_rule_too_deep_or_too_long_is_refused_in_words_and_the_server_lives_on() {
    let dir = scratch("mcp");
    ecommerce(&dir);
    let deep = nested(30_000);
    let long = format!("order_id != \"{}\"", "x".repeat(5000));
    let file = format!("constraints:\n  - id: EC-900\n    name: Deep\n    applies_to: Order\n    severity: block\n    rationale: A test.\n    rule: '{}'\n", deep);
    for extra in [&[][..], &["--allow-edit"][..]] {
        let replies = talk(&dir, extra, &[
            call(1, "propose_patch", json!({ "space": "ecommerce", "op": "add_constraint", "applies_to": "Order", "name": "Deep", "rule": deep, "severity": "block", "rationale": "A test." })),
            call(2, "propose_patch", json!({ "space": "ecommerce", "op": "add_constraint", "applies_to": "Order", "name": "Deep", "rule": nested(33), "severity": "block", "rationale": "A test." })),
            call(3, "propose_patch", json!({ "space": "ecommerce", "op": "add_constraint", "applies_to": "Order", "name": "Long", "rule": long, "severity": "block", "rationale": "A test." })),
            call(4, "propose_change", json!({ "space": "ecommerce", "file": "constraints/deep.yaml", "content": file, "reason": "A test." })),
            call(5, "summary", json!({ "space": "ecommerce" })),
        ]);
        assert_eq!(replies.len(), 5, "one reply each, the server alive to the end: {:?}", extra);
        for (i, words) in [(0, TOO_DEEP), (1, "nests brackets 33 deep; a rule may nest 32 at most"), (2, "5014 characters long; a rule may be 4096 at most"), (3, TOO_DEEP)] {
            let t = text(&replies[i]);
            assert!(replies[i]["result"]["isError"] == true || t.contains("\"ok\": false"), "{:?} reply {} is refused: {}", extra, i + 1, &t[..t.len().min(400)]);
            assert!(t.contains(words), "{:?} reply {} says why ({}): {}", extra, i + 1, words, &t[..t.len().min(600)]);
            assert!(!t.contains("queued for review") && !t.contains("written to"), "{:?} reply {} saves nothing: {}", extra, i + 1, &t[..t.len().min(400)]);
        }
        assert!(text(&replies[4]).contains("Order"), "{}", text(&replies[4]));
    }
    assert!(!dir.join("ecommerce/constraints/deep.yaml").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_deep_rule_in_the_files_is_an_error_in_validate_and_a_check_says_so_never_a_crash() {
    let dir = scratch("files");
    let space = ecommerce(&dir);
    fs::write(space.join("constraints/deep.yaml"), format!("constraints:\n  - id: EC-900\n    name: Deep\n    applies_to: Order\n    severity: block\n    rationale: A test.\n    rule: '{}'\n", nested(30_000))).unwrap();
    let d = space.to_str().unwrap();
    let (ok, out) = run(&["validate", "--dir", d, "--no-examples"]);
    assert!(!ok && out.contains("E009") && out.contains("rule EC-900 does not parse: it is 60014 characters long; a rule may be 4096 at most"), "{}", &out[..out.len().min(2000)]);
    let (_, out) = run(&["check", "cancel_order", "order=ORD-1001", "--dir", d, "--no-examples", "--json"]);
    assert!(out.contains("EC-900") && out.contains(TOO_DEEP), "{}", &out[..out.len().min(2000)]);
    let replies = talk(&space, &[], &[call(1, "validate", json!({ "action": "cancel_order", "inputs": { "order": "ORD-1001" } })), call(2, "summary", json!({}))]);
    assert_eq!(replies.len(), 2);
    assert!(text(&replies[0]).contains(TOO_DEEP), "{}", &text(&replies[0])[..text(&replies[0]).len().min(2000)]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_deep_rule_in_a_sheet_is_refused_in_words() {
    let dir = scratch("sheets");
    let sheets = dir.join("sheets");
    let (ok, out) = run(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", out);
    let g = fs::read_to_string(sheets.join("guardrails.csv")).unwrap();
    fs::write(sheets.join("guardrails.csv"), format!("{}OPS-002,Gate,Deep,\"{}\",block,A test.,Gate operations lead,,,,\n", g, nested(30_000).replace("order_id", "gate_code").replace('"', "\"\""))).unwrap();
    let into = dir.join("space");
    let (ok, out) = run(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    assert!(!ok && out.contains(TOO_DEEP), "{}", &out[..out.len().min(2000)]);
    assert!(!into.join("ontology.yaml").exists(), "nothing written");
    let _ = fs::remove_dir_all(&dir);
}

struct Server {
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str(&format!("Content-Type: application/json\r\nX-Lorefile: write\r\nOrigin: http://127.0.0.1:{}\r\n", port));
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
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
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

/// Over HTTP each request has its own thread. A rule at the limit parses there too (the parser
/// recurses once per bracket, deeply in a debug build), one past it is refused in words, and a
/// rule 30,000 deep sent to `/mcp` or the page's Try it takes nothing down.
#[test]
fn the_page_and_mcp_over_http_refuse_a_deep_rule_and_take_one_at_the_limit() {
    let dir = scratch("http");
    let space = ecommerce(&dir);
    let port = 7605;
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", space.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--allow-edit", "--no-auth", "--no-examples", "--no-commit-edits"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut srv = Server { child };
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let (status, r) = http(port, "POST", "/mcp", Some(&call(1, "propose_patch", deep_constraint(&nested(30_000)))));
    assert_eq!(status, 200, "{}", r);
    assert!(text(&r).contains(TOO_DEEP), "{}", &text(&r)[..text(&r).len().min(600)]);
    let (status, r) = http(port, "POST", "/api/patch", Some(&deep_constraint(&nested(33))));
    assert!(status >= 400 && r.to_string().contains("nests brackets 33 deep"), "{} {}", status, &r.to_string()[..r.to_string().len().min(600)]);
    let (status, r) = http(port, "POST", "/api/patch", Some(&deep_constraint(&nested(32))));
    assert_eq!(status, 200, "a rule at the limit is taken: {}", &r.to_string()[..r.to_string().len().min(600)]);
    assert!(r["written"] == true, "{}", r);
    // Try it runs the rule at the limit in a request thread
    let (status, r) = http(port, "POST", "/api/check", Some(&json!({ "action": "cancel_order", "inputs": { "order": "ORD-1001" } })));
    assert_eq!(status, 200, "{}", r);
    assert!(r.to_string().contains("Deep"), "{}", &r.to_string()[..r.to_string().len().min(600)]);
    let (status, _) = http(port, "GET", "/api/summary", None);
    assert_eq!(status, 200, "the server is still up");
    assert!(srv.child.try_wait().unwrap().is_none(), "the server is still running");
    let _ = fs::remove_dir_all(&dir);
}
