//! AI connections that need no server memory (#116): with `--no-mcp-sessions` an AI app's requests
//! stand on their own, so any of several servers at one address answers any of them; with
//! `--no-mcp-streams` no notification stream holds a thread. The real program, two servers on one
//! folder and on one bucket (a stand-in on this computer, tests/support/bucket.rs); and the library's
//! `ServeOptions::mcp_sessions` and `mcp_streams`, which say the same.
#![cfg(all(unix, feature = "cli"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// A session id no server here handed out: another server's, or one from before a restart.
const STALE: &str = "s1-from-another-server";

/// What `/mcp` answered: the status, the head (lowercase, to look for words in), the head as sent,
/// and the body.
struct Said {
    status: u16,
    head: String,
    sent: String,
    body: Json,
}

impl Said {
    /// The `Mcp-Session-Id` it handed out, as it was sent.
    fn session(&self) -> Option<String> {
        self.sent.lines().find(|l| l.to_ascii_lowercase().starts_with("mcp-session-id:")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string())
    }
}

/// One request to `/mcp` on the server at `port`, as an AI app sends it, with the session id `sid` if any.
fn mcp(port: u16, method: &str, bearer: Option<&str>, sid: Option<&str>, extra: &[(&str, &str)], body: Option<&Json>) -> Said {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", method, port, text.len());
    if let Some(b) = bearer {
        req.push_str(&format!("Authorization: Bearer {}\r\n", b));
    }
    if let Some(id) = sid {
        req.push_str(&format!("Mcp-Session-Id: {}\r\n", id));
    }
    for (k, v) in extra {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all(format!("{}\r\n{}", req, text).as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let (sent, rest) = (String::from_utf8_lossy(&raw[..at]).into_owned(), raw.get(at + 4..).unwrap_or_default());
    let head = sent.to_ascii_lowercase();
    let text = String::from_utf8_lossy(&if head.contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_vec() }).into_owned();
    Said { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), body: serde_json::from_str(&text).unwrap_or(Json::String(text)), head, sent }
}

fn post(srv: &Server, bearer: &str, sid: Option<&str>, body: Json) -> Said {
    mcp(srv.port, "POST", Some(bearer), sid, &[("Accept", "application/json, text/event-stream")], Some(&body))
}

fn initialize() -> Json {
    json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "Claude", "version": "1" } } })
}

fn call(id: usize, name: &str, args: Json) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}

/// A tool's answer: 200, a result with content, and no error.
fn answered(what: &str, s: &Said) -> String {
    assert_eq!(s.status, 200, "{}: {} {}", what, s.head, s.body);
    assert!(s.body.get("error").is_none() && s.body["result"]["isError"] != true, "{}: {}", what, s.body);
    s.body["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}: {}", what, s.body)).to_string()
}

/// A suggestion from the named token, sent with `sid`: its proposal's id, once it waits.
fn suggest(srv: &Server, token: &str, sid: Option<&str>, word: &str) -> String {
    let s = post(srv, token, sid, call(7, "propose_patch", json!({ "op": "add_term", "term": word, "means": "Customer", "description": "A guest.", "reason": "They say it." })));
    let text = answered("a suggestion", &s);
    serde_json::from_str::<Json>(&text).ok().and_then(|j| j["queued"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("not queued: {}", text))
}

/// "Done when": `initialize` on `a`, then `tools/list`, a read and a suggestion on `b`, then 40 tool
/// calls spread over both, half of them with a session id nobody here handed out. Every one is answered.
fn one_ai_app_on_two_servers(a: &Server, b: &Server, claude: &str) {
    let hello = post(a, AGENT, None, initialize());
    assert_eq!(hello.status, 200, "{}", hello.body);
    assert_eq!(hello.session(), None, "no session is handed out: {}", hello.head);
    assert_eq!(hello.body["result"]["capabilities"]["resources"]["listChanged"], false, "no stream, so no notification is claimed: {}", hello.body);
    assert_eq!(hello.body["result"]["serverInfo"]["name"], "lorefile");

    let tools = post(b, AGENT, None, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(tools.status, 200, "{}", tools.body);
    let names: Vec<&str> = tools.body["result"]["tools"].as_array().unwrap_or_else(|| panic!("{}", tools.body)).iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"summary") && names.contains(&"propose_patch"), "{:?}", names);
    assert!(answered("a read on the other server", &post(b, AGENT, None, call(2, "search", json!({ "query": "client" })))).contains("Customer"));
    let id = suggest(b, claude, None, "patron");
    assert_eq!(b.card(&id)["status"], "pending", "the suggestion waits, as with sessions on");

    for i in 0..40 {
        let (srv, sid) = (if i % 2 == 0 { a } else { b }, if i % 4 < 2 { Some(STALE) } else { None });
        let s = match i % 3 {
            0 => post(srv, AGENT, sid, call(i, "summary", json!({}))),
            1 => post(srv, AGENT, sid, call(i, "search", json!({ "query": "client" }))),
            _ => post(srv, claude, sid, call(i, "where_is", json!({ "name": "Customer" }))),
        };
        answered(&format!("call {} on server {}", i, if i % 2 == 0 { "a" } else { "b" }), &s);
        assert_eq!(s.session(), None);
    }
    // a suggestion with a stale id, on the server that never saw the first request
    let id = suggest(b, claude, Some(STALE), "diner");
    assert_eq!(b.card(&id)["status"], "pending");
}

/// Two servers of the program on one folder, neither keeping sessions.
#[test]
fn two_servers_on_one_folder_answer_without_sessions() {
    let s = scratch("mcp-stateless-folder");
    let dir = s.join("hr");
    restaurant(&dir);
    let place = Place { address: String::new(), env: Vec::new() };
    let a = Server::try_start(&dir, &place, &["--no-mcp-sessions"]).unwrap_or_else(|e| panic!("{}", e));
    let b = Server::try_start(&dir, &place, &["--no-mcp-sessions"]).unwrap_or_else(|e| panic!("{}", e));
    let claude = token(&dir, "claude", &place);
    one_ai_app_on_two_servers(&a, &b, &claude);
}

/// Two servers on one bucket, each with a working copy of its own, as several servers at one address are.
#[cfg(feature = "bucket")]
#[test]
fn two_servers_on_one_bucket_answer_without_sessions() {
    let (bucket, s) = (support::StandIn::start(), scratch("mcp-stateless-bucket"));
    let place = Place::of(&bucket);
    restaurant(&s.join("0/hr"));
    let a = Server::try_start(&s.join("0/hr"), &place, &["--no-mcp-sessions"]).unwrap_or_else(|e| panic!("{}", e));
    let claude = token(&a.dir, "claude", &place);
    // the token reaches the bucket before the second server starts from it
    a.entities();
    let b = Server::try_start(&s.join("1/hr"), &place, &["--no-mcp-sessions"]).unwrap_or_else(|e| panic!("{}", e));
    one_ai_app_on_two_servers(&a, &b, &claude);
}

/// With sessions off: a stale id is answered, `initialize` with one hands out none, `DELETE` ends
/// nothing and says so with 204, `GET /mcp` opens no stream, and every security check stands.
#[test]
fn without_sessions_a_stale_id_is_answered_and_nothing_is_refused_for_it() {
    let s = scratch("mcp-stateless-stale");
    let dir = s.join("hr");
    restaurant(&dir);
    let srv = Server::try_start(&dir, &Place { address: String::new(), env: Vec::new() }, &["--no-mcp-sessions"]).unwrap_or_else(|e| panic!("{}", e));

    answered("a stale id", &post(&srv, AGENT, Some(STALE), call(1, "summary", json!({}))));
    let hello = post(&srv, AGENT, Some(STALE), initialize());
    assert_eq!((hello.status, hello.session()), (200, None), "{}", hello.head);
    // a batch is answered too, initialize in it claiming no notification
    let batch = post(&srv, AGENT, Some(STALE), json!([initialize(), call(2, "summary", json!({}))]));
    assert_eq!(batch.status, 200, "{}", batch.body);
    assert_eq!(batch.body[0]["result"]["capabilities"]["resources"]["listChanged"], false, "{}", batch.body);
    assert!(batch.body[1]["result"]["content"].is_array(), "{}", batch.body);

    // DELETE: no session is kept, so whatever it names is gone
    assert_eq!(mcp(srv.port, "DELETE", Some(AGENT), Some(STALE), &[], None).status, 204);
    assert_eq!(mcp(srv.port, "DELETE", Some(AGENT), None, &[], None).status, 204);

    // no notification stream: 405, as MCP says, with the methods that are answered
    for accept in ["text/event-stream", "application/json"] {
        let g = mcp(srv.port, "GET", Some(AGENT), Some(STALE), &[("Accept", accept)], None);
        assert_eq!(g.status, 405, "{} {}", g.head, g.body);
        assert!(g.head.contains("allow: post, delete"), "{}", g.head);
        assert!(g.body["error"].as_str().unwrap_or("").contains("no notification stream"), "{}", g.body);
    }

    // the checks stand: no token, a wrong token, another site
    assert_eq!(post(&srv, "not-a-token", Some(STALE), call(3, "summary", json!({}))).status, 401);
    assert_eq!(mcp(srv.port, "POST", None, Some(STALE), &[], Some(&call(3, "summary", json!({})))).status, 401);
    assert_eq!(mcp(srv.port, "GET", None, None, &[("Accept", "text/event-stream")], None).status, 401, "the stream's 405 is told to a caller let in only");
    let other = mcp(srv.port, "POST", Some(AGENT), Some(STALE), &[("Origin", "https://elsewhere.example")], Some(&call(3, "summary", json!({}))));
    assert_eq!(other.status, 403, "{}", other.body);
}

/// With streams off and sessions on: a session as today, with no stream and no claim of one.
#[test]
fn without_streams_sessions_stay() {
    let s = scratch("mcp-stateless-streams");
    let dir = s.join("hr");
    restaurant(&dir);
    let srv = Server::try_start(&dir, &Place { address: String::new(), env: Vec::new() }, &["--no-mcp-streams"]).unwrap_or_else(|e| panic!("{}", e));

    let hello = post(&srv, AGENT, None, initialize());
    let sid = hello.session().unwrap_or_else(|| panic!("a session, as today: {}", hello.head));
    assert_eq!(hello.body["result"]["capabilities"]["resources"]["listChanged"], false, "{}", hello.body);
    let g = mcp(srv.port, "GET", Some(AGENT), Some(&sid), &[("Accept", "text/event-stream")], None);
    assert_eq!(g.status, 405, "{} {}", g.head, g.body);
    assert!(g.head.contains("allow: post, delete"), "{}", g.head);

    answered("the session's own id", &post(&srv, AGENT, Some(&sid), call(1, "summary", json!({}))));
    let stale = post(&srv, AGENT, Some(STALE), call(2, "summary", json!({})));
    assert_eq!(stale.status, 404, "an unknown session is unknown, as today: {}", stale.body);
    assert_eq!(mcp(srv.port, "DELETE", Some(AGENT), Some(&sid), &[], None).status, 204);
    assert_eq!(mcp(srv.port, "DELETE", Some(AGENT), Some(&sid), &[], None).status, 404, "ended once");
}

/// By default nothing changes: a session, a claim of notifications, a 404 for an unknown id, a stream.
#[test]
fn by_default_sessions_and_streams_are_as_before() {
    let s = scratch("mcp-stateless-default");
    let dir = s.join("hr");
    restaurant(&dir);
    let srv = Server::try_start(&dir, &Place { address: String::new(), env: Vec::new() }, &[]).unwrap_or_else(|e| panic!("{}", e));

    let hello = post(&srv, AGENT, None, initialize());
    let sid = hello.session().unwrap_or_else(|| panic!("{}", hello.head));
    assert_eq!(hello.body["result"]["capabilities"]["resources"]["listChanged"], true, "{}", hello.body);
    let stale = post(&srv, AGENT, Some(STALE), call(1, "summary", json!({})));
    assert_eq!(stale.status, 404, "{}", stale.body);
    assert!(stale.body["error"].as_str().unwrap_or("").contains("no such MCP session"), "{}", stale.body);
    let g = mcp(srv.port, "GET", Some(AGENT), None, &[("Accept", "application/json")], None);
    assert_eq!(g.status, 405);
    assert!(g.head.contains("allow: get, post, delete"), "{}", g.head);
    assert_eq!(mcp(srv.port, "DELETE", Some(AGENT), Some(STALE), &[], None).status, 404);

    // the stream opens: its head is enough
    let mut st = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    st.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    st.write_all(format!("GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {}\r\nAccept: text/event-stream\r\n\r\n", srv.port, AGENT, sid).as_bytes()).unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && st.read(&mut byte).unwrap_or(0) == 1 {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 200") && head.contains("text/event-stream"), "{}", head);
}

/// The library says the same: `ServeOptions::mcp_sessions(false)` and `mcp_streams(false)`.
#[test]
fn the_library_turns_them_off_too() {
    use lorefile::{ServeOptions, Server as Lib};
    let s = scratch("mcp-stateless-library");
    let dir = s.join("hr");
    restaurant(&dir);
    let base = ServeOptions::new().login_token(TOKEN).agent_token(AGENT);
    let shown = format!("{:?}", base.clone().mcp_sessions(false));
    assert!(shown.contains("mcp_sessions: false") && shown.contains("mcp_streams: true"), "{}", shown);
    assert!(format!("{:?}", base).contains("mcp_sessions: true"), "on by default");

    let ask = |srv: &Lib, sid: Option<&str>, body: &Json| -> (u16, String, Json) {
        let said = mcp(srv.addr().port(), "POST", Some(AGENT), sid, &[], Some(body));
        (said.status, said.head, said.body)
    };
    let off = Lib::start(&dir, &base.clone().mcp_sessions(false)).unwrap();
    let (st, head, body) = ask(&off, None, &initialize());
    assert!(st == 200 && !head.contains("mcp-session-id"), "{} {}", head, body);
    assert_eq!(body["result"]["capabilities"]["resources"]["listChanged"], false);
    assert_eq!(ask(&off, Some(STALE), &call(1, "summary", json!({}))).0, 200);
    off.stop().unwrap();

    let quiet = Lib::start(&dir, &base.mcp_streams(false)).unwrap();
    let (st, head, body) = ask(&quiet, None, &initialize());
    assert!(st == 200 && head.contains("mcp-session-id"), "{} {}", head, body);
    assert_eq!(body["result"]["capabilities"]["resources"]["listChanged"], false);
    quiet.stop().unwrap();
}
