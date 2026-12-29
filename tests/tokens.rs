//! Named agent tokens (#43), end to end through the real program: `lorefile token add` makes one,
//! `lorefile serve` takes it on `/mcp` and nowhere else, its level decides the propose tools and
//! whether a suggestion is written, `--private` decides `include_private`, `--as` is its caller,
//! and a revoke counts from the next request, and closes the notification stream of a session the
//! token opened (#61). One token can't hold every stream or push out another caller's session, and
//! one made without `--private` hears of no change made only under `private/`. The single agent token is exactly as before. Every space here is made up.
//! Ports 7800 to 7818 are this file's own.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/sse.rs"]
mod sse;

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TOKEN: &str = "tokens-test-login-token-0123456789abcdefghijk";
const AGENT: &str = "tokens-test-agent-token-0123456789abcdefghijk";
const READ_ONLY: &str = "this token may only read; a person makes one that may suggest with `lorefile token add <name> --level propose`";
const UNNAMED: &str = "This token acts as no caller: a person makes it again with --as (lorefile token add <name> --as <caller>).";
/// The tools a read token is never offered: the propose tools, and (0.4.37) `learn_tools`, which only a caller that may
/// save sends.
const PROPOSE_TOOLS: [&str; 7] = ["propose_patch", "propose_change", "learn_file", "learn_run", "propose_bundle", "learn_schema", "learn_tools"];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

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

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-tokens-http-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    /// A copy of a folder of the repository (an example or a fixture) at `<scratch>/<name>`.
    fn copy(tag: &str, from: &str, name: &str) -> (Scratch, PathBuf) {
        let s = Scratch::new(tag);
        let dir = s.0.join(name);
        copy_dir(&root().join(from), &dir);
        (s, dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `lorefile token add <name> <args…> --json --dir <dir>`: the token, printed once.
fn token_add(dir: &Path, name: &str, args: &[&str]) -> String {
    let out = bin().args(["token", "add", name]).args(args).args(["--json", "--dir"]).arg(dir).output().unwrap();
    assert!(out.status.success(), "token add {}: {}", name, String::from_utf8_lossy(&out.stderr));
    let j: Json = serde_json::from_slice(&out.stdout).unwrap();
    j["token"].as_str().unwrap().to_string()
}

/// A running server; its stderr lines are kept for the start-up lines.
struct Server {
    child: Child,
    port: u16,
    lines: Arc<Mutex<Vec<String>>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    fn text(&self) -> String {
        std::thread::sleep(Duration::from_millis(150));
        self.lines.lock().unwrap().join("\n")
    }
}

/// `serve` on `dir` with the login token and the agent token, plus `extra`.
fn serve(dir: &Path, port: u16, extra: &[&str]) -> Server {
    let mut cmd = bin();
    cmd.args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples"]).env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_PUBLIC_URL").env("LOREFILE_AGENT_TOKEN", AGENT);
    // a notification stream looks again every 200 ms, not 15 s (#61)
    cmd.env("LOREFILE_TEST_STREAM_TICK_MS", "200");
    if !extra.contains(&"--no-auth") {
        cmd.args(["--token", TOKEN]);
    }
    let mut child = cmd.args(extra).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (err, sink) = (child.stderr.take().unwrap(), Arc::clone(&lines));
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            sink.lock().unwrap().push(l);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server { child, port, lines }
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}
impl Resp {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({}): {} {}", e, self.status, self.body))
    }
}

/// One raw HTTP/1.1 request (a chunked body put back together).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut body = bytes[at..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (Vec::new(), &body[..]);
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            let after = &rest[i + 2..];
            if n == 0 || after.len() < n {
                break;
            }
            out.extend_from_slice(&after[..n]);
            rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
        }
        body = out;
    }
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    Resp { status, head, body: String::from_utf8_lossy(&body).into_owned() }
}

/// One JSON-RPC message to `path` with this bearer.
fn rpc_at(port: u16, path: &str, bearer: &str, msg: &Json) -> Resp {
    let auth = format!("Bearer {}", bearer);
    http(port, "POST", path, &[("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string())
}

fn rpc(port: u16, bearer: &str, msg: &Json) -> Json {
    let r = rpc_at(port, "/mcp", bearer, msg);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn tools_list(port: u16, bearer: &str) -> Vec<String> {
    rpc(port, bearer, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// `tools/call`: whether it is an error, and the text of each part.
fn tool(port: u16, bearer: &str, name: &str, args: Json) -> (bool, Vec<String>) {
    let reply = rpc(port, bearer, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }));
    let r = &reply["result"];
    (r["isError"].as_bool().unwrap_or(false), r["content"].as_array().unwrap_or_else(|| panic!("{}", reply)).iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect())
}

fn add_term(term: &str) -> Json {
    json!({ "op": "add_term", "term": term, "means": "Supplier", "reason": "Finance says it." })
}

/// The proposals waiting in a space, oldest first.
fn proposals_of(dir: &Path) -> Vec<Json> {
    let mut out: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).map(|rd| rd.filter_map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).ok()?).ok()).collect()).unwrap_or_default();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out
}

fn page_cookie(port: u16) -> String {
    let r = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    assert_eq!(r.status, 200, "sign-in: {}", r.body);
    r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string()
}

/// An action only `callers` may ask for, added to a copy of the supply-chain example.
fn limit_to(dir: &Path, callers: &str) {
    let text = format!("action: ask_quote\ndescription: Ask a supplier for a quote.\ninputs:\n  amount: number\nchecks: []\nmay_be_called_by: [{}]\nside_effects: Sends one e-mail to the supplier.\n", callers);
    fs::write(dir.join("actions/ask_quote.yaml"), text).unwrap();
}

fn ask_quote(port: u16, bearer: &str, caller: Option<&str>) -> Json {
    let mut args = json!({ "action": "ask_quote", "inputs": { "amount": 120 } });
    if let Some(c) = caller {
        args["caller"] = json!(c);
    }
    let (err, texts) = tool(port, bearer, "validate", args);
    assert!(!err, "{:?}", texts);
    serde_json::from_str(&texts[0]).unwrap()
}

// ---------------------------------------------------------------------------

#[test]
fn a_read_token_lists_no_propose_tool_and_is_refused_one() {
    let (_s, dir) = Scratch::copy("read", "examples/supply-chain", "shop");
    let t = token_add(&dir, "open-webui", &["--level", "read"]);
    let _srv = serve(&dir, 7800, &["--allow-edit"]);
    let names = tools_list(7800, &t);
    assert!(names.contains(&"summary".to_string()) && names.contains(&"validate".to_string()), "{:?}", names);
    for p in PROPOSE_TOOLS {
        assert!(!names.contains(&p.to_string()), "{} is listed for a read token: {:?}", p, names);
    }
    let glossary = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    let (err, texts) = tool(7800, &t, "propose_patch", add_term("seller"));
    assert!(err, "{:?}", texts);
    assert_eq!(texts, [READ_ONLY]);
    assert!(proposals_of(&dir).is_empty(), "nothing queued");
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "nothing written");
    // the agent token still has every tool
    assert!(tools_list(7800, AGENT).contains(&"propose_patch".to_string()));
}

#[test]
fn a_propose_token_never_writes_even_with_allow_edit() {
    let (_s, dir) = Scratch::copy("propose", "examples/supply-chain", "shop");
    let t = token_add(&dir, "nightly", &["--level", "propose"]);
    let _srv = serve(&dir, 7801, &["--allow-edit"]);
    let glossary = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    let (err, texts) = tool(7801, &t, "propose_patch", add_term("seller"));
    assert!(!err, "{:?}", texts);
    assert!(!texts.join(" ").contains("written to glossary.yaml"), "{:?}", texts);
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "the file is unchanged");
    assert_eq!(proposals_of(&dir).len(), 1, "queued for a person");
}

#[test]
fn a_direct_token_writes_only_with_allow_edit() {
    let (_s, dir) = Scratch::copy("direct", "examples/supply-chain", "shop");
    let t = token_add(&dir, "nightly", &["--level", "direct"]);
    let srv = serve(&dir, 7802, &["--allow-edit", "--no-commit-edits"]);
    let (err, texts) = tool(7802, &t, "propose_patch", add_term("seller"));
    assert!(!err && texts.join(" ").contains("written to glossary.yaml"), "{:?}", texts);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("- term: seller"));
    drop(srv);
    // without --allow-edit it waits, like everything
    let _srv = serve(&dir, 7802, &[]);
    let (err, texts) = tool(7802, &t, "propose_patch", add_term("parts-house"));
    assert!(!err, "{:?}", texts);
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("- term: parts-house"));
    assert_eq!(proposals_of(&dir).len(), 1, "queued");
}

#[test]
fn a_proposal_names_its_token() {
    let (_s, dir) = Scratch::copy("label", "examples/supply-chain", "shop");
    let t = token_add(&dir, "nightly", &["--level", "propose"]);
    let _srv = serve(&dir, 7803, &[]);
    let (err, texts) = tool(7803, &t, "propose_patch", add_term("seller"));
    assert!(!err, "{:?}", texts);
    let p = proposals_of(&dir);
    let via = p[0]["via"].as_str().unwrap();
    assert!(regex::Regex::new(r#"^agent via MCP \(token "nightly", made \d{1,2} [A-Z][a-z]{2}\)$"#).unwrap().is_match(via), "{}", via);
    assert!(p[0].get("caller").is_none(), "no bound caller: {}", p[0]);
    // #68: a token made with --as is named with its caller, after the label; the address stays
    let restock = token_add(&dir, "restock", &["--level", "propose", "--as", "Restock bot"]);
    let (err, texts) = tool(7803, &restock, "propose_patch", add_term("parts-house"));
    assert!(!err, "{:?}", texts);
    let p = proposals_of(&dir);
    let bound = p.iter().find(|p| p["via"].as_str().unwrap().contains("\"restock\"")).expect("the restock token's proposal");
    let via = bound["via"].as_str().unwrap();
    assert!(regex::Regex::new(r#"^agent via MCP \(token "restock", made \d{1,2} [A-Z][a-z]{2}\) as Restock bot$"#).unwrap().is_match(via), "{}", via);
    assert_eq!(bound["caller"], "Restock bot");
}

#[test]
fn an_agent_cannot_name_itself_as_a_token() {
    let (_s, dir) = Scratch::copy("forge", "examples/supply-chain", "shop");
    let _srv = serve(&dir, 7804, &[]);
    for (i, name) in ["token \"nightly\"", "token nightly"].iter().enumerate() {
        let init = rpc_at(7804, "/mcp", AGENT, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": name, "version": "1" }, "capabilities": {} } }));
        assert_eq!(init.status, 200, "{}", init.body);
        let session = init.header("Mcp-Session-Id");
        let auth = format!("Bearer {}", AGENT);
        let mut h = vec![("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
        if let Some(s) = &session {
            h.push(("Mcp-Session-Id", s.as_str()));
        }
        let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": add_term(&format!("seller{}", i)) } });
        assert_eq!(http(7804, "POST", "/mcp", &h, &msg.to_string()).status, 200);
    }
    let p = proposals_of(&dir);
    assert_eq!(p.len(), 2);
    for one in &p {
        assert!(!one["via"].as_str().unwrap().starts_with("agent via MCP (token \""), "{}", one["via"]);
    }
}

#[test]
fn a_token_without_private_reads_no_private_definition() {
    let (_s, dir) = Scratch::copy("private", "tests/fixtures/private", "consultant");
    let shut = token_add(&dir, "open-webui", &["--level", "direct"]);
    let open = token_add(&dir, "owner-script", &["--private"]);
    let _srv = serve(&dir, 7805, &["--allow-edit", "--no-commit-edits"]);
    let (_, got) = tool(7805, &shut, "summary", json!({ "include_private": true }));
    assert!(!got[0].contains("Patron"), "{:?}", got);
    assert_eq!(got.len(), 2, "{:?}", got);
    assert!(got[1].starts_with("include_private is not allowed on this connection") && got[1].ends_with("for a named token by making it with --private."), "{:?}", got);
    let (_, got) = tool(7805, &open, "summary", json!({ "include_private": true }));
    assert!(got[0].contains("Patron") && got.len() == 1, "{:?}", got);
    // a direct token that may not read them: on this space every change it sends waits
    let before = fs::read_to_string(dir.join("glossary.yaml")).unwrap_or_default();
    let (_, got) = tool(7805, &shut, "propose_patch", json!({ "op": "add_term", "term": "retainer", "means": "Engagement", "reason": "Said so." }));
    let all = got.join(" ");
    assert!(all.contains("This connection may not read private definitions") && all.contains("for a named token by making it with --private."), "{:?}", got);
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap_or_default(), before, "it waits, nothing written");
}

#[test]
fn a_token_asks_as_its_as_and_never_as_it_says() {
    let (_s, dir) = Scratch::copy("caller", "examples/supply-chain", "shop");
    limit_to(&dir, "support-agent");
    let bound = token_add(&dir, "helpdesk", &["--as", "support-agent"]);
    let plain = token_add(&dir, "script", &[]);
    let _srv = serve(&dir, 7806, &[]);
    let j = ask_quote(7806, &bound, None);
    assert_eq!((j["verdict"].as_str(), &j["caller"]), (Some("pass"), &json!({ "name": "support-agent", "known_by": "connection", "allowed": true })), "{}", j);
    let j = ask_quote(7806, &bound, Some("billing-agent"));
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n == "caller \"billing-agent\" ignored: this connection is support-agent"), "{}", j);
    // without --as: never taken at its word
    let j = ask_quote(7806, &plain, Some("support-agent"));
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(j.get("caller").is_none(), "{}", j);
    assert!(j["summary"].as_str().unwrap().contains(&format!("ask_quote is limited to [support-agent]. {}", UNNAMED)), "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n.as_str() == Some(&format!("caller \"support-agent\" ignored. {}", UNNAMED))), "{}", j);
    // the agent token: as said, as before
    let j = ask_quote(7806, AGENT, Some("support-agent"));
    assert_eq!((j["verdict"].as_str(), j["caller"]["known_by"].as_str()), (Some("pass"), Some("said")), "{}", j);
}

#[test]
fn a_named_token_opens_mcp_and_nothing_else() {
    let (_s, dir) = Scratch::copy("only-mcp", "examples/supply-chain", "shop");
    let t = token_add(&dir, "open-webui", &["--level", "direct", "--private"]);
    let _srv = serve(&dir, 7807, &["--allow-edit"]);
    let bearer = format!("Bearer {}", t);
    for (method, path) in [("GET", "/api/summary"), ("GET", "/api/oauth/connections"), ("GET", "/api/tokens"), ("GET", "/api/proposals"), ("POST", "/api/auth/reveal"), ("POST", "/api/proposals/accept")] {
        let r = http(7807, method, path, &[("Authorization", &bearer), ("X-Lorefile", "write"), ("Content-Type", "application/json")], "{}");
        assert!(r.status == 401 || r.status == 403, "{} {}: {} {}", method, path, r.status, r.body);
        assert!(r.header("Set-Cookie").is_none(), "{} {} set a cookie", method, path);
    }
    // the page's sign-in, given the named token
    let r = http(7807, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": t }).to_string());
    assert_eq!(r.status, 401, "{}", r.body);
    assert!(r.header("Set-Cookie").is_none());
    let r = http(7807, "GET", &format!("/?token={}", t), &[], "");
    assert!(r.header("Set-Cookie").is_none(), "{}", r.head);
    assert!(r.body.contains("That is an AI app&#39;s token, which opens the AI connection (/mcp) and never the page"), "what it is, and what to do instead (#108): {} {}", r.status, r.body);
    // and /mcp opens
    assert_eq!(rpc_at(7807, "/mcp", &t, &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 200);
}

#[test]
fn a_revoked_token_gets_401_at_its_next_request_without_a_restart() {
    let (_s, dir) = Scratch::copy("revoke", "examples/supply-chain", "shop");
    let a = token_add(&dir, "open-webui", &[]);
    let b = token_add(&dir, "nightly", &["--level", "propose"]);
    let _srv = serve(&dir, 7808, &[]);
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(rpc_at(7808, "/mcp", &a, &ping).status, 200);
    // from the command line, while the server runs
    let out = bin().args(["token", "revoke", "open-webui", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Revoked open-webui. A running server refuses it from its next request."));
    assert_eq!(rpc_at(7808, "/mcp", &a, &ping).status, 401);
    assert_eq!(rpc_at(7808, "/mcp", &b, &ping).status, 200, "the other token never notices");
    // one made while it runs works at once; the page's Revoke takes it out again
    let c = token_add(&dir, "cron", &[]);
    assert_eq!(rpc_at(7808, "/mcp", &c, &ping).status, 200);
    let cookie = page_cookie(7808);
    let r = http(7808, "POST", "/api/tokens/cron/revoke", &[("Cookie", &cookie), ("X-Lorefile", "write"), ("Content-Type", "application/json")], "{}");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["ok"], true);
    assert!(r.json()["tokens"].as_array().unwrap().iter().all(|x| x["name"] != "cron"));
    assert_eq!(rpc_at(7808, "/mcp", &c, &ping).status, 401);
    assert_eq!(rpc_at(7808, "/mcp", &b, &ping).status, 200);
    assert_eq!(rpc_at(7808, "/mcp", AGENT, &ping).status, 200, "the agent token still works");
    let text = fs::read_to_string(dir.join(".lorefile/tokens.json")).unwrap();
    assert!(!text.contains("lft_"), "hashes only: {}", text);
}

#[test]
fn the_page_revoke_needs_the_page() {
    let (_s, dir) = Scratch::copy("page-revoke", "examples/supply-chain", "shop");
    let t = token_add(&dir, "nightly", &[]);
    let _srv = serve(&dir, 7809, &[]);
    let agent = format!("Bearer {}", AGENT);
    let own = format!("Bearer {}", t);
    for (who, h) in [("the agent token", vec![("Authorization", agent.as_str())]), ("the named token", vec![("Authorization", own.as_str())]), ("no cookie", vec![])] {
        let mut h = h;
        h.extend([("X-Lorefile", "write"), ("Content-Type", "application/json")]);
        let r = http(7809, "POST", "/api/tokens/nightly/revoke", &h, "{}");
        assert!(r.status == 401 || r.status == 403, "{}: {} {}", who, r.status, r.body);
    }
    let cookie = page_cookie(7809);
    assert_eq!(http(7809, "POST", "/api/tokens/nightly/revoke", &[("Cookie", &cookie), ("Content-Type", "application/json")], "{}").status, 403, "the write header is still needed");
    assert_eq!(rpc_at(7809, "/mcp", &t, &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 200, "nothing was revoked");
    let list = http(7809, "GET", "/api/tokens", &[("Cookie", &cookie)], "").json();
    assert_eq!(list["tokens"][0]["name"], "nightly");
    assert_eq!(list["used"], true);
    assert!(!list.to_string().contains("sha256") && !list.to_string().contains("lft_"), "{}", list);
}

#[test]
fn the_agent_token_is_exactly_as_before() {
    let (_s, dir) = Scratch::copy("agent", "examples/supply-chain", "shop");
    limit_to(&dir, "support-agent");
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } });
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let srv = serve(&dir, 7810, &[]);
    let before = (rpc_at(7810, "/mcp", AGENT, &init).body, rpc_at(7810, "/mcp", AGENT, &list).body);
    drop(srv);
    token_add(&dir, "open-webui", &[]);
    token_add(&dir, "nightly", &["--level", "direct", "--as", "words-bot", "--private"]);
    let srv = serve(&dir, 7810, &[]);
    let after = (rpc_at(7810, "/mcp", AGENT, &init).body, rpc_at(7810, "/mcp", AGENT, &list).body);
    assert_eq!(before, after, "the same bytes with two named tokens in the file");
    assert!(srv.text().contains("Tokens  2 named tokens (lorefile token list); the agent token above is the owner's, with full rights"), "{}", srv.text());
    let j = ask_quote(7810, AGENT, Some("support-agent"));
    assert_eq!(j["caller"], json!({ "name": "support-agent", "known_by": "said", "allowed": true }), "{}", j);
}

#[test]
fn a_token_is_a_guest() {
    let (_s, dir) = Scratch::copy("guest", "examples/supply-chain", "shop");
    let t = token_add(&dir, "open-webui", &[]);
    let _srv = serve(&dir, 7811, &[]);
    let (_, guest) = tool(7811, &t, "spaces", json!({}));
    let guest: Json = serde_json::from_str(&guest[0]).unwrap();
    assert!(guest.get("root").is_none() && guest["spaces"].as_array().unwrap().iter().all(|s| s.get("dir").is_none()), "{}", guest);
    assert!(!guest.to_string().contains(dir.to_str().unwrap()), "{}", guest);
    let (_, owner) = tool(7811, AGENT, "spaces", json!({}));
    assert!(owner[0].contains("\"root\""), "the owner is told the folders: {:?}", owner);
}

#[test]
fn no_auth_uses_no_named_token() {
    let (_s, dir) = Scratch::copy("no-auth", "examples/supply-chain", "shop");
    token_add(&dir, "open-webui", &[]);
    let srv = serve(&dir, 7812, &["--no-auth"]);
    assert!(srv.text().contains("Tokens  1 named token is not used: with --no-auth every caller is the owner"), "{}", srv.text());
    assert_eq!(http(7812, "GET", "/api/tokens", &[], "").json()["used"], false);
}

#[test]
fn a_named_token_works_on_one_space_address() {
    let s = Scratch::new("one-space");
    copy_dir(&root().join("examples/supply-chain"), &s.0.join("shop"));
    copy_dir(&root().join("examples/supply-chain"), &s.0.join("books"));
    let t = token_add(&s.0, "open-webui", &[]);
    let srv = serve(&s.0, 7813, &[]);
    let r = rpc_at(srv.port, "/s/books/mcp", &t, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.json()["result"]["instructions"].as_str().unwrap().contains("one ontology space, 'books'"), "{}", r.body);
    let r = rpc_at(srv.port, "/s/books/mcp", &t, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let names: Vec<String> = r.json()["result"]["tools"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect();
    assert!(!names.contains(&"spaces".to_string()), "{:?}", names);
    assert_eq!(rpc_at(srv.port, "/s/nowhere/mcp", &t, &json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" })).status, 404);
}

// ---------------------------------------------------------------------------
// A named token's own set of tools (#40, part 2)
// ---------------------------------------------------------------------------

#[test]
fn a_tokens_own_set_wins_over_the_servers() {
    let (_s, dir) = Scratch::copy("own-set", "examples/supply-chain", "shop");
    let small = token_add(&dir, "small-model", &["--tools", "core"]);
    let plain = token_add(&dir, "script", &[]);
    let srv = serve(&dir, 7814, &[]);
    assert_eq!(tools_list(7814, &small), ["summary", "where_is", "constraints_for", "validate"], "core, less propose_patch for a read token");
    let (err, texts) = tool(7814, &small, "search", json!({ "query": "supplier" }));
    assert!(err, "{:?}", texts);
    assert_eq!(texts, ["`search` is not offered here: this token was made with --tools core. It offers: summary, where_is, constraints_for, validate."]);
    let every = tools_list(7814, AGENT);
    // a build without DuckDB offers no `query` or `tables` (0.4.21)
    assert!(every.len() >= if cfg!(feature = "duckdb") { 18 } else { 16 }, "{:?}", every);
    assert_eq!(every.iter().any(|t| t == "query" || t == "tables"), cfg!(feature = "duckdb"), "{:?}", every);
    assert_eq!(tools_list(7814, &plain), every.iter().filter(|t| !PROPOSE_TOOLS.contains(&t.as_str())).cloned().collect::<Vec<_>>(), "a token with no set takes the server's");
    drop(srv);
    // the server offers core; a token made with --tools all gets every tool
    let wide = token_add(&dir, "nightly", &["--level", "propose", "--tools", "all"]);
    let _srv = serve(&dir, 7814, &["--tools", "core"]);
    assert_eq!(tools_list(7814, &wide), every, "its own set wins");
    assert_eq!(tools_list(7814, AGENT), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    assert_eq!(tools_list(7814, &plain), ["summary", "where_is", "constraints_for", "validate"]);
}

#[test]
fn a_stored_set_that_no_longer_reads_turns_its_token_off() {
    let (_s, dir) = Scratch::copy("bad-set", "examples/supply-chain", "shop");
    let small = token_add(&dir, "small-model", &["--tools", "summary,validate"]);
    let other = token_add(&dir, "script", &[]);
    let file = dir.join(".lorefile/tokens.json");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"tools\": \"summary,validate\""), "{}", text);
    fs::write(&file, text.replace("\"tools\": \"summary,validate\"", "\"tools\": \"sumary\"")).unwrap();
    let srv = serve(&dir, 7815, &[]);
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(rpc_at(7815, "/mcp", &small, &ping).status, 401, "never widened to every tool");
    assert_eq!(rpc_at(7815, "/mcp", &other, &ping).status, 200);
    assert_eq!(rpc_at(7815, "/mcp", AGENT, &ping).status, 200);
    assert!(srv.text().contains("the token small-model is off"), "{}", srv.text());
}

/// #61: a session opened with token `t` has its notification stream closed and its next POST refused
/// once `lorefile token revoke t` runs from another process; an unrelated token's session and stream
/// go on; and the page's Revoke closes a stream at once.
#[test]
fn a_revoke_closes_the_tokens_stream_and_no_other() {
    let (_s, dir) = Scratch::copy("stream-revoke", "examples/supply-chain", "shop");
    let t = token_add(&dir, "open-webui", &[]);
    let u = token_add(&dir, "lm-studio", &[]);
    let _srv = serve(&dir, 7816, &[]);
    let init = |bearer: &str| {
        let r = rpc_at(7816, "/mcp", bearer, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
        assert_eq!(r.status, 200, "{}", r.body);
        r.header("Mcp-Session-Id").expect("a named token gets a session")
    };
    let stream = |bearer: &str, sid: &str| {
        let auth = format!("Bearer {}", bearer);
        let st = sse::open(([127, 0, 0, 1], 7816).into(), "/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", sid)]);
        assert_eq!(st.status, 200, "{}", st.body);
        st
    };
    let ping_in = |bearer: &str, sid: &str| {
        let auth = format!("Bearer {}", bearer);
        http(7816, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Mcp-Session-Id", sid)], &json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }).to_string()).status
    };
    let (st_sid, su_sid) = (init(&t), init(&u));
    let (mut st, mut su) = (stream(&t, &st_sid), stream(&u, &su_sid));
    let out = bin().args(["token", "revoke", "open-webui", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(st.ends_within(Duration::from_secs(5)), "the revoked token's stream closes");
    assert_eq!(ping_in(&t, &st_sid), 401, "and its next POST is refused");
    assert!(!su.ends_within(Duration::from_secs(1)), "an unrelated token's stream goes on");
    assert_eq!(ping_in(&u, &su_sid), 200);
    // the page's Revoke closes the other at once
    let cookie = page_cookie(7816);
    let r = http(7816, "POST", "/api/tokens/lm-studio/revoke", &[("Cookie", &cookie), ("X-Lorefile", "write"), ("Content-Type", "application/json")], "{}");
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(su.ends_within(Duration::from_secs(5)));
    assert_eq!(ping_in(&u, &su_sid), 401);
}

/// The parts of `MCP` a session-bound HTTP test needs: start a session, ask in it, open its stream.
struct Mcp {
    port: u16,
}
impl Mcp {
    fn init(&self, bearer: &str) -> String {
        let r = rpc_at(self.port, "/mcp", bearer, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
        assert_eq!(r.status, 200, "{}", r.body);
        r.header("Mcp-Session-Id").expect("every caller gets a session")
    }
    fn post_in(&self, bearer: &str, sid: &str, msg: Json) -> Resp {
        let auth = format!("Bearer {}", bearer);
        http(self.port, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream"), ("Mcp-Session-Id", sid)], &msg.to_string())
    }
    fn ping_in(&self, bearer: &str, sid: &str) -> u16 {
        self.post_in(bearer, sid, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).status
    }
    /// `summary` in the session: the text of each part (a second part is the changed-files note).
    fn summary_in(&self, bearer: &str, sid: &str) -> Vec<String> {
        let r = self.post_in(bearer, sid, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "summary", "arguments": {} } }));
        assert_eq!(r.status, 200, "{}", r.body);
        let j = r.json();
        j["result"]["content"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect()
    }
    fn stream(&self, bearer: &str, sid: &str) -> sse::Stream {
        let auth = format!("Bearer {}", bearer);
        sse::open(([127, 0, 0, 1], self.port).into(), "/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", sid)])
    }
}

const STREAMS_FULL_EACH: &str = "this token or connection already holds 4 notification streams; close one, or ask without a stream: every answer carries a note when files changed";
const NOTE_START: &str = "Note: this space's files changed on disk since your last call";
const LIST_CHANGED: &str = "notifications/resources/list_changed";

#[test]
fn one_token_cannot_take_every_stream_or_push_out_another_callers_session() {
    let (_s, dir) = Scratch::copy("stream-share", "examples/supply-chain", "shop");
    let ro = token_add(&dir, "open-webui", &[]);
    let other = token_add(&dir, "lm-studio", &[]);
    let _srv = serve(&dir, 7817, &[]);
    let m = Mcp { port: 7817 };
    let (owner, mine, theirs) = (m.init(AGENT), m.init(&ro), m.init(&other));
    // a read-only token holds 4 streams, not all 32
    let mut held: Vec<sse::Stream> = (0..4).map(|_| m.stream(&ro, &mine)).collect();
    assert!(held.iter().all(|s| s.status == 200), "{:?}", held.iter().map(|s| (s.status, s.body.clone())).collect::<Vec<_>>());
    let fifth = m.stream(&ro, &mine);
    assert_eq!(fifth.status, 503);
    assert!(fifth.body.contains(STREAMS_FULL_EACH), "{}", fifth.body);
    // and the owner's agent and another token still get theirs
    let owners = m.stream(AGENT, &owner);
    assert_eq!(owners.status, 200, "{}", owners.body);
    let others = m.stream(&other, &theirs);
    assert_eq!(others.status, 200, "{}", others.body);
    // a stream that ends makes room for that token again (it is freed at its next keep-alive write)
    drop(held.pop());
    let deadline = Instant::now() + Duration::from_secs(5);
    let again = loop {
        let s = m.stream(&ro, &mine);
        if s.status == 200 || Instant::now() > deadline {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(again.status, 200, "{}", again.body);
    drop((held, again));

    // 200 more `initialize` calls from the same token: past its 200 its own oldest session goes,
    // never the owner's or another token's, though both are older than it. These three never had a
    // stream: a stream counts as use, and a closed one does until the server's next write to it
    // fails, so a session that had one may not be the oldest
    let (owner, theirs, oldest) = (m.init(AGENT), m.init(&other), m.init(&ro));
    let mut newest = String::new();
    for _ in 0..200 {
        newest = m.init(&ro);
    }
    assert_eq!(m.ping_in(&ro, &oldest), 404, "the token's own oldest session is the one that went");
    assert_eq!(m.ping_in(&ro, &newest), 200);
    assert_eq!(m.ping_in(AGENT, &owner), 200, "the owner's session is untouched");
    assert_eq!(m.ping_in(&other, &theirs), 200, "and so is another token's");
}

#[test]
fn a_change_only_under_private_tells_no_caller_without_private() {
    let (_s, dir) = Scratch::copy("stream-private", "tests/fixtures/private", "consultant");
    let shut = token_add(&dir, "open-webui", &[]);
    let open = token_add(&dir, "owner-script", &["--private"]);
    let _srv = serve(&dir, 7818, &[]);
    let m = Mcp { port: 7818 };
    let (s_sid, o_sid) = (m.init(&shut), m.init(&open));
    assert_eq!(m.summary_in(&shut, &s_sid).len(), 1);
    assert_eq!(m.summary_in(&open, &o_sid).len(), 1);
    let (mut s_stream, mut o_stream) = (m.stream(&shut, &s_sid), m.stream(&open, &o_sid));
    assert_eq!((s_stream.status, o_stream.status), (200, 200));
    let append = |file: &str| {
        let path = dir.join(file);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text + "\n# edited outside, by hand\n").unwrap();
    };

    // only a private file changes: the caller who may read private definitions hears of it
    append("private/glossary.yaml");
    let got = m.summary_in(&open, &o_sid);
    assert!(got.len() == 2 && got[1].starts_with(NOTE_START), "{:?}", got);
    assert!(o_stream.until(LIST_CHANGED, Duration::from_secs(5)).is_ok(), "the private caller's stream says list_changed");
    // the one who may not hears nothing: no event over many ticks (200 ms here), no note
    let events = s_stream.events(Duration::from_millis(1500));
    assert!(!events.iter().any(|e| e.contains(LIST_CHANGED)), "{:?}", events);
    assert_eq!(m.summary_in(&shut, &s_sid).len(), 1, "no note for a change only under private/");

    // a shown file changes: both hear of it
    append("glossary.yaml");
    let got = m.summary_in(&shut, &s_sid);
    assert!(got.len() == 2 && got[1].starts_with(NOTE_START), "{:?}", got);
    assert!(s_stream.until(LIST_CHANGED, Duration::from_secs(5)).is_ok(), "and its stream says list_changed");
    let got = m.summary_in(&open, &o_sid);
    assert!(got.len() == 2 && got[1].starts_with(NOTE_START), "{:?}", got);
}

// ---------------------------------------------------------------------------
// A token reaches only the spaces it names (#78). Sam runs one server with five client spaces.
// ---------------------------------------------------------------------------

/// Sam's folder: five client spaces, each with one entity (made up).
fn five_spaces(dir: &Path) {
    for (id, entity) in [("acme-blog", "Post"), ("acme-shop", "Order"), ("bolt-gym", "Member"), ("cedar-cafe", "Booking"), ("dune-books", "Book")] {
        let d = dir.join(id);
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        let key = entity.to_lowercase();
        fs::write(d.join("types/thing.yaml"), format!("entity: {}\ndescription: One {} of this client.\nproperties:\n  {}_id: {{ type: string, key: true, description: The id. }}\n", entity, key, key)).unwrap();
    }
}

fn term_for(term: &str, means: &str, space: Option<&str>) -> Json {
    let mut j = json!({ "op": "add_term", "term": term, "means": means, "description": "What the client says.", "reason": "The client says it." });
    if let Some(s) = space {
        j["space"] = json!(s);
    }
    j
}

/// `tools/list` on `path`: each tool's name and the spaces its `space` argument names, if it has one.
fn space_enums(port: u16, path: &str, bearer: &str) -> Vec<(String, Option<Vec<String>>)> {
    let r = rpc_at(port, path, bearer, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["result"]["tools"].as_array().unwrap().iter().map(|t| (t["name"].as_str().unwrap().to_string(), t["inputSchema"]["properties"]["space"]["description"].as_str().map(|d| d.split("one of ").nth(1).and_then(|r| r.split(". ").next()).unwrap_or("").trim_end_matches('.').split(", ").map(str::to_string).collect()))).collect()
}

#[test]
fn a_token_with_one_space_sees_that_space_and_404_on_the_other_four() {
    let s = Scratch::new("spaces-one");
    five_spaces(&s.0);
    let nightly = token_add(&s.0, "nightly", &["--level", "propose", "--space", "acme-shop"]);
    let _srv = serve(&s.0, 7826, &[]);
    // as a server of one space: no `spaces` tool, no `space` argument
    let tools = space_enums(7826, "/mcp", &nightly);
    assert!(!tools.iter().any(|(n, _)| n == "spaces") && tools.iter().all(|(_, e)| e.is_none()), "{:?}", tools);
    let (err, text) = tool(7826, &nightly, "describe", json!({ "name": "Order" }));
    assert!(!err, "{:?}", text);
    // the other four, by address or by name: the sentence a guest gets for a space that isn't there
    for other in ["acme-blog", "bolt-gym", "cedar-cafe", "dune-books", "nowhere"] {
        let r = rpc_at(7826, &format!("/s/{}/mcp", other), &nightly, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        assert_eq!((r.status, r.json()), (404, json!({ "error": format!("no space named '{}'", other) })), "{}", other);
        let (err, text) = tool(7826, &nightly, "summary", json!({ "space": other }));
        assert!(err && text[0] == format!("no space named '{}'", other), "{}: {:?}", other, text);
    }
    assert_eq!(rpc_at(7826, "/s/acme-shop/mcp", &nightly, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).status, 200);
    // it suggests in its space, and nothing reaches another
    let (err, text) = tool(7826, &nightly, "propose_patch", term_for("basket", "Order", None));
    assert!(!err, "{:?}", text);
    let (err, text) = tool(7826, &nightly, "propose_patch", term_for("article", "Post", Some("acme-blog")));
    assert!(err && text[0] == "no space named 'acme-blog'", "{:?}", text);
    assert_eq!((proposals_of(&s.0.join("acme-shop")).len(), proposals_of(&s.0.join("acme-blog")).len()), (1, 0));
    // the agent token stays the owner of every space (decision 1)
    let owner = space_enums(7826, "/mcp", AGENT);
    assert_eq!(owner.iter().find(|(n, _)| n == "summary").unwrap().1.as_ref().unwrap(), &["acme-blog", "acme-shop", "bolt-gym", "cedar-cafe", "dune-books"]);
}

#[test]
fn a_token_with_two_spaces_lists_two_and_the_file_says_version_2() {
    let s = Scratch::new("spaces-two");
    five_spaces(&s.0);
    // no list: every space, and the file stays version 1
    let plain = token_add(&s.0, "plain", &["--level", "read"]);
    let file = || serde_json::from_str::<Json>(&fs::read_to_string(s.0.join(".lorefile/tokens.json")).unwrap()).unwrap();
    assert_eq!(file()["version"], 1);
    // a list: the file is written as version 2, which an older Lorefile refuses whole (decision 5)
    let reports = token_add(&s.0, "reports", &["--level", "read", "--space", "acme-shop", "--space", "acme-blog"]);
    let f = file();
    assert_eq!(f["version"], 2);
    let row = |name: &str, f: &Json| f["tokens"].as_array().unwrap().iter().find(|t| t["name"] == name).cloned().unwrap();
    assert_eq!((row("reports", &f)["spaces"].clone(), row("plain", &f).get("spaces").cloned()), (json!(["acme-shop", "acme-blog"]), None));
    // a space the folder doesn't hold is refused with the registry's sentence; nothing is made
    let out = bin().args(["token", "add", "typo", "--space", "acme-shpo", "--dir"]).arg(&s.0).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no space named 'acme-shpo'. Spaces here: acme-blog, acme-shop, bolt-gym, cedar-cafe, dune-books"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(row_missing(&file(), "typo"));
    let _srv = serve(&s.0, 7827, &[]);
    // `spaces` and every `space` enum hold its two, in the server's order
    let tools = space_enums(7827, "/mcp", &reports);
    assert!(tools.iter().any(|(n, _)| n == "spaces"), "{:?}", tools);
    assert!(tools.iter().filter(|(n, _)| n != "spaces").all(|(_, e)| e.as_deref() == Some(&["acme-blog".to_string(), "acme-shop".to_string()][..])), "{:?}", tools);
    let (err, text) = tool(7827, &reports, "spaces", json!({}));
    assert!(!err, "{:?}", text);
    let ids: Vec<String> = serde_json::from_str::<Json>(&text[0]).unwrap()["spaces"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, ["acme-blog", "acme-shop"]);
    assert_eq!(rpc_at(7827, "/s/bolt-gym/mcp", &reports, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).status, 404);
    // with two, a call names one; the plain token still reaches all five
    let (err, text) = tool(7827, &reports, "summary", json!({}));
    assert!(err && text[0].starts_with("say which space you mean (space: \"acme-blog\"). Spaces here: acme-blog, acme-shop"), "{:?}", text);
    assert_eq!(space_enums(7827, "/mcp", &plain).iter().find(|(n, _)| n == "summary").unwrap().1.as_ref().unwrap().len(), 5);
    // the page's list says each token's spaces
    let cookie = page_cookie(7827);
    let r = http(7827, "GET", "/api/tokens", &[("Cookie", &cookie)], "");
    let j = r.json();
    assert_eq!(j["tokens"].as_array().unwrap().iter().find(|t| t["name"] == "reports").unwrap()["spaces"], json!(["acme-shop", "acme-blog"]), "{}", r.body);
    // a space removed later: the token keeps the others, and the list marks it (decision 3)
    fs::remove_dir_all(s.0.join("acme-blog")).unwrap();
    let (err, text) = tool(7827, &reports, "summary", json!({ "space": "acme-shop" }));
    assert!(!err, "{:?}", text);
    let out = bin().args(["token", "list", "--json", "--dir"]).arg(&s.0).output().unwrap();
    let listed: Json = serde_json::from_slice(&out.stdout).unwrap();
    let r = listed["tokens"].as_array().unwrap().iter().find(|t| t["name"] == "reports").cloned().unwrap();
    assert_eq!((r["spaces"].clone(), r["gone"].clone()), (json!(["acme-shop", "acme-blog"]), json!(["acme-blog"])), "{}", listed);
    let out = bin().args(["token", "list", "--dir"]).arg(&s.0).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("acme-shop, acme-blog (gone)"), "{}", String::from_utf8_lossy(&out.stdout));
}

fn row_missing(file: &Json, name: &str) -> bool {
    !file["tokens"].as_array().unwrap().iter().any(|t| t["name"] == name)
}

/// The global `-s`/`--space` names the space other commands work on; before `token add` it is
/// refused, never read as the token's list (0.4.5 review, engineer 4). After `token add`, `--space`
/// is the token's own.
#[test]
fn the_global_space_flag_never_limits_a_token() {
    let s = Scratch::new("global-space");
    five_spaces(&s.0);
    let dir = s.0.to_str().unwrap();
    let sentence = "-s/--space before `token add` names the space other commands work on, and does not limit a token. Use --space after it for the spaces a token reaches: lorefile token add <name> --space <id>";
    for args in [vec!["-s", "acme-shop", "token", "add", "g1"], vec!["--space", "acme-shop", "token", "add", "g1"], vec!["--space=acme-shop", "token", "add", "g1"], vec!["token", "-s", "acme-shop", "add", "g1"], vec!["-s", "acme-shop", "token", "add", "g1", "--space", "acme-blog"]] {
        let out = bin().args(["--dir", dir]).args(&args).output().unwrap();
        assert!(!out.status.success(), "{:?} made a token", args);
        assert!(String::from_utf8_lossy(&out.stderr).contains(sentence), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    }
    assert!(!s.0.join(".lorefile/tokens.json").exists(), "nothing was made");
    // after `token add`, `--space` is the token's; the global flag still works for other commands
    token_add(&s.0, "g2", &["--space", "acme-shop"]);
    let out = bin().args(["--dir", dir, "-s", "acme-shop", "token", "list", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = bin().args(["--dir", dir, "-s", "acme-shop", "describe", "Order", "--no-examples"]).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Order"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// A token whose spaces are all gone is told so plainly, at `initialize` and for a call, never that
/// the server holds shipped examples it can't reach (0.4.5 review, engineer 5).
#[test]
fn a_token_whose_spaces_are_gone_is_told_it_reaches_none() {
    let s = Scratch::new("spaces-gone");
    five_spaces(&s.0);
    let lonely = token_add(&s.0, "lonely", &["--level", "read", "--space", "dune-books"]);
    fs::remove_dir_all(s.0.join("dune-books")).unwrap();
    let _srv = serve(&s.0, 7828, &[]);
    let sentence = "This connection reaches no space this server holds now: the spaces it was made for are gone. A person makes it again for the spaces it should reach.";
    let init = rpc(7828, &lonely, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "t", "version": "1" }, "capabilities": {} } }));
    let text = init["result"]["instructions"].as_str().unwrap();
    assert!(text.starts_with(sentence) && !text.contains("shipped examples"), "{}", text);
    let (err, said) = tool(7828, &lonely, "summary", json!({}));
    assert!(err && said[0] == sentence, "{:?}", said);
}
