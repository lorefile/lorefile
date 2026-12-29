//! MCP over Streamable HTTP, end to end: the real binary serving `POST /mcp`
//! with a bearer token. The same conversation `tests/mcp_loop.rs` has over
//! stdio (initialize, tools/list, summary, a propose_patch queued in words),
//! the same answers to `initialize` and `tools/list` as stdio gives, writes
//! under `--allow-edit`, `space`, batches and notifications, and no token, no MCP. Sessions and
//! the notification stream (#61): every caller's `initialize` starts a session bound to it, and
//! `GET /mcp` with `Accept: text/event-stream` says `notifications/resources/list_changed` after a
//! request finds the files changed.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/sse.rs"]
mod sse;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const TOKEN: &str = "mcp-test-token-0123456789abcdef";
/// The agent token (0.3.6): what MCP clients send; the login token is the page's.
const AGENT: &str = "mcp-test-agent-token-0123456789abcdef";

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

fn scratch_copy(example: &str, port: u16) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-http-{}-{}-{}", example, port, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example), &dir);
    dir
}

struct Server { child: Child, port: u16, dir: PathBuf }
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn start(dir: PathBuf, port: u16, extra: &[&str]) -> Server {
    start_env(dir, port, extra, &[])
}

fn start_env(dir: PathBuf, port: u16, extra: &[&str], env: &[(&str, &str)]) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--token", TOKEN, "--agent-token", AGENT])
        .args(extra)
        .envs(env.iter().copied())
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server { child, port, dir }
}

/// One raw HTTP/1.1 request; returns (status, headers in lower case, body).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let (status, head, body) = http_as_sent(port, method, path, headers, body);
    (status, head.to_lowercase(), body)
}

/// The same, with the headers as sent (a session id is a token, and its case counts).
fn http_as_sent(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers { req.push_str(&format!("{}: {}\r\n", k, v)); }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    // bytes first: a chunk boundary can split a UTF-8 character, and read_to_string would then drop the whole reply
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    // a long answer (the tool list, over 32 KB) comes chunked, as HTTP/1.1 allows
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&bytes) } else { body.to_string() };
    (status, head.to_string(), body)
}

/// A person signing in on the page with the login token: the cookie the server sets, as sent (0.3.6:
/// a value derived from the token, never the token).
fn page_cookie(port: u16) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = serde_json::json!({ "token": TOKEN }).to_string();
    let req = format!("POST /api/login HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", port, body.len(), body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let line = raw.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap_or_else(|| panic!("no cookie: {}", raw));
    line.split_once(':').unwrap().1.trim().split(';').next().unwrap().to_string()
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

/// What an MCP client sends with every message.
fn client_headers(bearer: &str) -> [(&'static str, String); 3] {
    [("Authorization", bearer.to_string()), ("Content-Type", "application/json".into()), ("Accept", "application/json, text/event-stream".into())]
}

/// POST one JSON-RPC message (or a batch) to `path` with the token; returns (status, reply).
fn rpc_at(port: u16, path: &str, msg: &serde_json::Value) -> (u16, serde_json::Value) {
    let h = client_headers(&format!("Bearer {}", AGENT));
    let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, head, body) = http(port, "POST", path, &hs, &msg.to_string());
    if status == 200 {
        assert!(head.contains("content-type: application/json"), "a plain JSON reply, no event stream:\n{}", head);
    }
    let reply = if body.trim().is_empty() { serde_json::Value::Null } else { serde_json::from_str(&body).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, body)) };
    (status, reply)
}

fn rpc(port: u16, msg: serde_json::Value) -> serde_json::Value {
    let (status, reply) = rpc_at(port, "/mcp", &msg);
    assert_eq!(status, 200, "{}", reply);
    reply
}

fn text(reply: &serde_json::Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// The stdio server's replies to the same requests, to compare with.
fn stdio(dir: &Path, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests { writeln!(stdin, "{}", r).unwrap(); }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// tools/list over HTTP with the chat cards' `_meta.ui` set aside (0.4.20: declared over HTTP only, on the six
/// card tools), and the names that carried it.
fn without_cards(mut list: serde_json::Value) -> (serde_json::Value, Vec<String>) {
    let mut named = Vec::new();
    for t in list["tools"].as_array_mut().into_iter().flatten() {
        if t["_meta"]["ui"]["resourceUri"].as_str().is_some_and(|u| u.starts_with("ui://lorefile/card-")) {
            named.push(t["name"].as_str().unwrap_or("").to_string());
            if let Some(m) = t["_meta"].as_object_mut() {
                m.remove("ui");
            }
        }
    }
    (list, named)
}

#[test]
fn an_agent_over_http_reads_the_summary_and_its_saves_are_queued_in_words() {
    let srv = start(scratch_copy("ecommerce", 7110), 7110, &["--no-examples"]);
    let initialize = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}});
    let list = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let init = rpc(srv.port, initialize.clone());
    let tools_reply = rpc(srv.port, list.clone());
    // the client says it is ready: a notification, accepted with nothing to say
    let (status, reply) = rpc_at(srv.port, "/mcp", &serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    assert_eq!((status, reply), (202, serde_json::Value::Null));
    let summary = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"summary","arguments":{}}})));
    let saved = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_metric","metric":"trial_starts","description":"Trials on the SaaS line.","connection":"shop_bigquery","table":"analytics.ga4_events","filter":"event_name = 'trial_started'","measure":"count distinct user_pseudo_id","grain":"day","owner":"growth@lumenhome","reason":"The user said trials are the win for SaaS."}}})));
    let described = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"describe","arguments":{"name":"forecast_success"}}})));
    let refused = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_metric","metric":"bad","connection":"meta_ads"}}}));

    // the assertions tests/mcp_loop.rs makes over stdio
    assert_eq!(init["id"], 1);
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("offer to save it with `propose_patch`"), "the offer-to-save sentence is in the instructions");
    let tools: Vec<&str> = tools_reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(tools.contains(&"propose_patch") && tools.contains(&"validate") && tools.contains(&"where_is"), "{:?}", tools);
    assert!(summary.contains("## Metrics") && summary.contains("**success**"), "the summary names the success metric:\n{}", summary);
    assert!(summary.contains("## Functions") && summary.contains("forecast_success"), "and the forecasting function");
    assert!(saved.contains("queued for review"), "read-only server queues the save: {}", saved);
    assert!(saved.contains("\"summary\": \"added metric trial_starts"), "{}", saved);
    assert!(described.contains("mmm_run_budget_optimizer") && described.contains("\"kind\": \"function\""), "{}", described);
    assert!(refused["result"]["isError"].as_bool().unwrap_or(false), "an MCP source without a tool is refused");
    let proposals: Vec<PathBuf> = fs::read_dir(srv.dir.join(".lorefile/proposals")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(proposals.len(), 1, "exactly one proposal was queued");
    let p: serde_json::Value = serde_json::from_str(&fs::read_to_string(&proposals[0]).unwrap()).unwrap();
    assert_eq!(p["status"], "pending");
    assert_eq!(p["summary"], "added metric trial_starts (shop_bigquery.analytics.ga4_events)");
    assert_eq!(p["via"], "agent via MCP", "the same author as over stdio");

    // and stdio, on the same folder, answers initialize and tools/list identically, but for the
    // resources' list changes, which only an HTTP session's stream says (#61)
    let from_stdio = stdio(&srv.dir, &[initialize, list]);
    let mut over_http = init["result"].clone();
    assert_eq!(over_http["capabilities"]["resources"]["listChanged"], true, "{}", init);
    over_http["capabilities"]["resources"]["listChanged"] = serde_json::json!(false);
    assert_eq!(from_stdio[0]["result"], over_http, "initialize: same capabilities and instructions");
    let (http_tools, carded) = without_cards(tools_reply["result"].clone());
    let mut carded = carded;
    carded.sort();
    assert_eq!(carded, ["can_answer", "describe", "learn_schema", "needs_you", "propose_bundle", "propose_change", "propose_patch", "summary"], "the eight card tools, over HTTP only");
    assert!(!from_stdio[1]["result"].to_string().contains("resourceUri"), "no card over stdio");
    assert_eq!(from_stdio[1]["result"], http_tools, "tools/list: same tools");

    // a batch comes back as an array, one reply per request, none for the notification
    let (status, batch) = rpc_at(srv.port, "/mcp", &serde_json::json!([
        {"jsonrpc":"2.0","method":"notifications/initialized"},
        {"jsonrpc":"2.0","id":"a","method":"ping"},
        {"jsonrpc":"2.0","id":"b","method":"tools/call","params":{"name":"describe","arguments":{"name":"success"}}}
    ]));
    assert_eq!(status, 200, "{}", batch);
    let ids: Vec<&str> = batch.as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["a", "b"]);
    let (status, reply) = rpc_at(srv.port, "/mcp", &serde_json::json!({"jsonrpc":"2.0","id":7,"method":"no/such"}));
    assert_eq!(status, 200);
    assert_eq!(reply["error"]["code"], -32601, "{}", reply);
}

#[test]
fn without_the_token_there_is_no_mcp_and_the_transport_answers_by_the_rules() {
    let srv = start(scratch_copy("supply-chain", 7111), 7111, &["--no-examples"]);
    let ping = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"ping"}).to_string();
    let (status, head, body) = http(srv.port, "POST", "/mcp", &[("Content-Type", "application/json")], &ping);
    assert_eq!(status, 401, "{}", body);
    assert!(head.contains("www-authenticate: bearer"), "{}", head);
    let (status, _, _) = http(srv.port, "POST", "/mcp", &[("Content-Type", "application/json"), ("Authorization", "Bearer wrong")], &ping);
    assert_eq!(status, 401, "a wrong token is the same as none");
    let (status, _, _) = http(srv.port, "POST", "/mcp", &[("Content-Type", "application/json"), ("Cookie", &format!("lorefile-{}={}", srv.port, TOKEN))], &ping);
    assert_eq!(status, 401, "the page's cookie does not open MCP: clients send the header");
    // the login token is the page's password: refused here, saying which token agents use (0.3.6)
    let (status, _, body) = http(srv.port, "POST", "/mcp", &[("Content-Type", "application/json"), ("Authorization", &format!("Bearer {}", TOKEN))], &ping);
    assert_eq!(status, 401, "{}", body);
    assert!(body.contains("agent token") && body.contains("auth.toml") && !body.contains(TOKEN) && !body.contains(AGENT), "{}", body);

    let bearer = format!("Bearer {}", AGENT);
    let auth = ("Authorization", bearer.as_str());
    // a GET that does not ask for the stream (an old client's probe) reads where the stream is (#61)
    let (status, head, body) = http(srv.port, "GET", "/mcp", &[auth], "");
    assert_eq!(status, 405, "{}", body);
    assert!(head.contains("allow: get, post, delete"), "{}", head);
    assert!(body.contains("Accept: text/event-stream") && body.contains("Mcp-Session-Id"), "{}", body);
    assert_eq!(http(srv.port, "DELETE", "/mcp", &[auth], "").0, 204, "no session named: nothing to end");
    assert_eq!(http(srv.port, "POST", "/mcp", &[auth, ("Content-Type", "text/plain")], &ping).0, 415, "JSON only");
    assert_eq!(http(srv.port, "POST", "/mcp", &[auth, ("Content-Type", "application/json"), ("Origin", "https://evil.example")], &ping).0, 403, "the Origin is checked");
    let (status, _, body) = http(srv.port, "POST", "/mcp", &[auth, ("Content-Type", "application/json")], "{not json");
    assert_eq!(status, 400);
    assert!(body.contains("-32700"), "a JSON-RPC parse error: {}", body);
    // /mcp takes up to 12 MB, room for a 5 MB propose_bundle once JSON has escaped it; past that, refused
    let big = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{{\"x\":\"{}\"}}}}", "x".repeat(13 * 1024 * 1024));
    assert_eq!(http(srv.port, "POST", "/mcp", &[auth, ("Content-Type", "application/json")], &big).0, 413, "the 12 MB cap holds here too");
}

#[test]
fn edit_mode_and_spaces_work_over_http_as_they_do_over_stdio() {
    // --allow-edit: a proposal is written and the next call sees it
    let srv = start(scratch_copy("supply-chain", 7112), 7112, &["--no-examples", "--allow-edit"]);
    let saved = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_term","term":"seller","means":"Supplier","reason":"Finance says seller."}}})));
    assert!(saved.contains("written to glossary.yaml"), "{}", saved);
    assert!(fs::read_to_string(srv.dir.join("glossary.yaml")).unwrap().contains("- term: seller"));
    let described = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe","arguments":{"name":"seller"}}})));
    assert!(described.contains("Supplier"), "the server reloaded and resolves the new word: {}", described);
    drop(srv);

    // with the shipped examples: `space` picks one, and a shipped one takes no proposals
    let srv = start(scratch_copy("supply-chain", 7113), 7113, &["--allow-edit"]);
    let tools = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"spaces"), "{:?}", names);
    let summary = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{"space":"@ecommerce"}}})));
    assert!(summary.contains("**success**"), "the ecommerce example's summary: {}", summary);
    let refused = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"propose_patch","arguments":{"space":"@ecommerce","op":"add_term","term":"x","means":"Order"}}}));
    assert!(refused["result"]["isError"].as_bool().unwrap_or(false) && text(&refused).contains("read-only"), "{}", refused);
    // /s/<id>/mcp serves that one space, like `lorefile mcp --space <id>`
    let (status, one) = rpc_at(srv.port, "/s/%40ecommerce/mcp", &serde_json::json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}));
    assert_eq!(status, 200, "{}", one);
    let names: Vec<&str> = one["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(!names.contains(&"spaces"), "one space, no `spaces` tool: {:?}", names);
    let (status, _) = rpc_at(srv.port, "/s/nowhere/mcp", &serde_json::json!({"jsonrpc":"2.0","id":5,"method":"ping"}));
    assert_eq!(status, 404);
}

#[test]
fn over_http_trust_yaml_is_refused_and_an_agents_save_is_proposed() {
    let srv = start(scratch_copy("supply-chain", 7114), 7114, &["--no-examples", "--allow-edit"]);
    let refused = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_change","arguments":{"file":"trust.yaml","content":"trust: {}\n"}}}));
    assert!(refused["result"]["isError"].as_bool().unwrap_or(false) && text(&refused).contains("trust.yaml is written by Lorefile"), "{}", refused);
    assert!(!srv.dir.join(".lorefile/proposals").exists() || fs::read_dir(srv.dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing queued");
    let saved = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_term","term":"seller","means":"Supplier"}}})));
    assert!(saved.contains("Grade: proposed"), "{}", saved);
    assert!(fs::read_to_string(srv.dir.join("trust.yaml")).unwrap().contains("seller: { grade: proposed, by: \"agent via MCP\""));
    let described = text(&rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"describe","arguments":{"name":"seller"}}})));
    let d: serde_json::Value = serde_json::from_str(&described).unwrap();
    assert_eq!(d["word"]["trust"]["grade"], "proposed", "{}", described);
}

#[test]
fn server_discover_is_method_not_found_and_every_tool_says_whether_it_only_reads() {
    let srv = start(scratch_copy("ecommerce", 7115), 7115, &["--no-examples"]);
    // openai-mcp sends server/discover first: a JSON-RPC error in a 200, never a 401 or 404
    let (status, reply) = rpc_at(srv.port, "/mcp", &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"server/discover"}));
    assert_eq!(status, 200, "{}", reply);
    assert_eq!(reply["error"]["code"], -32601, "{}", reply);
    assert_eq!(reply["error"]["message"], "method not found: server/discover");
    // as a notification (no id) it is accepted with nothing to say
    let h = client_headers(&format!("Bearer {}", AGENT));
    let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, _, body) = http(srv.port, "POST", "/mcp", &hs, &serde_json::json!({"jsonrpc":"2.0","method":"server/discover"}).to_string());
    assert_eq!((status, body.as_str()), (202, ""));

    // tools/list: every tool carries annotations; reads say read-only, the writes do not
    let list = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let over_http = rpc(srv.port, list.clone());
    let over_stdio = stdio(&srv.dir, &[list]).remove(0);
    for reply in [&over_http, &over_stdio] {
        let tools = reply["result"]["tools"].as_array().unwrap();
        let reads = ["search", "list", "describe", "neighbors", "path", "constraints_for", "validate", "where_is", "instances", "summary", "query", "tables", "match_file", "needs_you", "can_answer", "releases", "list_templates"];
        for t in tools {
            let name = t["name"].as_str().unwrap();
            let a = &t["annotations"];
            assert!(a.is_object(), "{} has annotations", name);
            assert_eq!(a["openWorldHint"], false, "{} reaches nothing outside", name);
            if reads.contains(&name) {
                assert_eq!(a["readOnlyHint"], true, "{} only reads", name);
            } else {
                assert_eq!(a["readOnlyHint"], false, "{} is a write", name);
            }
        }
        let by_name = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("{} listed", n))["annotations"].clone();
        assert_eq!(by_name("propose_patch"), serde_json::json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}));
        assert_eq!(by_name("learn_file"), serde_json::json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}));
        assert_eq!(by_name("propose_change"), serde_json::json!({"readOnlyHint": false, "openWorldHint": false}), "keeps the default destructiveHint: it can replace a whole file");
        assert_eq!(by_name("match_file")["readOnlyHint"], true);
    }
    // the same list either way, but for the card HTTP declares on eight tools (stdio has no host to draw it)
    let (http_tools, mut carded) = without_cards(over_http["result"].clone());
    carded.sort();
    assert_eq!(carded, ["can_answer", "describe", "learn_schema", "needs_you", "propose_bundle", "propose_change", "propose_patch", "summary"], "the eight card tools, over HTTP only");
    assert_eq!(http_tools, over_stdio["result"], "the same list either way");
}

/// A blank space like Branda's, and what an agent sends for one of the promo-sales fixtures.
fn blank_branda(port: u16) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-http-branda-{}-{}", port, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: branda\nformat: 5\nareas:\n  - name: Core\n    entities: []\n").unwrap();
    fs::write(dir.join("glossary.yaml"), "terms: []\n").unwrap();
    dir
}

fn promo_args(file: &str, file_name: &str) -> serde_json::Value {
    let mut rdr = csv::Reader::from_path(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/learn").join(file)).unwrap();
    let headers: Vec<String> = rdr.headers().unwrap().iter().map(|s| s.to_string()).collect();
    let rows: Vec<Vec<String>> = rdr.records().map(|r| r.unwrap().iter().map(|s| s.to_string()).collect()).collect();
    let columns: Vec<serde_json::Value> = headers.iter().enumerate().map(|(i, h)| serde_json::json!({ "name": h, "examples": rows.iter().take(5).map(|r| r[i].clone()).collect::<Vec<_>>() })).collect();
    serde_json::json!({ "file_name": file_name, "row_count": rows.len(), "columns": columns })
}

#[test]
fn learned_over_stdio_accepted_on_the_page_and_read_over_stdio_next_month() {
    let dir = blank_branda(7116);
    let call = |id: u64, name: &str, args: serde_json::Value| serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}});
    let mut learn = promo_args("promo_sales_2026-11.csv", "promo_sales.csv");
    learn["answers"] = serde_json::json!({ "success": { "column": "revenue" }, "exclude": [{ "column": "refunded", "equals": true }], "exclude_words": "Refunded lines never count." });
    let r = stdio(&dir, &[call(1, "match_file", promo_args("promo_sales_2026-11.csv", "promo_sales.csv")), call(2, "learn_file", learn)]);
    let saved: serde_json::Value = serde_json::from_str(&text(&r[1])).unwrap();
    assert!(text(&r[0]).contains("\"match\": \"new\""), "{}", text(&r[0]));
    let id = saved["queued"].as_str().unwrap_or_else(|| panic!("queued: {}", saved)).to_string();
    assert!(saved.get("accept_at").is_none(), "over stdio the server does not know the page's address");

    // the page, with edits allowed: Accept
    let srv = start(dir.clone(), 7116, &["--no-examples", "--allow-edit"]);
    // a person accepts on the page, signed in with its cookie: the agents' bearer token never accepts (0.3.6)
    let cookie = page_cookie(srv.port);
    let (status, _, body) = http(srv.port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &serde_json::json!({ "id": id, "by": "Vinay" }).to_string());
    assert_eq!(status, 200, "{}", body);
    assert!(body.contains("\"written\":true"), "{}", body);
    // MCP over HTTP from this machine gets a link to the page
    let mut again = promo_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv");
    again["answers"] = serde_json::json!({});
    let over_http: serde_json::Value = serde_json::from_str(&text(&rpc(srv.port, call(3, "learn_file", again)))).unwrap();
    assert_eq!(over_http["saved"], false, "December is the same file: nothing to save: {}", over_http);

    // next month, over stdio (the server keeps running; dropping it removes the folder): where the rows are, and December read the same way
    let r = stdio(&dir, &[call(4, "where_is", serde_json::json!({ "type": "PromoSale" })), call(5, "match_file", promo_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv"))]);
    assert!(text(&r[0]).contains("arrive as a file a person gives you"), "{}", text(&r[0]));
    let dec: serde_json::Value = serde_json::from_str(&text(&r[1])).unwrap();
    assert_eq!(dec["match"], "same");
    assert_eq!(dec["read_it"][0]["filter"], "refunded = false");
    assert_eq!(dec["read_it"][0]["trust"]["grade"], "accepted");
    assert_eq!(dec["read_it"][0]["trust"]["by"], "Vinay via page");
    drop(srv);
}

// ---------------------------------------------------------------------------
// A small tool set (#40): `lorefile serve --tools`. Ports 7117 and 7118.
// ---------------------------------------------------------------------------

/// `lorefile mcp --tools <set>` on `dir`: one reply per request.
fn stdio_with(dir: &Path, extra: &[&str], requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"])
        .args(extra)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests { writeln!(stdin, "{}", r).unwrap(); }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn serve_tools_core_is_what_every_caller_gets() {
    let srv = start(scratch_copy("ecommerce", 7117), 7117, &["--no-examples", "--tools", "core"]);
    let init = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}});
    let list = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let mut over_http = (rpc(srv.port, init.clone())["result"].clone(), rpc(srv.port, list.clone())["result"].clone());
    let over_stdio = stdio_with(&srv.dir, &["--tools", "core"], &[init, list]);
    // but for the resources' list changes, which only an HTTP session's stream says (#61)
    assert_eq!(over_http.0["capabilities"]["resources"]["listChanged"], true);
    over_http.0["capabilities"]["resources"]["listChanged"] = serde_json::json!(false);
    assert_eq!(over_http.0, over_stdio[0]["result"], "initialize: the same over HTTP and stdio");
    let (http_tools, _) = without_cards(over_http.1.clone());
    assert_eq!(http_tools, over_stdio[1]["result"], "tools/list: the same over HTTP and stdio, but for the cards");
    let names: Vec<&str> = over_http.1["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    // refused over HTTP too, before it runs
    let r = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"query","arguments":{"sql":"select 1"}}}));
    assert_eq!(r["result"]["isError"], true);
    assert!(text(&r).starts_with("`query` is not offered here: this server was started with --tools core."), "{}", text(&r));
}

#[test]
fn a_read_only_caller_in_core_gets_no_propose_tool() {
    let dir = scratch_copy("ecommerce", 7118);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "open-webui", "--level", "read", "--json", "--dir"]).arg(&dir).output().unwrap();
    let token = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let srv = start(dir, 7118, &["--no-examples", "--tools", "core"]);
    let h = client_headers(&format!("Bearer {}", token));
    let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (status, _, body) = http(srv.port, "POST", "/mcp", &hs, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}).to_string());
    assert_eq!(status, 200, "{}", body);
    let reply: serde_json::Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, body));
    let names: Vec<&str> = reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["summary", "where_is", "constraints_for", "validate"], "a set is narrowed by what the caller may do, never widened");
}

// ---------------- sessions and the notification stream (#61) ----------------

/// `initialize` on `path` with this bearer: the session id it gave.
fn init_as(port: u16, path: &str, bearer: &str) -> String {
    let (status, head, body) = post_in(port, path, bearer, None, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"stream-test","version":"0"}}}));
    assert_eq!(status, 200, "{}", body);
    session_of(&head).unwrap_or_else(|| panic!("no session id:\n{}", head))
}

fn session_of(head: &str) -> Option<String> {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("mcp-session-id")).map(|(_, v)| v.trim().to_string()))
}

/// POST one message with this bearer, in the session `sid` if given: (status, head, body).
fn post_in(port: u16, path: &str, bearer: &str, sid: Option<&str>, msg: &serde_json::Value) -> (u16, String, String) {
    let auth = format!("Bearer {}", bearer);
    let mut h = vec![("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    if let Some(sid) = sid {
        h.push(("Mcp-Session-Id", sid));
    }
    http_as_sent(port, "POST", path, &h, &msg.to_string())
}

/// `tools/call summary` in the session `sid`: the text of each part of the answer.
fn summary_in(port: u16, sid: Option<&str>) -> Vec<String> {
    let (status, _, body) = post_in(port, "/mcp", AGENT, sid, &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{}}}));
    assert_eq!(status, 200, "{}", body);
    let reply: serde_json::Value = serde_json::from_str(&body).unwrap();
    reply["result"]["content"].as_array().unwrap_or_else(|| panic!("{}", reply)).iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect()
}

/// `GET path` asking for the stream, with this bearer and session id.
fn open_stream(port: u16, path: &str, bearer: &str, sid: &str) -> sse::Stream {
    let auth = format!("Bearer {}", bearer);
    sse::open(([127, 0, 0, 1], port).into(), path, &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", sid)])
}

/// An edit from outside: a comment added to the space's manifest (another size, another time).
fn edit_outside(dir: &Path) {
    let path = dir.join("ontology.yaml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{}\n# edited in a notes app\n", text.trim_end())).unwrap();
}

/// The note `mcp::CHANGED_OUTSIDE` adds, as stdio says it (tests/reload.rs holds it word for word).
const NOTE_START: &str = "Note: this space's files changed on disk since your last call";

const LIST_CHANGED: &str = "notifications/resources/list_changed";

#[test]
fn a_stream_says_list_changed_once_after_an_outside_edit_and_the_next_request() {
    // the keep-alive tick as shipped (15 s): what the stream says here comes from a request's wake
    let srv = start(scratch_copy("supply-chain", 7981), 7981, &["--no-examples"]);
    let sid = init_as(srv.port, "/mcp", AGENT);
    assert_eq!(summary_in(srv.port, Some(&sid)).len(), 1);
    let mut st = open_stream(srv.port, "/mcp", AGENT, &sid);
    assert_eq!(st.status, 200, "{} {}", st.head, st.body);
    assert_eq!(st.header("Content-Type").as_deref(), Some("text/event-stream"), "{}", st.head);
    assert_eq!(st.next(Duration::from_secs(5)), sse::Next::Line(": open".into()));
    edit_outside(&srv.dir);
    // nothing watches files: until a request reads the space, the stream says nothing
    assert_eq!(st.next(Duration::from_millis(800)), sse::Next::Quiet);
    // any request for the space, here one without a session, finds the change and wakes the stream
    assert_eq!(summary_in(srv.port, None).len(), 1, "no session, no note");
    let event = st.until(LIST_CHANGED, Duration::from_secs(5)).unwrap_or_else(|got| panic!("no list_changed: {:?}", got));
    assert_eq!(event, format!("data: {{\"jsonrpc\":\"2.0\",\"method\":\"{}\"}}", LIST_CHANGED));
    // once per change: another request with nothing new says nothing more
    summary_in(srv.port, None);
    assert_eq!(st.events(Duration::from_millis(800)), Vec::<String>::new());
    // and the session still gets its note
    let parts = summary_in(srv.port, Some(&sid));
    assert!(parts.len() == 2 && parts[1].starts_with(NOTE_START), "{:?}", parts);
    // DELETE ends the session and closes its stream
    let bearer = format!("Bearer {}", AGENT);
    let (status, _, _) = http(srv.port, "DELETE", "/mcp", &[("Authorization", &bearer), ("Mcp-Session-Id", &sid)], "");
    assert_eq!(status, 204);
    assert!(st.ends_within(Duration::from_secs(5)), "the stream closes with its session");
    let (status, _, body) = post_in(srv.port, "/mcp", AGENT, Some(&sid), &serde_json::json!({"jsonrpc":"2.0","id":3,"method":"ping"}));
    assert_eq!(status, 404, "an ended session is unknown: {}", body);
    assert!(body.contains("initialize"), "{}", body);
}

#[test]
fn a_stream_for_one_space_and_its_keep_alive() {
    let s = std::env::temp_dir().join(format!("lorefile-mcp-http-spaces-7982-{}", std::process::id()));
    let _ = fs::remove_dir_all(&s);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain"), &s.join("plant"));
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &s.join("shop"));
    let srv = start_env(s.clone(), 7982, &["--no-examples"], &[("LOREFILE_TEST_STREAM_TICK_MS", "300")]);
    let sid = init_as(srv.port, "/s/shop/mcp", AGENT);
    let mut st = open_stream(srv.port, "/s/shop/mcp", AGENT, &sid);
    assert_eq!(st.status, 200, "{}", st.body);
    // a keep-alive comment on every tick
    st.until(": keep-alive", Duration::from_secs(5)).unwrap_or_else(|got| panic!("no keep-alive: {:?}", got));
    let plant = |port| post_in(port, "/s/plant/mcp", AGENT, None, &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{}}}));
    plant(srv.port);
    // another space's change is not this stream's
    edit_outside(&s.join("plant"));
    plant(srv.port);
    assert_eq!(st.events(Duration::from_secs(1)), Vec::<String>::new(), "a change in plant is not shop's");
    // its own space's is
    post_in(srv.port, "/s/shop/mcp", AGENT, Some(&sid), &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{}}}));
    edit_outside(&s.join("shop"));
    // a request for shop from no session finds the change and wakes the stream
    post_in(srv.port, "/s/shop/mcp", AGENT, None, &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{}}}));
    st.until(LIST_CHANGED, Duration::from_secs(5)).unwrap_or_else(|got| panic!("no list_changed: {:?}", got));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_33rd_stream_is_refused_in_words_and_a_closed_one_makes_room() {
    let srv = start_env(scratch_copy("supply-chain", 7983), 7983, &["--no-examples"], &[("LOREFILE_TEST_STREAM_TICK_MS", "200")]);
    let sid = init_as(srv.port, "/mcp", AGENT);
    let mut open: Vec<sse::Stream> = (0..32).map(|_| open_stream(srv.port, "/mcp", AGENT, &sid)).collect();
    assert!(open.iter().all(|s| s.status == 200), "{:?}", open.iter().map(|s| s.status).collect::<Vec<_>>());
    let refused = open_stream(srv.port, "/mcp", AGENT, &sid);
    assert_eq!(refused.status, 503, "{}", refused.body);
    assert!(refused.body.contains("this server holds 32 notification streams; close one, or ask without a stream: every answer carries a note when files changed"), "{}", refused.body);
    // POST still answers while the streams are full
    assert_eq!(summary_in(srv.port, Some(&sid)).len(), 1);
    // a client that goes away is seen at the next keep-alive, and its place is free
    drop(open.pop());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut again = open_stream(srv.port, "/mcp", AGENT, &sid);
    while again.status != 200 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        again = open_stream(srv.port, "/mcp", AGENT, &sid);
    }
    assert_eq!(again.status, 200, "{}", again.body);
}

#[test]
fn a_session_is_its_callers_alone() {
    let dir = scratch_copy("supply-chain", 7984);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "webui", "--json", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let webui = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let srv = start(dir, 7984, &["--no-examples"]);
    let mine = init_as(srv.port, "/mcp", AGENT);
    // a named token's initialize gets a session too, its own
    let theirs = init_as(srv.port, "/mcp", &webui);
    assert_ne!(mine, theirs);
    let ping = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"ping"});
    // the owner's session id with the token: unknown to the token (404), and nothing of it changes
    let (status, _, body) = post_in(srv.port, "/mcp", &webui, Some(&mine), &ping);
    assert_eq!(status, 404, "{}", body);
    assert!(body.contains("Send initialize without an Mcp-Session-Id"), "{}", body);
    let st = open_stream(srv.port, "/mcp", &webui, &mine);
    assert_eq!(st.status, 404, "{}", st.body);
    let auth = format!("Bearer {}", webui);
    assert_eq!(http(srv.port, "DELETE", "/mcp", &[("Authorization", &auth), ("Mcp-Session-Id", &mine)], "").0, 404, "nor can it end it");
    assert_eq!(post_in(srv.port, "/mcp", AGENT, Some(&mine), &ping).0, 200, "the owner's session is untouched");
    assert_eq!(post_in(srv.port, "/mcp", &webui, Some(&theirs), &ping).0, 200);
    // an id nobody was given is unknown; a stream needs one; initialize ignores a stale one
    assert_eq!(post_in(srv.port, "/mcp", AGENT, Some("not-a-session"), &ping).0, 404);
    let auth = format!("Bearer {}", AGENT);
    let bare = sse::open(([127, 0, 0, 1], srv.port).into(), "/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream")]);
    assert_eq!(bare.status, 400, "{}", bare.body);
    let (status, head, _) = post_in(srv.port, "/mcp", AGENT, Some("not-a-session"), &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}));
    assert_eq!(status, 200);
    let fresh = session_of(&head).expect("a new session, even without clientInfo");
    assert_ne!(fresh, "not-a-session");
    // the stream checks the Origin, as POST does
    let evil = sse::open(([127, 0, 0, 1], srv.port).into(), "/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", &fresh), ("Origin", "https://evil.example")]);
    assert_eq!(evil.status, 403, "{}", evil.body);
}

#[test]
fn two_sessions_each_get_their_own_note_after_one_edit() {
    let srv = start(scratch_copy("supply-chain", 7985), 7985, &["--no-examples"]);
    let (one, two) = (init_as(srv.port, "/mcp", AGENT), init_as(srv.port, "/mcp", AGENT));
    assert_eq!(summary_in(srv.port, Some(&one)).len(), 1);
    assert_eq!(summary_in(srv.port, Some(&two)).len(), 1);
    edit_outside(&srv.dir);
    let a = summary_in(srv.port, Some(&one));
    assert!(a.len() == 2 && a[1].starts_with(NOTE_START), "{:?}", a);
    // the reread was the first session's; the second still gets its note
    let b = summary_in(srv.port, Some(&two));
    assert!(b.len() == 2 && b[1].starts_with(NOTE_START), "{:?}", b);
    assert_eq!(a[1], b[1], "the same words");
    assert_eq!(summary_in(srv.port, Some(&one)).len(), 1, "said once per session");
    assert_eq!(summary_in(srv.port, Some(&two)).len(), 1);
}

/// #57: on a server that offers every tool, a named token made with `--tools core` is offered the
/// person's own spaces only in `space`; the owner on the same server gets every space. Port 7466.
#[test]
fn a_core_token_on_an_all_server_is_offered_your_own_spaces_only() {
    let top = std::env::temp_dir().join(format!("lorefile-mcp-http-core-own-{}", std::process::id()));
    let _ = fs::remove_dir_all(&top);
    for name in ["alpha", "beta"] {
        fs::create_dir_all(top.join(name)).unwrap();
        fs::write(top.join(name).join("ontology.yaml"), format!("name: {}\nformat: 5\n", name)).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "small", "--level", "read", "--tools", "core", "--json", "--dir"]).arg(&top).output().unwrap();
    let token = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let srv = start(top, 7466, &[]);
    let list = |bearer: &str| -> serde_json::Value {
        let h = client_headers(&format!("Bearer {}", bearer));
        let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (status, _, body) = http(srv.port, "POST", "/mcp", &hs, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}).to_string());
        assert_eq!(status, 200, "{}", body);
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["result"]["tools"].clone()
    };
    let small = list(&token);
    assert_eq!(small.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["summary", "where_is", "constraints_for", "validate"]);
    for t in small.as_array().unwrap() {
        assert!(t["inputSchema"]["properties"]["space"].get("enum").is_none(), "{}", t);
        let says = t["inputSchema"]["properties"]["space"]["description"].as_str().unwrap();
        assert!(says.contains("one of alpha, beta.") && !says.contains('@'), "{}", t);
    }
    let owner = list(AGENT);
    assert_eq!(owner[0]["name"], "spaces");
    let says = owner.as_array().unwrap().iter().find(|t| t["name"] == "summary").unwrap()["inputSchema"]["properties"]["space"]["description"].as_str().unwrap();
    assert!(says.matches('@').count() > 5 && says.contains("@ecommerce"), "{}", says);
}

// ---------------- a token's spaces (#78) ----------------

/// A folder of three spaces (made up): two the token names, one it doesn't.
fn three_spaces(port: u16) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-http-three-{}-{}", port, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for (id, entity) in [("acme-blog", "Post"), ("acme-shop", "Order"), ("bolt-gym", "Member")] {
        let d = dir.join(id);
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        let key = entity.to_lowercase();
        fs::write(d.join("types/thing.yaml"), format!("entity: {}\ndescription: One {} of this client.\nproperties:\n  {}_id: {{ type: string, key: true, description: The id. }}\n", entity, key, key)).unwrap();
    }
    dir
}

#[test]
fn a_listed_tokens_space_names_only_its_spaces_and_no_stream_opens_on_another() {
    let dir = three_spaces(7846);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "reports", "--level", "read", "--space", "acme-shop", "--space", "acme-blog", "--json", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let token = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let srv = start(dir, 7846, &["--no-examples"]);
    let (status, _, body) = post_in(srv.port, "/mcp", &token, None, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    assert_eq!(status, 200, "{}", body);
    let reply: serde_json::Value = serde_json::from_str(&body).unwrap();
    for t in reply["result"]["tools"].as_array().unwrap() {
        if t["name"] == "spaces" {
            continue;
        }
        let says = t["inputSchema"]["properties"]["space"]["description"].as_str().unwrap();
        assert!(says.contains("one of acme-blog, acme-shop.") && !says.contains("bolt-gym"), "{}", t);
    }
    // the agent's own space-less resources and the connect text name its two only
    let sid = init_as(srv.port, "/mcp", &token);
    let (status, _, body) = post_in(srv.port, "/mcp", &token, Some(&sid), &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"resources/list"}));
    assert_eq!(status, 200, "{}", body);
    assert!(body.contains("acme-shop") && !body.contains("bolt-gym"), "{}", body);
    let (_, _, body) = post_in(srv.port, "/mcp", &token, None, &serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}));
    assert!(body.contains("acme-blog, acme-shop") && !body.contains("bolt-gym"), "{}", body);
    // a session's stream on a space it doesn't name: the guest's 404, as for one that isn't there
    let auth = format!("Bearer {}", token);
    let (status, _, body) = http(srv.port, "GET", "/s/bolt-gym/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", &sid)], "");
    assert_eq!((status, serde_json::from_str::<serde_json::Value>(&body).ok()), (404, Some(serde_json::json!({ "error": "no space named 'bolt-gym'" }))), "{}", body);
}

/// A listed token's notification stream hears of its own spaces only, at the first look and every
/// later one (0.4.5 review, security 3): nothing at open, nothing when a space outside its list
/// changes, and `list_changed` when one of its own does.
#[test]
fn a_listed_tokens_stream_hears_of_its_own_spaces_only() {
    let dir = three_spaces(7847);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "nightly", "--level", "read", "--space", "acme-shop", "--json", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let token = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let srv = start(dir.clone(), 7847, &["--no-examples"]);
    let summary_of = |bearer: &str, sid: Option<&str>, space: &str| {
        let (status, _, body) = post_in(srv.port, "/mcp", bearer, sid, &serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{"space": space}}}));
        assert_eq!(status, 200, "{}", body);
    };
    let edit = |id: &str| {
        let path = dir.join(id).join("ontology.yaml");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{}\n# edited in a notes app\n", text.trim_end())).unwrap();
    };
    let sid = init_as(srv.port, "/mcp", &token);
    summary_of(&token, Some(&sid), "acme-shop");
    let mut st = open_stream(srv.port, "/mcp", &token, &sid);
    assert_eq!(st.status, 200, "{} {}", st.head, st.body);
    assert_eq!(st.next(Duration::from_secs(5)), sse::Next::Line(": open".into()));
    assert_eq!(st.events(Duration::from_millis(800)), Vec::<String>::new(), "nothing changed: nothing at open");
    // a space outside its list changes, and the owner's agent reads it: the stream says nothing
    edit("bolt-gym");
    summary_of(AGENT, None, "bolt-gym");
    assert_eq!(st.events(Duration::from_millis(1200)), Vec::<String>::new(), "a change outside its list is not its news");
    // its own space changes: said once
    edit("acme-shop");
    summary_of(AGENT, None, "acme-shop");
    st.until(LIST_CHANGED, Duration::from_secs(5)).unwrap_or_else(|got| panic!("no list_changed: {:?}", got));
}

// ---------------------------------------------------------------------------
// Business templates (experimental, specs/2026-12-18-starting-templates.md): `list_templates`
// answers, and `add_template` is one change a person accepts, even with edits allowed or a direct
// token; on a space with its own Customer that one is kept and the new links point at it.
// Ports 18271 to 18273.
// ---------------------------------------------------------------------------

/// A space as the page's Blank makes it: a name, one empty area, no word.
fn blank_space(tag: &str, port: u16) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-http-tpl-{}-{}-{}", tag, port, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: sam-co\nversion: 0.1.0\ndescription: \"Sam Co. A software company that also sells managed services.\"\nformat: 5\nareas:\n  - name: Core\n    description: The main things this business works with.\n    entities: []\n").unwrap();
    fs::write(dir.join("glossary.yaml"), "# Business words\nterms: []\n").unwrap();
    dir
}

fn tool_call(id: u64, name: &str, args: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
}

fn answer_of(reply: &serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&text(reply)).unwrap_or_else(|e| panic!("{}: {}", e, reply))
}

fn waiting(dir: &Path) -> usize {
    fs::read_dir(dir.join(".lorefile/proposals")).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()).unwrap_or(0)
}

/// `lorefile validate` on the folder: its last line.
fn validated(dir: &Path) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    said.lines().rfind(|l| l.contains(" errors · ")).unwrap_or(&said).to_string()
}

fn accept_on_page(port: u16, id: &str) -> String {
    let cookie = page_cookie(port);
    let (status, _, body) = http(port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &serde_json::json!({ "id": id, "by": "Sam" }).to_string());
    assert_eq!(status, 200, "{}", body);
    body
}

#[test]
fn list_templates_answers_and_add_template_waits_for_a_person_with_edits_allowed() {
    let srv = start(blank_space("empty", 18271), 18271, &["--no-examples", "--allow-edit"]);
    // the read tool, said to read only, and its answer
    let tools = rpc(srv.port, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    let listed = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "list_templates").expect("list_templates is offered").clone();
    assert_eq!(listed["annotations"]["readOnlyHint"], true, "{}", listed);
    assert!(listed["description"].as_str().unwrap().starts_with("[experimental]"), "{}", listed);
    let list = answer_of(&rpc(srv.port, tool_call(2, "list_templates", serde_json::json!({}))));
    let names: Vec<&str> = list["templates"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["d2c", "saas", "services", "agency"]);
    let saas = &list["templates"][1];
    assert_eq!((saas["counts"]["entities"].as_u64(), saas["counts"]["questions"].as_u64()), (Some(8), Some(8)), "{}", saas);
    // revenue is what is billed, never the price list (0.4.27 review, B7); agency says what picking D2C with it means
    assert!(saas["words"].as_array().unwrap().iter().any(|w| w == "revenue"), "{}", saas);
    assert!(list["templates"][3]["with"]["d2c"].as_str().unwrap_or("").contains("Add a client space"), "{}", list["templates"][3]);
    assert_eq!(saas["suggested_packs"], serde_json::json!(["stripe", "amplitude", "crm"]));
    // add_template on an empty space: one change, queued, nothing written, even with edits allowed
    let a = answer_of(&rpc(srv.port, tool_call(3, "propose_patch", serde_json::json!({ "op": "add_template", "templates": ["saas", "services"], "reason": "We sell software and managed services." }))));
    assert_eq!(a["written"], false, "{}", a);
    // the space says what it does already, so the core's question asking for it is not asked: 11 of 12
    assert_eq!(a["summary"], "Start from the SaaS and Services templates: 14 entities, 7 guardrails, 14 words, 11 open questions", "{}", a);
    assert_eq!((a["open_questions"].as_array().map(Vec::len), a["open_questions_more"].as_u64()), (Some(3), Some(8)), "{}", a);
    assert!(a["held"].as_str().unwrap_or("").contains("starts the space from a template"), "{}", a);
    assert_eq!((a["kept"].as_array().map(Vec::len), a["left_out"].as_array().map(Vec::len)), (Some(0), Some(0)), "{}", a);
    let id = a["queued"].as_str().expect("queued").to_string();
    assert_eq!(waiting(&srv.dir), 1, "one change");
    assert!(!srv.dir.join("types/subscription.yaml").exists() && !fs::read_to_string(srv.dir.join("ontology.yaml")).unwrap().contains("started_from"));
    // a person's Accept writes it, and the space is clean
    let body = accept_on_page(srv.port, &id);
    assert!(body.contains("\"written\":true"), "{}", body);
    assert!(srv.dir.join("types/subscription.yaml").exists() && srv.dir.join("types/retainer.yaml").exists());
    assert!(!fs::read_to_string(srv.dir.join("types/offer.yaml")).unwrap().contains("what-we-sell"));
    let manifest = fs::read_to_string(srv.dir.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("started_from:") && manifest.contains("saas@1") && manifest.contains("services@1"), "{}", manifest);
    assert_eq!(fs::read_to_string(srv.dir.join("glossary.yaml")).unwrap().matches("  - term: ").count(), 14);
    assert!(validated(&srv.dir).ends_with("14 types · 14 relationships · 7 rules · 0 actions · 0 sources · 0 errors · 0 warnings"), "{}", validated(&srv.dir));
    // the same templates again: nothing to add, refused in words
    let again = rpc(srv.port, tool_call(4, "propose_patch", serde_json::json!({ "op": "add_template", "templates": "saas,services" })));
    assert!(again["result"]["isError"] == true && text(&again).contains("already started from saas and services"), "{}", again);
    // an unknown one is refused with the list
    let unknown = rpc(srv.port, tool_call(5, "propose_patch", serde_json::json!({ "op": "add_template", "templates": ["shop"] })));
    assert!(text(&unknown).contains("no template called 'shop'. The templates are: d2c, saas, services, agency"), "{}", unknown);
}

#[test]
fn add_template_keeps_the_spaces_own_customer_and_links_new_entities_to_it() {
    let dir = blank_space("own", 18272);
    let own = "entity: Customer\ndescription: A shopper with an account at our shop.\nproperties:\n  customer_id: { type: string, key: true, description: The shop's customer number. }\n  region: { type: string, description: Where they live. }\n";
    fs::write(dir.join("types/customer.yaml"), own).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: sam-co\nversion: 0.1.0\ndescription: \"Sam Co. A shop.\"\nformat: 5\nareas:\n  - name: Customers\n    description: Who buys.\n    entities: [Customer]\n").unwrap();
    let srv = start(dir, 18272, &["--no-examples", "--allow-edit"]);
    let a = answer_of(&rpc(srv.port, tool_call(1, "propose_patch", serde_json::json!({ "op": "add_template", "templates": ["d2c"], "reason": "We sell products online." }))));
    assert_eq!(a["kept"], serde_json::json!(["entity Customer"]), "{}", a);
    let left: Vec<&str> = a["left_out"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(left.contains(&"guardrail CORE-001 (it is about your Customer)") && left.contains(&"the word \"new customer\" (your Customer has no field first_paid_on)"), "{:?}", left);
    assert!(a["summary"].as_str().unwrap().contains("Kept yours: entity Customer"), "{}", a);
    accept_on_page(srv.port, a["queued"].as_str().unwrap());
    // the space's Customer as it was, once; the template's order points at it
    assert_eq!(fs::read_to_string(srv.dir.join("types/customer.yaml")).unwrap(), own);
    assert!(!srv.dir.join("types/customer-2.yaml").exists());
    let order = answer_of(&rpc(srv.port, tool_call(2, "describe", serde_json::json!({ "name": "Order" }))));
    let to: Vec<String> = order["relationships"].as_array().map(|r| r.iter().filter_map(|l| l["to"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    assert!(to.iter().any(|t| t == "Customer"), "{}", order);
    let line = validated(&srv.dir);
    assert!(line.contains(" 0 errors"), "{}", line);
    // the space's own area keeps its Customer; the template's areas are added
    let manifest = fs::read_to_string(srv.dir.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("entities: [Customer]") && manifest.contains("- name: Catalogue") && manifest.contains("- name: Core"), "{}", manifest);
}

#[test]
fn a_direct_token_still_waits_for_add_template() {
    let dir = blank_space("direct", 18273);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "nightly", "--level", "direct", "--json", "--dir", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let token: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let bearer = format!("Bearer {}", token["token"].as_str().unwrap());
    let srv = start(dir, 18273, &["--no-examples", "--allow-edit", "--no-commit-edits"]);
    let call = |id: u64, name: &str, args: serde_json::Value| -> serde_json::Value {
        let h = client_headers(&bearer);
        let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (status, _, body) = http(srv.port, "POST", "/mcp", &hs, &tool_call(id, name, args).to_string());
        assert_eq!(status, 200, "{}", body);
        serde_json::from_str(&body).unwrap()
    };
    // a template never goes straight in, whatever the token may write
    let a = answer_of(&call(2, "propose_patch", serde_json::json!({ "op": "add_template", "templates": ["agency"], "reason": "We are an agency." })));
    assert_eq!(a["written"], false, "{}", a);
    assert!(a["queued"].as_str().is_some() && a["held"].as_str().unwrap_or("").contains("template"), "{}", a);
    assert!(!srv.dir.join("types/retainer.yaml").exists());
    assert_eq!(waiting(&srv.dir), 1);
}

#[test]
fn an_empty_space_names_the_templates_where_they_are_offered_and_list_templates_needs_no_space() {
    // 0.4.27 review, S11: the summary an AI reads first says so, as some clients skip the server's text;
    // templates belong to no space; and a set of tools without list_templates is never told to call it
    let top = std::env::temp_dir().join(format!("lorefile-mcp-http-tpl-ws-{}", std::process::id()));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(top.join("empty/types")).unwrap();
    fs::write(top.join("empty/ontology.yaml"), "name: empty\nformat: 5\n").unwrap();
    fs::create_dir_all(top.join("full/types")).unwrap();
    fs::write(top.join("full/ontology.yaml"), "name: full\nformat: 5\ndescription: A shop.\n").unwrap();
    for e in ["Order", "Product", "Refund"] {
        fs::write(top.join(format!("full/types/{}.yaml", e.to_lowercase())), format!("entity: {}\ndescription: One {} row.\nproperties:\n  {}_id: {{ type: string, key: true, description: The id. }}\n", e, e, e.to_lowercase())).unwrap();
    }
    let init = serde_json::json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}});
    let r = stdio_with(&top, &[], &[init.clone(), tool_call(1, "list_templates", serde_json::json!({})), tool_call(2, "summary", serde_json::json!({ "space": "empty" })), tool_call(3, "summary", serde_json::json!({ "space": "full" }))]);
    assert!(r[0]["result"]["instructions"].as_str().unwrap_or("").contains("offer the business templates (`list_templates`)"), "{}", r[0]);
    assert!(r[1]["result"]["isError"] != true, "no `space` needed: {}", r[1]);
    assert_eq!(answer_of(&r[1])["templates"].as_array().map(Vec::len), Some(4), "{}", r[1]);
    assert!(text(&r[2]).contains("This space is empty: call `list_templates` and offer the business templates that fit before inventing a structure."), "{}", r[2]);
    assert!(!text(&r[3]).contains("list_templates"), "three entities: {}", r[3]);
    let s = stdio_with(&top, &["--tools", "stable"], &[init, tool_call(2, "summary", serde_json::json!({ "space": "empty" }))]);
    let said = s[0]["result"]["instructions"].as_str().unwrap_or("").to_string();
    assert!(!said.is_empty() && !said.contains("list_templates"), "{}", said);
    assert!(!text(&s[1]).contains("list_templates"), "{}", s[1]);
    let _ = fs::remove_dir_all(&top);
}

#[test]
fn add_template_on_a_space_with_actions_leaves_out_the_guardrails_none_would_run() {
    // 0.4.27 review: on the starter (it has an action), each template guardrail was a W127 after Accept
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-http-tpl-starter-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["init", dir.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let warnings = |d: &Path| -> Vec<String> {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", d.to_str().unwrap()]).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).lines().filter(|l| l.trim_start().starts_with("warn")).map(str::to_string).collect()
    };
    let before = warnings(&dir);
    let srv = start(dir, 18274, &["--no-examples", "--allow-edit"]);
    let a = answer_of(&rpc(srv.port, tool_call(1, "propose_patch", serde_json::json!({ "op": "add_template", "templates": ["d2c"], "reason": "We sell products online." }))));
    let left: Vec<&str> = a["left_out"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(left.contains(&"guardrail D2C-001 (no action of yours takes Refund or Order; it would never run)") && left.contains(&"guardrail D2C-002 (no action of yours takes OrderLine; it would never run)"), "{:?}", left);
    accept_on_page(srv.port, a["queued"].as_str().unwrap());
    assert!(!srv.dir.join("constraints/d2c.yaml").exists());
    // the starter's own warnings (its `owns` link says no `via:`), and not one more
    assert_eq!(warnings(&srv.dir), before);
    assert!(validated(&srv.dir).contains(" 0 errors"), "{}", validated(&srv.dir));
}
