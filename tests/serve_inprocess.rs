//! The server inside an app (#38): `lorefile::Server` starts `lorefile serve`'s own server in the
//! test's process, on a port the system picks, and stops it. It needs the `serve` feature (not the
//! command line); the one test that compares it with a `lorefile serve` child needs `cli` too.
//! Every space here is a copy of a shipped example, in a folder of its own.
#![cfg(feature = "serve")]

#[path = "support/sse.rs"]
mod sse;

use lorefile::{Error, ServeOptions, Server, TokenLevel, TokenSpec, Tokens, ToolSet};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "inprocess-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "inprocess-agent-token-0123456789abcdefghijklmn";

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

/// A scratch copy of a shipped example at `<a folder of its own>/shop`, removed when dropped:
/// every copy is the space `shop`, so two copies answer alike.
struct Copy(PathBuf, PathBuf);
impl Copy {
    fn of(example: &str) -> Copy {
        static N: AtomicUsize = AtomicUsize::new(0);
        let top = std::env::temp_dir().join(format!("lorefile-inprocess-{}-{}-{}", example, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&top);
        let d = top.join("shop");
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example), &d);
        Copy(d, top)
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn options() -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT)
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

/// One raw HTTP/1.1 request to `addr` (a chunked body put back together).
fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    read_reply(s)
}

fn read_reply(mut s: TcpStream) -> Resp {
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

fn mcp(addr: SocketAddr, bearer: &str, msg: &Json) -> Resp {
    let auth = format!("Bearer {}", bearer);
    http(addr, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string())
}

fn tool(addr: SocketAddr, name: &str, args: Json) -> Json {
    let r = mcp(addr, AGENT, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// The page's cookie, from following `login_url()` as a browser does.
fn cookie_from(server: &Server) -> String {
    let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
    let r = http(server.addr(), "GET", &path, &[], "");
    assert_eq!(r.status, 303, "{}", r.head);
    r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string()
}

#[test]
fn start_gives_an_address_and_the_page_and_mcp_answer() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options()).unwrap();
    let addr = server.addr();
    assert_ne!(addr.port(), 0, "the real port");
    assert!(addr.ip().is_loopback(), "127.0.0.1 by default: {}", addr);
    assert_eq!(server.url(), format!("http://127.0.0.1:{}/", addr.port()));
    assert_eq!(server.mcp_url(), format!("http://127.0.0.1:{}/mcp", addr.port()));
    assert!(server.login_url().starts_with(&server.url()) && server.login_url().contains("?token="));
    assert_eq!(server.agent_token(), AGENT);
    // the page asks for the sign-in, and the login link signs in
    let page = http(addr, "GET", "/", &[], "");
    assert_eq!(page.status, 401, "{}", page.head);
    assert!(page.body.contains("token"), "the sign-in page");
    let cookie = cookie_from(&server);
    assert_eq!(http(addr, "GET", "/", &[("Cookie", &cookie)], "").status, 200);
    // MCP with the agent token
    let r = mcp(addr, AGENT, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["result"]["serverInfo"]["name"], "lorefile");
    assert!(format!("{:?}", server).contains(&addr.to_string()) && !format!("{:?}", server).contains(AGENT), "Debug names the address and no token");
    server.stop().unwrap();
}

#[test]
fn nobody_gets_in_without_a_token() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options()).unwrap();
    let addr = server.addr();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    // /mcp: no token, a wrong one, and the login token (the page's password) are refused, as the program refuses each
    let none = http(addr, "POST", "/mcp", &[("Content-Type", "application/json")], &ping.to_string());
    assert_eq!(none.status, 401);
    assert_eq!(mcp(addr, "not-the-token-0123456789", &ping).status, 401);
    let login = mcp(addr, LOGIN, &ping);
    assert_eq!(login.status, 401);
    assert!(login.body.contains("That is the login token"), "{}", login.body);
    // the page's API: no sign-in, a wrong bearer
    assert_eq!(http(addr, "GET", "/api/summary", &[], "").status, 401);
    assert_eq!(http(addr, "GET", "/api/summary", &[("Authorization", "Bearer wrong-wrong-wrong-wrong")], "").status, 401);
    // a write with a bearer token is refused, whichever token
    for t in [AGENT, LOGIN] {
        let auth = format!("Bearer {}", t);
        let r = http(addr, "POST", "/api/proposals/accept", &[("Authorization", &auth), ("X-Lorefile", "write"), ("Content-Type", "application/json")], &json!({ "id": "p-1", "by": "Sam" }).to_string());
        assert!(r.status == 401 || r.status == 403, "{}: {}", r.status, r.body);
    }
    // the agent token can't sign in to the page
    let r = http(addr, "GET", &format!("/?token={}", AGENT), &[], "");
    assert!(r.header("Set-Cookie").is_none(), "{}", r.head);
    server.stop().unwrap();
}

#[test]
fn edits_are_off_unless_asked() {
    let space = Copy::of("supply-chain");
    let glossary = fs::read_to_string(space.0.join("glossary.yaml")).unwrap();
    let server = Server::start(&space.0, &options()).unwrap();
    let saved = tool(server.addr(), "propose_patch", json!({ "op": "add_term", "term": "parts-house", "means": "Supplier", "reason": "Sam said so." }));
    let answer: Json = serde_json::from_str(saved["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let id = answer["queued"].as_str().unwrap_or_else(|| panic!("queued: {}", answer)).to_string();
    assert_eq!(fs::read_to_string(space.0.join("glossary.yaml")).unwrap(), glossary, "queued, not written");
    let cookie = cookie_from(&server);
    let accept = |addr: SocketAddr, cookie: &str, id: &str| http(addr, "POST", "/api/proposals/accept", &[("Cookie", cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &json!({ "id": id, "by": "Sam" }).to_string());
    let r = accept(server.addr(), &cookie, &id);
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(r.body.contains("This Lorefile server is read-only"), "{}", r.body);
    server.stop().unwrap();
    // with edits on, a person's Accept on the page writes
    let server = Server::start(&space.0, &options().allow_edit(true)).unwrap();
    let cookie = cookie_from(&server);
    let r = accept(server.addr(), &cookie, &id);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(fs::read_to_string(space.0.join("glossary.yaml")).unwrap().contains("parts-house"), "written");
    server.stop().unwrap();
}

#[test]
fn stop_finishes_a_request_in_flight_and_then_refuses() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options()).unwrap();
    let addr = server.addr();
    // half a request: the headers aren't finished
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    let head = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", addr.port(), AGENT, body.len());
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let stopping = std::thread::spawn(move || server.stop());
    std::thread::sleep(Duration::from_millis(150));
    // a new connection is refused at once
    assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err(), "the listener is closed while it stops");
    // the rest of the request: its answer arrives whole
    s.write_all(format!("\r\n{}", body).as_bytes()).unwrap();
    let r = read_reply(s);
    assert_eq!(r.status, 200, "{} {}", r.head, r.body);
    assert_eq!(r.json()["result"], json!({}));
    assert!(stopping.join().unwrap().is_ok());
    assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err(), "and after");
}

#[test]
fn start_says_why_it_cannot() {
    let space = Copy::of("supply-chain");
    // a port in use
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    match Server::start(&space.0, &options().port(port)) {
        Err(Error::Io { message }) => assert!(message.starts_with(&format!("cannot bind 127.0.0.1:{}", port)), "{}", message),
        other => panic!("{:?}", other.map(|_| ())),
    }
    drop(taken);
    // a folder that isn't there is not made
    let gone = space.0.join("not-here");
    assert!(matches!(Server::start(&gone, &options()), Err(Error::NotFound { .. })));
    assert!(!gone.exists());
    let refused = |o: ServeOptions| match Server::start(&space.0, &o) {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other.map(|_| ())),
    };
    assert!(refused(ServeOptions::new().login_token(LOGIN).agent_token("short")).contains("must be at least 16"));
    assert!(refused(ServeOptions::new().login_token(LOGIN).agent_token(LOGIN)).contains("the agent token must differ from the login token"));
    assert!(refused(ServeOptions::new().login_token("has space in it 0123456789").agent_token(AGENT)).contains("use letters, digits"));
    assert!(!refused(options().public_url("ftp://example.com")).is_empty());
    assert!(refused(ServeOptions::new().login_token("short-login-token-0123").agent_token(AGENT).oauth(true)).contains("shorter than 32 characters"));
}

/// Review sec S3: on an address other machines can reach, a login token under 16 characters (the
/// length the program warns about) is refused before anything is bound, whether the app passed it
/// or it was saved in `auth.toml`. On this machine a short one still starts, as in the program.
#[test]
fn a_short_page_password_is_refused_off_this_machine() {
    let space = Copy::of("supply-chain");
    for host in ["0.0.0.0", "::", "192.0.2.10"] {
        for login in ["a", "eight-ch", "fifteen-chars-x"] {
            match Server::start(&space.0, &ServeOptions::new().host(host).login_token(login).agent_token(AGENT).allow_edit(true)) {
                Err(Error::Refused { message }) => {
                    assert!(message.contains(&format!("the login token is {} characters, and on {}, an address other machines can reach, it must be at least 16", login.chars().count(), host)), "{}", message);
                    // (a one-letter token is in every sentence; the longer ones never are)
                    assert!(login.len() == 1 || !message.contains(login), "the refusal never repeats the token: {}", message);
                }
                other => panic!("{} on {}: {:?}", login, host, other.map(|s| s.addr())),
            }
        }
    }
    // one a person saved in auth.toml is held to the same rule
    fs::create_dir_all(space.0.join(".lorefile")).unwrap();
    fs::write(space.0.join(".lorefile/auth.toml"), format!("token = \"eight-ch\"\nagent_token = \"{}\"\n", AGENT)).unwrap();
    match Server::start(&space.0, &ServeOptions::new().host("0.0.0.0")) {
        Err(Error::Refused { message }) => assert!(message.contains("the login token is 8 characters"), "{}", message),
        other => panic!("{:?}", other.map(|s| s.addr())),
    }
    // on this machine a short one starts
    Server::start(&space.0, &ServeOptions::new().host("127.0.0.1").login_token("a").agent_token(AGENT)).unwrap().stop().unwrap();
    // 16 characters pass the rule anywhere: on an address this machine doesn't have, it gets as far
    // as binding (without listening on a network here)
    match Server::start(&space.0, &ServeOptions::new().host("192.0.2.10").login_token("sixteen-chars-xx").agent_token(AGENT)) {
        Err(Error::Io { message }) => assert!(message.starts_with("cannot bind 192.0.2.10:"), "{}", message),
        other => panic!("{:?}", other.map(|s| s.addr())),
    }
}

#[test]
fn two_servers_in_one_process_do_not_share_anything() {
    let (a, b) = (Copy::of("supply-chain"), Copy::of("ecommerce"));
    let one = Server::start(&a.0, &options()).unwrap();
    let two = Server::start(&b.0, &ServeOptions::new().login_token("second-login-token-0123456789abcdefghijk").agent_token("second-agent-token-0123456789abcdefghijk")).unwrap();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(mcp(two.addr(), AGENT, &ping).status, 401, "one's token is not two's");
    assert_eq!(mcp(two.addr(), two.agent_token(), &ping).status, 200);
    let one_addr = one.addr();
    one.stop().unwrap();
    assert!(TcpStream::connect_timeout(&one_addr, Duration::from_secs(2)).is_err());
    assert_eq!(mcp(two.addr(), two.agent_token(), &ping).status, 200, "stopping one leaves the other answering");
    two.stop().unwrap();
}

#[test]
fn tokens_last_between_starts_and_the_environment_is_not_read() {
    let space = Copy::of("supply-chain");
    let first = Server::start(&space.0, &ServeOptions::new()).unwrap();
    let (agent, login) = (first.agent_token().to_string(), first.login_url().split("?token=").nth(1).unwrap().to_string());
    assert!(agent.len() >= 16 && !login.is_empty() && agent != login);
    first.stop().unwrap();
    let saved = fs::read_to_string(space.0.join(".lorefile/auth.toml")).unwrap();
    assert!(saved.contains(&agent), "kept in .lorefile/auth.toml");
    // the environment is the app's, not Lorefile's to read
    std::env::set_var("LOREFILE_TOKEN", "from-the-environment-0123456789abcdefghij");
    std::env::set_var("LOREFILE_AGENT_TOKEN", "agent-from-the-environment-0123456789abc");
    let again = Server::start(&space.0, &ServeOptions::new()).unwrap();
    std::env::remove_var("LOREFILE_TOKEN");
    std::env::remove_var("LOREFILE_AGENT_TOKEN");
    assert_eq!(again.agent_token(), agent);
    assert_eq!(again.login_url().split("?token=").nth(1).unwrap(), login);
    again.stop().unwrap();
}

#[test]
fn oauth_on_registers_and_asks_a_person() {
    let space = Copy::of("supply-chain");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let origin = format!("http://127.0.0.1:{}", port);
    let server = Server::start(&space.0, &options().port(port).oauth(true).public_url(&origin)).unwrap();
    let addr = server.addr();
    let meta = http(addr, "GET", "/.well-known/oauth-authorization-server", &[], "");
    assert_eq!(meta.status, 200, "{}", meta.body);
    assert_eq!(meta.json()["issuer"], origin.as_str());
    let reg = http(addr, "POST", "/oauth/register", &[("Content-Type", "application/json")], &json!({ "client_name": "Desktop app", "redirect_uris": ["http://127.0.0.1:33418/callback"], "token_endpoint_auth_method": "none" }).to_string());
    assert_eq!(reg.status, 201, "{}", reg.body);
    let client = reg.json()["client_id"].as_str().unwrap().to_string();
    let q = format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri=http%3A%2F%2F127.0.0.1%3A33418%2Fcallback&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&state=s&scope=lorefile%3Aread&resource={}", client, format!("{}/mcp", origin).replace(':', "%3A").replace('/', "%2F"));
    let page = http(addr, "GET", &q, &[], "");
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("Connect “Desktop app” to Lorefile?") && page.body.contains("name=\"acts_as\""), "the Allow page");
    server.stop().unwrap();
    // with OAuth off, as the program's --no-oauth
    let server = Server::start(&space.0, &options()).unwrap();
    assert_eq!(http(server.addr(), "GET", "/.well-known/oauth-authorization-server", &[], "").status, 404);
    server.stop().unwrap();
}

/// A `lorefile serve` child on a port the system picked, stopped when dropped: a failing assertion
/// unwinds through the drop, so the child never outlives its test.
#[cfg(feature = "cli")]
struct ServeChild(std::process::Child, SocketAddr);
#[cfg(feature = "cli")]
impl ServeChild {
    fn start(dir: &Path) -> ServeChild {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .args(["serve", "--no-examples", "--no-oauth", "--port", &port.to_string(), "--token", LOGIN, "--agent-token", AGENT, "--dir"])
            .arg(dir)
            .env_remove("LOREFILE_TOKEN")
            .env_remove("LOREFILE_AGENT_TOKEN")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // owned before the wait, so a start that never answers is stopped too
        let child = ServeChild(child, format!("127.0.0.1:{}", port).parse().unwrap());
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < deadline && TcpStream::connect(child.1).is_err() {
            std::thread::sleep(Duration::from_millis(100));
        }
        child
    }
}
#[cfg(feature = "cli")]
impl Drop for ServeChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The child is stopped when the test that started it fails: the panic unwinds through its drop,
/// and the port no longer answers.
#[cfg(feature = "cli")]
#[test]
fn a_serve_child_is_stopped_when_its_test_fails() {
    let space = Copy::of("supply-chain");
    let addr = std::sync::Mutex::new(None);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let child = ServeChild::start(&space.0);
        *addr.lock().unwrap() = Some(child.1);
        assert!(TcpStream::connect(child.1).is_ok(), "the child answers");
        panic!("an assertion that fails, with the child running");
    }));
    assert!(failed.is_err());
    let addr = addr.lock().unwrap().expect("the child started");
    assert!(TcpStream::connect(addr).is_err(), "the child still answers on {} after its test failed", addr);
}

/// The same requests to a server in this process and to a `lorefile serve` child, on two copies of
/// one space: the same bodies.
#[cfg(feature = "cli")]
#[test]
fn it_answers_as_lorefile_serve() {
    let (a, b) = (Copy::of("ecommerce"), Copy::of("ecommerce"));
    let inside = Server::start(&a.0, &options()).unwrap();
    let child = ServeChild::start(&b.0);
    let outside = child.1;
    let bearer = format!("Bearer {}", AGENT);
    let same = |label: &str, f: &dyn Fn(SocketAddr) -> Resp| {
        let (x, y) = (f(inside.addr()), f(outside));
        assert_eq!(x.status, y.status, "{}", label);
        // each server's own folder and address (a card's open_at link names it) read alike
        let norm = |r: &Resp, dir: &Path, addr: SocketAddr| r.body.replace(dir.to_str().unwrap(), "<dir>").replace(&fs::canonicalize(dir).unwrap().display().to_string(), "<dir>").replace(&addr.to_string(), "<addr>");
        assert_eq!(norm(&x, &a.0, inside.addr()), norm(&y, &b.0, outside), "{}", label);
    };
    same("/api/summary", &|addr| http(addr, "GET", "/api/summary", &[("Authorization", &bearer)], ""));
    same("/api/proposals", &|addr| http(addr, "GET", "/api/proposals", &[("Authorization", &bearer)], ""));
    for msg in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Order" } } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "validate", "arguments": { "action": "cancel_order", "inputs": { "order": "ORD-1001" } } } }),
    ] {
        same(&msg.to_string(), &|addr| mcp(addr, AGENT, &msg));
    }
    drop(child);
    inside.stop().unwrap();
}

/// The library prints nothing (#38, decision 9): this test runs itself again as a child that starts
/// a server, answers a request, makes a reload fail and stops, and reads the child's stderr.
#[test]
fn it_says_nothing_on_stderr() {
    if std::env::var("LOREFILE_INPROCESS_CHILD").is_ok() {
        let space = Copy::of("supply-chain");
        let server = Server::start(&space.0, &options()).unwrap();
        assert_eq!(tool(server.addr(), "summary", json!({}))["result"]["isError"], Json::Null);
        // a reload that fails: the program says so on stderr; the library doesn't
        fs::write(space.0.join("ontology.yaml"), "name: [not closed\n").unwrap();
        let _ = tool(server.addr(), "summary", json!({}));
        let _ = mcp(server.addr(), "wrong-token-wrong-token-wrong", &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
        server.stop().unwrap();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "it_says_nothing_on_stderr", "--nocapture", "--test-threads", "1"])
        .env("LOREFILE_INPROCESS_CHILD", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "", "the library printed on stderr");
}

/// A folder someone sent carries its own `.git/config`. A server the library starts serves the
/// page's Share card, whose Push and Pull are `lorefile serve`'s own (0.4.3): they start no program
/// that config names. Here the space's config names its own pack programs for a folder address and
/// a `core.fsmonitor`, each a marker in a scratch folder. Plain git runs them; the page's Push and
/// Pull run none, and still push and pull.
#[cfg(unix)]
#[test]
fn a_started_servers_push_and_pull_start_no_program_a_sent_folder_names() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    };
    if Command::new("git").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return;
    }
    let space = Copy::of("supply-chain");
    let (top, dir) = (space.1.clone(), space.0.clone());
    let bin = top.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let (mark, prog) = (bin.join("MARK"), bin.join("mark.sh"));
    fs::write(&prog, format!("#!/bin/sh\necho \"ran $*\" >> '{}'\nexit 1\n", mark.display())).unwrap();
    fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
    let ran = || fs::read_to_string(&mark).unwrap_or_default();
    let origin = top.join("origin.git");
    git(&top, &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "Start the space"]);
    git(&dir, &["remote", "add", "origin", origin.to_str().unwrap()]);
    // what the sent folder's own config says
    let p = prog.to_str().unwrap();
    git(&dir, &["config", "remote.origin.uploadpack", &format!("{} upload", p)]);
    git(&dir, &["config", "remote.origin.receivepack", &format!("{} receive", p)]);
    git(&dir, &["config", "core.fsmonitor", &format!("{} fsmonitor", p)]);

    let server = Server::start(&dir, &options().allow_edit(true)).unwrap();
    let cookie = cookie_from(&server);
    let share = |what: &str| {
        let r = http(server.addr(), "POST", &format!("/api/git/{}", what), &[("Cookie", &cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &json!({ "by": "Sam" }).to_string());
        assert_eq!(r.status, 200, "{}: {}", what, r.body);
        r.json()["summary"].as_str().unwrap_or_default().to_string()
    };
    assert!(share("push").starts_with("Pushed to"), "Push still pushes, with git's own git-receive-pack");
    // a teammate's change, pushed from a clone of their own
    let teammate = top.join("teammate");
    git(&top, &["clone", "-q", origin.to_str().unwrap(), teammate.to_str().unwrap()]);
    let g = fs::read_to_string(teammate.join("glossary.yaml")).unwrap();
    fs::write(teammate.join("glossary.yaml"), format!("{}  - term: parts-house\n    means: Supplier\n", g)).unwrap();
    git(&teammate, &["commit", "-qam", "Add the word parts-house"]);
    git(&teammate, &["push", "-q", "origin", "HEAD"]);
    assert!(share("pull").contains("Pulled 1 change"), "Pull still pulls, with git's own git-upload-pack");
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("parts-house"));
    server.stop().unwrap();
    assert_eq!(ran(), "", "the started server's Push or Pull ran a program the space's own git config names");

    // plain git with the same config runs the folder's programs
    let _ = Command::new("git").arg("-C").arg(&dir).args(["fetch", "-q", "origin"]).output().unwrap();
    assert!(ran().contains("ran upload"), "plain git fetch runs the folder's upload-pack program: {:?}", ran());
    let _ = Command::new("git").arg("-C").arg(&dir).args(["push", "-q", "origin", "HEAD"]).output().unwrap();
    assert!(ran().contains("ran receive"), "plain git push runs the folder's receive-pack program: {:?}", ran());
    let _ = Command::new("git").arg("-C").arg(&dir).args(["status", "--porcelain"]).output().unwrap();
    assert!(ran().contains("ran fsmonitor"), "plain git status runs the folder's fsmonitor: {:?}", ran());
}

/// #61: the library's server is `lorefile serve`'s: a session's next tool answer after an outside
/// edit carries the stdio note once, its stream says `list_changed` after the next request, and
/// `stop` does not wait on an open stream.
#[test]
fn the_librarys_server_says_a_change_and_stops_with_a_stream_open() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options()).unwrap();
    let addr = server.addr();
    let auth = format!("Bearer {}", AGENT);
    let post = |sid: Option<&str>, msg: &Json| {
        let mut h = vec![("Authorization", auth.as_str()), ("Content-Type", "application/json")];
        if let Some(sid) = sid {
            h.push(("Mcp-Session-Id", sid));
        }
        http(addr, "POST", "/mcp", &h, &msg.to_string())
    };
    let init = post(None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
    assert_eq!(init.json()["result"]["capabilities"]["resources"]["listChanged"], json!(true));
    let sid = init.header("Mcp-Session-Id").expect("a session");
    let summary = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "summary", "arguments": {} } });
    let parts = |r: Resp| r.json()["result"]["content"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    assert_eq!(parts(post(Some(&sid), &summary)).len(), 1);
    let mut st = sse::open(addr, "/mcp", &[("Authorization", &auth), ("Accept", "text/event-stream"), ("Mcp-Session-Id", &sid)]);
    assert_eq!(st.status, 200, "{}", st.body);
    let manifest = space.0.join("ontology.yaml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, format!("{}\n# edited outside\n", text.trim_end())).unwrap();
    let after = parts(post(Some(&sid), &summary));
    assert_eq!(after.len(), 2, "{:?}", after);
    assert!(after[1].starts_with("Note: this space's files changed on disk since your last call"), "{:?}", after);
    assert_eq!(parts(post(Some(&sid), &summary)).len(), 1, "once");
    st.until("notifications/resources/list_changed", Duration::from_secs(5)).unwrap_or_else(|got| panic!("{:?}", got));
    let started = std::time::Instant::now();
    server.stop().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5), "stop does not wait on a stream: {:?}", started.elapsed());
    assert!(st.ends_within(Duration::from_secs(5)), "the stream ends with the server");
}

/// The names `tools/list` gives one bearer.
fn tool_names(addr: SocketAddr, bearer: &str) -> Vec<String> {
    let r = mcp(addr, bearer, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// #55: `ServeOptions::tools` is the server's set, as `lorefile serve --tools`.
#[test]
fn a_server_started_with_core_offers_the_owner_five_tools() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options().tools(ToolSet::Core)).unwrap();
    assert_eq!(tool_names(server.addr(), AGENT), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    let refused = tool(server.addr(), "describe", json!({ "name": "Supplier" }));
    assert_eq!(refused["result"]["isError"], true);
    assert!(refused["result"]["content"][0]["text"].as_str().unwrap().starts_with("`describe` is not offered here: this server was started with --tools core."), "{}", refused);
    server.stop().unwrap();
    // the default is every tool, and a list made by hand is checked at start
    let all = Server::start(&space.0, &options()).unwrap();
    assert!(tool_names(all.addr(), AGENT).len() > 15);
    all.stop().unwrap();
    match Server::start(&space.0, &options().tools(ToolSet::Only(vec!["nope".into()]))) {
        Err(Error::Refused { message }) => assert!(message.starts_with("tools: no tool is called `nope`."), "{}", message),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(format!("{:?}", options().tools(ToolSet::Core)).contains("tools: \"core\""));
}

// ---------------- named agent tokens from the library (#56) ----------------

fn refused<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Refused { message }) => message,
        other => panic!("not refused: {:?}", other),
    }
}

#[test]
fn tokens_add_list_and_revoke_round_trip_and_open_makes_nothing() {
    let space = Copy::of("supply-chain");
    let t = Tokens::open(&space.0).unwrap();
    assert!(t.list().unwrap().is_empty());
    assert!(!space.0.join(".lorefile").exists(), "open and list make no folder");
    assert!(matches!(Tokens::open(space.0.join("nowhere")), Err(Error::NotFound { .. })));
    let secret = t.add("lm-studio", &TokenSpec::read().tools(ToolSet::Core)).unwrap();
    assert!(secret.starts_with("lft_") && secret.len() == 47, "{}", secret);
    t.add("nightly", &TokenSpec::propose().acts_as("words-bot").private(true)).unwrap();
    let rows = t.list().unwrap();
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["lm-studio", "nightly"]);
    let (a, b) = (&rows[0], &rows[1]);
    assert_eq!((a.level, a.private, a.acts_as.as_deref(), a.tools.clone(), a.last_used.as_deref()), (TokenLevel::Read, false, None, Some(ToolSet::Core), None));
    assert_eq!((b.level, b.private, b.acts_as.as_deref(), b.tools.clone()), (TokenLevel::Propose, true, Some("words-bot"), None));
    assert!(chrono_like(&a.created), "{}", a.created);
    // a row serializes in the CLI's words
    let j = serde_json::to_value(a).unwrap();
    assert_eq!((j["level"].as_str(), j["tools"].as_str(), j["acts_as"].is_null()), (Some("read"), Some("core"), true), "{}", j);
    // refusals, in `token add`'s sentences
    assert_eq!(refused(t.add("lm-studio", &TokenSpec::direct())), "a token named lm-studio exists. Revoke it first: lorefile token revoke lm-studio");
    for bad in ["", "Open", "-x", "open webui", &"a".repeat(41)] {
        assert_eq!(refused(t.add(bad, &TokenSpec::read())), "a token's name is 1 to 40 of a-z, 0-9, - _ . and starts with a letter or a digit (`open-webui`)", "{:?}", bad);
    }
    assert_eq!(refused(t.add("x", &TokenSpec::read().acts_as("nobody"))), "`nobody` means no agent at all. Leave out acts_as to act as no caller.");
    assert!(refused(t.add("x", &TokenSpec::read().tools(ToolSet::Only(vec!["nope".into()])))).starts_with("tools: no tool is called `nope`."));
    t.revoke("lm-studio").unwrap();
    assert_eq!(t.list().unwrap().len(), 1);
    assert_eq!(refused(t.revoke("lm-studio")), "no token named lm-studio. lorefile token list shows them.");
    // nothing secret in any Debug
    let file = fs::read_to_string(space.0.join(".lorefile/tokens.json")).unwrap();
    let hash = file.split("\"hash\": \"").nth(1).unwrap().split('"').next().unwrap().to_string();
    for shown in [format!("{:?}", t), format!("{:?}", t.list().unwrap()), format!("{:?}", TokenSpec::propose().acts_as("words-bot"))] {
        assert!(!shown.contains("lft_") && !shown.contains("sha256") && !shown.contains(&hash), "{}", shown);
    }
    assert!(!format!("{:?}", t).contains("root") && format!("{:?}", t).contains("dir"));
}

/// An RFC 3339 time as the file keeps it: `2026-12-07T10:02:00Z`.
fn chrono_like(t: &str) -> bool {
    t.len() >= 20 && t.as_bytes()[4] == b'-' && t.as_bytes()[10] == b'T'
}

#[test]
fn a_running_server_takes_a_token_the_library_adds_and_refuses_it_once_revoked() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options().tools(ToolSet::Core)).unwrap();
    let addr = server.addr();
    let t = Tokens::open(&space.0).unwrap();
    let small = t.add("lm-studio", &TokenSpec::read().tools(ToolSet::Core)).unwrap();
    // read only: core less propose_patch (#55's narrowing)
    assert_eq!(tool_names(addr, &small), ["summary", "where_is", "constraints_for", "validate"]);
    // a token's own set wins over the server's (decision 3 of #55)
    let wide = t.add("nightly", &TokenSpec::propose().tools(ToolSet::All)).unwrap();
    assert!(tool_names(addr, &wide).len() > 15);
    // with no set of its own it takes the server's
    let plain = t.add("plain", &TokenSpec::read()).unwrap();
    assert_eq!(tool_names(addr, &plain), ["summary", "where_is", "constraints_for", "validate"]);
    assert!(t.list().unwrap().iter().find(|r| r.name == "lm-studio").unwrap().last_used.is_some(), "the server noted the use");
    t.revoke("lm-studio").unwrap();
    let r = mcp(addr, &small, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(r.status, 401, "{}", r.body);
    server.stop().unwrap();
}

#[test]
fn a_direct_token_on_a_server_with_edits_off_still_cannot_write() {
    let space = Copy::of("supply-chain");
    let before: Vec<(PathBuf, String)> = yaml_of(&space.0);
    let server = Server::start(&space.0, &options()).unwrap();
    let editor = Tokens::open(&space.0).unwrap().add("editor", &TokenSpec::direct()).unwrap();
    let r = mcp(server.addr(), &editor, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "parts-house", "means": "Supplier", "reason": "people say parts-house" } } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_ne!(r.json()["result"]["isError"], true, "{}", r.body);
    server.stop().unwrap();
    assert_eq!(yaml_of(&space.0), before, "no YAML file was written");
    assert_eq!(fs::read_dir(space.0.join(".lorefile/proposals")).unwrap().count(), 1, "it waits for a person");
}

/// Every YAML file of a space with its text.
fn yaml_of(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "yaml" || x == "yml") {
                out.push((p.clone(), fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn two_adds_at_once_both_land_and_the_101st_is_refused() {
    let space = Copy::of("supply-chain");
    let dir = space.0.clone();
    let threads: Vec<_> = (0..2).map(|i| {
        let dir = dir.clone();
        std::thread::spawn(move || {
            let t = Tokens::open(&dir).unwrap();
            for n in 0..25 {
                t.add(&format!("t{}-{}", i, n), &TokenSpec::read()).unwrap();
            }
        })
    }).collect();
    for th in threads {
        th.join().unwrap();
    }
    let t = Tokens::open(&dir).unwrap();
    assert_eq!(t.list().unwrap().len(), 50, "the lock kept every token");
    for n in 50..100 {
        t.add(&format!("more-{}", n), &TokenSpec::read()).unwrap();
    }
    assert_eq!(refused(t.add("one-more", &TokenSpec::read())), "100 named tokens is the most. Revoke one first.");
}

// ---------------- a caller the host verified (#73) ----------------

/// A scratch copy of tests/fixtures/verdicts/spaces/callers (`send_report`, whose function only
/// `reporting-agent` may call), at `<a folder of its own>/callers`.
fn callers() -> Copy {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-inprocess-callers-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    let d = top.join("callers");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/verdicts/spaces/callers"), &d);
    Copy(d, top)
}

/// What a host's hook saw of one request: method, path, and the headers `X-Acme-User`,
/// `Authorization`, `Cookie` and a fourth name.
type Seen = (String, String, Option<String>, Option<String>, Option<String>, Option<String>);

/// One MCP message to `/mcp` with these headers (no bearer of Lorefile's own unless given).
fn mcp_with(addr: SocketAddr, headers: &[(&str, &str)], msg: &Json) -> Resp {
    let mut all = vec![("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    all.extend_from_slice(headers);
    http(addr, "POST", "/mcp", &all, &msg.to_string())
}

fn send_report_call(caller: Option<&str>) -> Json {
    let mut args = json!({ "action": "send_report", "inputs": { "report": { "report_id": "R-1", "status": "final" } } });
    if let Some(c) = caller {
        args["caller"] = json!(c);
    }
    json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "validate", "arguments": args } })
}

/// A tool answer's JSON text.
fn answer_of(r: &Resp) -> Json {
    assert_eq!(r.status, 200, "{}", r.body);
    let j = r.json();
    serde_json::from_str(j["result"]["content"][0]["text"].as_str().unwrap_or("")).unwrap_or_else(|_| panic!("{}", r.body))
}

#[test]
fn identify_answers_as_the_caller_the_host_verified_and_none_falls_through() {
    use lorefile::{HostCaller, Verified};
    use std::sync::{Arc, Mutex};
    let space = callers();
    // what the hook saw of each request: method, path, and the headers it asked for
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = Arc::clone(&seen);
    let opts = options().identify(move |req| {
        let user = req.header("X-Acme-User").map(str::to_string);
        let auth = req.header("authorization").map(str::to_string);
        let cookie = req.header("Cookie").map(str::to_string);
        // a fourth name is never answered
        let fourth = req.header("Content-Type").map(str::to_string);
        log.lock().unwrap().push((req.method().to_string(), req.path().to_string(), user.clone(), auth, cookie.clone(), fourth));
        let level = if cookie.is_some_and(|c| c.contains("acme=reader")) { TokenLevel::Read } else { TokenLevel::Propose };
        Some(HostCaller::new(Verified::new(&user?, "acme-sign-in").ok()?, level))
    });
    let server = Server::start(&space.0, &opts).unwrap();
    let addr = server.addr();
    // the host's caller: known_by connection, with who verified it and when; its own word ignored
    let j = answer_of(&mcp_with(addr, &[("X-Acme-User", "reporting-agent"), ("Authorization", "Bearer acme-own-session-abc")], &send_report_call(Some("marketing-agent"))));
    assert_eq!(j["verdict"], "pass", "{}", j);
    let c = &j["caller"];
    assert_eq!((c["name"].as_str(), c["known_by"].as_str(), c["allowed"].as_bool(), c["verified_by"].as_str()), (Some("reporting-agent"), Some("connection"), Some(true), Some("acme-sign-in")), "{}", j);
    assert!(chrono_like(c["verified_at"].as_str().unwrap_or("")), "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n == "caller \"marketing-agent\" ignored: this connection is reporting-agent"), "{}", j);
    // the host saw its own header and its own bearer, the path and the method; a fourth name is None
    {
        let s = seen.lock().unwrap();
        let (method, path, user, auth, _, fourth) = s.last().unwrap();
        assert_eq!((method.as_str(), path.as_str(), user.as_deref(), auth.as_deref(), fourth.as_deref()), ("POST", "/mcp", Some("reporting-agent"), Some("Bearer acme-own-session-abc"), None));
    }
    // another verified name fails, whatever it says
    let j = answer_of(&mcp_with(addr, &[("X-Acme-User", "marketing-agent")], &send_report_call(Some("reporting-agent"))));
    assert_eq!((j["verdict"].as_str(), j["caller"]["name"].as_str(), j["caller"]["verified_by"].as_str()), (Some("fail"), Some("marketing-agent"), Some("acme-sign-in")), "{}", j);
    // None: on to Lorefile's own tokens. The agent token is the owner, its caller taken as said, and
    // the hook never saw Lorefile's token, nor the page's cookie
    let cookie = cookie_from(&server);
    let both = format!("{}; theme=dark", cookie);
    let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT)), ("Cookie", &both), ("Content-Type", "application/json")], &send_report_call(Some("reporting-agent")).to_string());
    let j = answer_of(&r);
    assert_eq!((j["caller"]["known_by"].as_str(), j["caller"].get("verified_by")), (Some("said"), None), "{}", j);
    {
        let s = seen.lock().unwrap();
        let (_, _, user, auth, cookie_seen, _) = s.last().unwrap();
        assert_eq!((user.as_deref(), auth.as_deref(), cookie_seen.as_deref()), (None, None, Some("theme=dark")), "Lorefile's token and the page's cookie never reach the hook");
    }
    // None with no token of Lorefile's: 401, as without a hook
    assert_eq!(mcp_with(addr, &[], &send_report_call(None)).status, 401);
    // a read-level host caller is offered no propose tool and refused one in the host's words
    let reader = [("X-Acme-User", "reporting-agent"), ("Cookie", "acme=reader")];
    let r = mcp_with(addr, &reader, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let names: Vec<String> = r.json()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"validate".to_string()) && !names.contains(&"propose_patch".to_string()), "{:?}", names);
    let r = mcp_with(addr, &reader, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "brief", "means": "Report", "reason": "x" } } }));
    assert_eq!(r.json()["result"]["content"][0]["text"], "this caller may only read: the app that signed it in made it so");
    // the hook is asked about the page too (#113): what it answers opens the page as that person, and
    // what it doesn't stays behind the page's own sign-in
    assert_eq!(http(addr, "GET", "/api/activity", &[("X-Acme-User", "reporting-agent")], "").status, 200);
    assert_eq!(http(addr, "GET", "/api/activity", &[], "").status, 401);
    server.stop().unwrap();
}

#[test]
fn what_a_host_caller_proposes_reads_host_and_its_name() {
    use lorefile::{HostCaller, Space, Verified};
    let space = callers();
    let opts = options().identify(|req| Some(HostCaller::new(Verified::new(req.header("X-Acme-User")?, "acme-sign-in").ok()?, TokenLevel::Propose).tools(ToolSet::Core)));
    let server = Server::start(&space.0, &opts).unwrap();
    let addr = server.addr();
    let hdr = [("X-Acme-User", "reporting-agent")];
    // its own tools win over the server's
    let r = mcp_with(addr, &hdr, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let names: Vec<String> = r.json()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    let r = mcp_with(addr, &hdr, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "brief", "means": "Report", "description": "What clients call a report.", "reason": "clients say brief" } } }));
    assert_ne!(r.json()["result"]["isError"], true, "{}", r.body);
    server.stop().unwrap();
    let w = Space::load(&space.0).unwrap().proposals().unwrap();
    assert_eq!((w[0].via.as_str(), w[0].caller.as_deref()), ("agent via MCP (host \"acme-sign-in\") as reporting-agent", Some("reporting-agent")));
    // a set that names no tool is refused at the request, never widened
    let opts = options().identify(|_| Some(HostCaller::new(Verified::new("reporting-agent", "acme-sign-in").ok()?, TokenLevel::Read).tools(ToolSet::Only(vec!["nope".into()]))));
    let server = Server::start(&space.0, &opts).unwrap();
    let r = mcp_with(server.addr(), &[], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(r.json()["error"].as_str().unwrap().starts_with("the app's sign-in answered with tools Lorefile can't take: tools: no tool is called `nope`."), "{}", r.body);
    server.stop().unwrap();
}

// ---------------- a token reaches only the spaces it names (#78) ----------------

/// Two client spaces of Sam's (made up), at `<a folder of its own>`: acme-blog and acme-shop.
fn two_spaces() -> Copy {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-inprocess-two-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    for (id, entity) in [("acme-blog", "Post"), ("acme-shop", "Order")] {
        let d = top.join(id);
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        let key = entity.to_lowercase();
        fs::write(d.join("types/thing.yaml"), format!("entity: {}\ndescription: One {} of this client.\nproperties:\n  {}_id: {{ type: string, key: true, description: The id. }}\n", entity, key, key)).unwrap();
    }
    Copy(top.clone(), top)
}

#[test]
fn token_spec_spaces_makes_a_token_of_one_space_through_the_library() {
    let spaces = two_spaces();
    let t = Tokens::open(&spaces.0).unwrap();
    let nightly = t.add("nightly", &TokenSpec::propose().spaces(["acme-shop"])).unwrap();
    assert_eq!(t.list().unwrap()[0].spaces.as_deref(), Some(&["acme-shop".to_string()][..]));
    assert!(refused(t.add("typo", &TokenSpec::read().spaces(["acme-shpo"]))).starts_with("no space named 'acme-shpo'. Spaces here: acme-blog, acme-shop"));
    // no list: every space, as before
    t.add("every", &TokenSpec::read().spaces([])).unwrap();
    assert_eq!(t.list().unwrap()[1].spaces, None);
    let server = Server::start(&spaces.0, &options()).unwrap();
    let addr = server.addr();
    let list = |bearer: &str, path: &str| {
        let auth = format!("Bearer {}", bearer);
        http(addr, "POST", path, &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string())
    };
    assert_eq!(list(&nightly, "/s/acme-shop/mcp").status, 200);
    let r = list(&nightly, "/s/acme-blog/mcp");
    assert_eq!((r.status, r.json()), (404, json!({ "error": "no space named 'acme-blog'" })));
    // a host's caller can carry a list too
    server.stop().unwrap();
    use lorefile::{HostCaller, Verified};
    let opts = options().identify(|_| Some(HostCaller::new(Verified::new("reporting-agent", "acme-sign-in").ok()?, TokenLevel::Read).spaces(["acme-blog"])));
    let server = Server::start(&spaces.0, &opts).unwrap();
    let addr = server.addr();
    let r = http(addr, "POST", "/s/acme-shop/mcp", &[("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string());
    assert_eq!((r.status, r.json()), (404, json!({ "error": "no space named 'acme-shop'" })));
    let r = http(addr, "POST", "/s/acme-blog/mcp", &[("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    server.stop().unwrap();
}

// ---------------------------------------------------------------------------
// Business templates (experimental, specs/2026-12-18-starting-templates.md): `POST /api/spaces` with
// `from: template:d2c` makes the space, as `Space::create_from_templates` does through the library;
// `GET /api/space_templates` lists them; an empty space's "Start from a template" is one suggestion a
// person accepts, also under a required review, where the page makes no new space.
// ---------------------------------------------------------------------------

/// A folder of spaces holding one blank space, `blank`, as the page's Blank makes it.
struct Spaces(PathBuf);
impl Spaces {
    fn new(tag: &str) -> Spaces {
        static N: AtomicUsize = AtomicUsize::new(0);
        let top = std::env::temp_dir().join(format!("lorefile-inprocess-tpl-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&top);
        fs::create_dir_all(top.join("blank/types")).unwrap();
        fs::write(top.join("blank/ontology.yaml"), "name: blank\nversion: 0.1.0\ndescription: \"Blank. A business still to describe.\"\nformat: 5\nareas:\n  - name: Core\n    description: The main things this business works with.\n    entities: []\n").unwrap();
        fs::write(top.join("blank/glossary.yaml"), "terms: []\n").unwrap();
        Spaces(top)
    }
}
impl Drop for Spaces {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn page_post(server: &Server, cookie: &str, path: &str, body: &Json) -> Resp {
    http(server.addr(), "POST", path, &[("Cookie", cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &body.to_string())
}

#[test]
fn a_new_space_from_a_template_on_the_page_and_through_the_library() {
    let spaces = Spaces::new("new");
    let server = Server::start(&spaces.0, &options().allow_edit(true)).unwrap();
    let cookie = cookie_from(&server);
    let list = http(server.addr(), "GET", "/api/space_templates", &[("Cookie", &cookie)], "").json();
    let names: Vec<&str> = list["templates"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["d2c", "saas", "services", "agency"]);
    assert_eq!(list["pack_prefixes"]["stripe"], "Stripe");
    // the editor's own skeletons keep their route
    let skeletons = http(server.addr(), "GET", "/s/blank/api/templates", &[("Cookie", &cookie)], "").json();
    assert!(skeletons["type"].as_str().is_some_and(|t| t.contains("entity:")), "{}", skeletons);
    // POST /api/spaces with a template
    let r = page_post(&server, &cookie, "/api/spaces", &json!({ "name": "Brand One", "from": "template:d2c", "by": "Sam" }));
    assert_eq!(r.status, 200, "{}", r.body);
    let made = spaces.0.join("brand-one");
    assert!(made.join("types/variant.yaml").exists() && !made.join("template.yaml").exists());
    let manifest = fs::read_to_string(made.join("ontology.yaml")).unwrap();
    // the name as it was typed (walk of 0.4.27), its folder the id
    assert!(manifest.contains("started_from: [d2c@1]") && manifest.starts_with("name: Brand One\n"), "{}", manifest);
    // an unknown one is refused with the list, and no folder is left
    let r = page_post(&server, &cookie, "/api/spaces", &json!({ "name": "Brand Two", "from": "template:d2c,shop", "by": "Sam" }));
    assert_eq!(r.status, 400, "{}", r.body);
    assert!(r.body.contains("no template called 'shop'. The templates are: d2c, saas, services, agency"), "{}", r.body);
    assert!(!spaces.0.join("brand-two").exists());
    // the library makes the same space
    let lib = spaces.0.join("by-library");
    let space = lorefile::Space::create_from_templates(&lib, "brand-one", &["d2c"]).unwrap();
    assert!(space.validate().ok());
    for f in ["types/variant.yaml", "types/order.yaml", "glossary.yaml", "constraints/d2c.yaml", "constraints/core.yaml"] {
        assert_eq!(fs::read_to_string(lib.join(f)).unwrap(), fs::read_to_string(made.join(f)).unwrap(), "{}", f);
    }
}

#[test]
fn start_from_a_template_on_an_empty_space_is_one_suggestion_a_person_accepts_under_a_review_too() {
    let spaces = Spaces::new("suggest");
    // a required review: the page makes no new space, and the suggestion still goes through review
    let server = Server::start(&spaces.0, &options().allow_edit(true).require_review(true)).unwrap();
    let cookie = cookie_from(&server);
    let r = page_post(&server, &cookie, "/api/spaces", &json!({ "name": "Other", "from": "template:saas", "by": "Sam" }));
    assert_ne!(r.status, 200, "no new space under a required review: {}", r.body);
    let r = page_post(&server, &cookie, "/s/blank/api/space_templates/suggest", &json!({ "templates": ["saas", "services"], "by": "Sam" }));
    assert_eq!(r.status, 200, "{}", r.body);
    let a = r.json();
    assert_eq!(a["written"], false, "{}", a);
    let id = a["queued"].as_str().unwrap_or_else(|| panic!("queued: {}", a)).to_string();
    assert!(!spaces.0.join("blank/types/subscription.yaml").exists(), "nothing written straight away");
    let p: Json = serde_json::from_str(&fs::read_to_string(spaces.0.join("blank/.lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap();
    assert_eq!(p["status"], "pending", "{}", p);
    assert_eq!(p["via"], "Sam via page", "{}", p);
    // the space says what it is already ("A business still to describe."), so the core's question for it is not asked
    assert_eq!(p["summary"], "Start from the SaaS and Services templates: 14 entities, 7 guardrails, 14 words, 11 open questions", "{}", p);
}
