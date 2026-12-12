//! `lorefile::Host` (#117): many spaces in one process, each answered with no port and no thread of its own.
//! A request handed to a host is answered as the same request sent to a `Server` on the same space is, byte
//! for byte, apart from what a connection adds (`Date`, `Server`, `Content-Length`) and the page cookie's
//! name, which ends with the port on a server. Every space here is a copy of a shipped example in a folder
//! of its own, so two copies answer alike.
#![cfg(feature = "serve")]

use lorefile::{Ask, Error, Host, HostCaller, ServeOptions, Server, TokenLevel, Verified};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const LOGIN: &str = "host-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "host-test-agent-token-0123456789abcdefghijklmn";

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
            // with the source's time, as macOS's copy keeps it and Linux's doesn't: a space's version reads it
            let when = fs::metadata(e.path()).unwrap().modified().unwrap();
            fs::File::options().write(true).open(dst.join(&name)).unwrap().set_modified(when).unwrap();
        }
    }
}

/// A scratch copy of a shipped example at `<a folder of its own>/shop`, removed when dropped.
struct Copy(PathBuf, PathBuf);
impl Copy {
    fn of(example: &str) -> Copy {
        static N: AtomicUsize = AtomicUsize::new(0);
        let top = std::env::temp_dir().join(format!("lorefile-host-{}-{}-{}", example, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&top);
        let d = top.join("shop");
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example), &d);
        Copy(d, top)
    }
}
impl Copy {
    /// A space `make` writes at `<a folder of its own>/shop`.
    fn made(make: &dyn Fn(&Path)) -> Copy {
        static N: AtomicUsize = AtomicUsize::new(0);
        let top = std::env::temp_dir().join(format!("lorefile-host-made-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&top);
        let d = top.join("shop");
        fs::create_dir_all(&d).unwrap();
        make(&d);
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

/// An answer, from either side: the status, Lorefile's own headers and the body.
#[derive(Debug, PartialEq)]
struct Got {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Got {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// What a connection adds to an answer, which a host's reply leaves to the app's own server.
const THE_CONNECTIONS: [&str; 5] = ["Date", "Server", "Content-Length", "Connection", "Transfer-Encoding"];

/// One raw HTTP/1.1 request to a server.
fn to_server(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Got {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, body.len());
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
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers = head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, _)| !THE_CONNECTIONS.iter().any(|c| c.eq_ignore_ascii_case(k))).collect();
    let mut body = bytes[at..].to_vec();
    // a long answer comes in chunks: put back together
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
    Got { status, headers, body: String::from_utf8_lossy(&body).into_owned() }
}

/// The same request, handed to a host.
fn to_host(host: &Host, space: &str, dir: &Path, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Got {
    let mut ask = Ask::new(method, path);
    for (k, v) in headers {
        ask = ask.header(k, v);
    }
    let ask = ask.header("Content-Length", &body.len().to_string()).peer("127.0.0.1".parse().unwrap()).body(Some(body.len() as u64), std::io::Cursor::new(body.as_bytes().to_vec()));
    let reply = host.answer(space, dir, None, ask).unwrap();
    let (status, headers, length) = (reply.status, reply.headers.clone(), reply.body_length());
    let mut body = String::new();
    reply.into_reader().read_to_string(&mut body).unwrap();
    assert_eq!(length, Some(body.len() as u64));
    Got { status, headers, body }
}

/// What differs between two copies and two transports and nothing else: the folders' paths, the name of
/// the page's cookie (a server's ends with its port, a host's with a mark of the space), and a space's
/// version, a fingerprint that reads its files' times, which two copies share on some systems only.
fn same_words(mut g: Got, dir: &Path, cookie: &str) -> Got {
    let version = regex::Regex::new(r#""version":"[0-9a-f]{8,}""#).unwrap();
    g.body = version.replace_all(&g.body, r#""version":"<version>""#).into_owned();
    let shown = |p: &Path| [p.display().to_string(), fs::canonicalize(p).map(|c| c.display().to_string()).unwrap_or_default()];
    for p in shown(dir).into_iter().chain(shown(dir.parent().unwrap())).filter(|p| !p.is_empty()) {
        g.body = g.body.replace(&p, "<dir>");
        for (_, v) in g.headers.iter_mut() {
            *v = v.replace(&p, "<dir>");
        }
    }
    for (k, v) in g.headers.iter_mut() {
        *v = v.replace(cookie, "lorefile-*");
        if k.eq_ignore_ascii_case("Mcp-Session-Id") {
            *v = "<session>".into();
        }
    }
    g.body = g.body.replace(cookie, "lorefile-*");
    g
}

/// A server on one copy, a host on another, and the cookie name of each.
struct Pair {
    a: Copy,
    b: Copy,
    server: Server,
    host: Host,
}

impl Pair {
    fn of(example: &str, options: &ServeOptions) -> Pair {
        Pair::on(Copy::of(example), Copy::of(example), options)
    }

    fn on(a: Copy, b: Copy, options: &ServeOptions) -> Pair {
        let server = Server::start(&a.0, options).unwrap();
        Pair { a, b, server, host: Host::new(options) }
    }

    /// One request to both: the same answer, which is returned.
    fn both(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Got {
        let host_name = format!("127.0.0.1:{}", self.server.addr().port());
        let mut all = vec![("Host", host_name.as_str())];
        all.extend_from_slice(headers);
        let from_server = to_server(self.server.addr(), method, path, &all, body);
        let from_host = to_host(&self.host, "shop", &self.b.0, method, path, &all, body);
        let server_cookie = format!("lorefile-{}", self.server.addr().port());
        let host_cookie = from_host.header("Set-Cookie").and_then(|c| c.split('=').next()).map(str::to_string).unwrap_or_else(|| "lorefile-unset".into());
        let (s, h) = (same_words(from_server, &self.a.0, &server_cookie), same_words(from_host, &self.b.0, &host_cookie));
        assert_eq!(s, h, "{} {}: the server's answer, then the host's", method, path);
        s
    }

    fn cookie(&self) -> String {
        let got = self.both("GET", &format!("/?token={}", LOGIN), &[], "");
        assert_eq!(got.status, 303, "{:?}", got);
        got.header("Set-Cookie").unwrap().split(';').next().unwrap().to_string()
    }
}

#[test]
fn the_page_its_api_and_mcp_answer_as_a_server_answers() {
    // a host opens no notification stream, so it answers as a server with streams off does
    let pair = Pair::of("supply-chain", &options().mcp_streams(false));
    assert_eq!(pair.both("GET", "/healthz", &[], "").status, 200);
    // turned away, then signed in with the link, then the page
    assert_eq!(pair.both("GET", "/", &[], "").status, 401);
    assert_eq!(pair.both("GET", "/api/spaces", &[], "").status, 401);
    let signed = pair.cookie();
    let value = signed.split_once('=').unwrap().1.to_string();
    // each side reads its own cookie name; the value is the same, made from the same login token
    let host_cookie = to_host(&pair.host, "shop", &pair.b.0, "GET", &format!("/?token={}", LOGIN), &[], "").header("Set-Cookie").unwrap().split(';').next().unwrap().to_string();
    let host_name = host_cookie.split('=').next().unwrap().to_string();
    let server_name = format!("lorefile-{}", pair.server.addr().port());
    let page = |path: &str, more: &[(&str, &str)], method: &str, body: &str| {
        let host_name_header = format!("127.0.0.1:{}", pair.server.addr().port());
        let (sc, hc) = (format!("{}={}", server_name, value), format!("{}={}", host_name, value));
        let mut s_headers = vec![("Host", host_name_header.as_str()), ("Cookie", sc.as_str()), ("X-Lorefile", "page")];
        let mut h_headers = vec![("Host", host_name_header.as_str()), ("Cookie", hc.as_str()), ("X-Lorefile", "page")];
        s_headers.extend_from_slice(more);
        h_headers.extend_from_slice(more);
        let s = same_words(to_server(pair.server.addr(), method, path, &s_headers, body), &pair.a.0, &server_name);
        let h = same_words(to_host(&pair.host, "shop", &pair.b.0, method, path, &h_headers, body), &pair.b.0, &host_name);
        assert_eq!(s, h, "{} {}: the server's answer, then the host's", method, path);
        s
    };
    let html = page("/", &[], "GET", "");
    assert_eq!(html.status, 200);
    assert!(html.body.contains("<html") || html.body.contains("<!doctype") || html.body.contains("<!DOCTYPE"), "{}", &html.body[..200.min(html.body.len())]);
    for path in ["/api/spaces", "/api/describe?name=Supplier", "/api/plane", "/api/areas", "/api/search?q=vendor", "/api/summary", "/api/rules", "/api/graph", "/api/proposals", "/api/storage", "/api/team"] {
        let got = page(path, &[], "GET", "");
        assert!(got.status == 200 || got.status == 404, "{}: {:?}", path, got);
    }
    assert_eq!(page("/s/shop/api/describe?name=Part", &[], "GET", "").status, 200);
    assert_eq!(page("/api/describe?name=Nobody", &[], "GET", "").status, 404);
    // edits are off: refused alike
    let refused = page("/api/patch", &[("Content-Type", "application/json")], "POST", r#"{"op":"set_type_description","type":"Supplier","text":"Who sells us parts."}"#);
    assert!(refused.status >= 400, "{:?}", refused);
    // a page on another site is answered alike
    page("/api/patch", &[("Origin", "https://elsewhere.example"), ("Content-Type", "application/json")], "POST", "{}");

    // /mcp, with the agent token
    let bearer = format!("Bearer {}", AGENT);
    let mcp = |msg: Json| pair.both("POST", "/mcp", &[("Authorization", &bearer), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
    let init = mcp(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "host-test" } } }));
    assert_eq!(init.status, 200, "{:?}", init);
    assert_eq!(init.header("Mcp-Session-Id"), Some("<session>"));
    assert_eq!(mcp(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).status, 200);
    let described = mcp(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Supplier" } } }));
    assert!(described.body.contains("Supplier"), "{:?}", described);
    // no token, a wrong one
    assert_eq!(pair.both("POST", "/mcp", &[("Content-Type", "application/json")], r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).status, 401);
    assert_eq!(pair.both("POST", "/mcp", &[("Authorization", "Bearer not-the-token-0123456789"), ("Content-Type", "application/json")], r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).status, 401);
    // the login token is the page's password, never /mcp's
    let login_bearer = format!("Bearer {}", LOGIN);
    let as_login = pair.both("POST", "/mcp", &[("Authorization", &login_bearer), ("Content-Type", "application/json")], r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
    assert_eq!(as_login.status, 401, "{:?}", as_login);
    pair.server.stop().unwrap();
}

#[test]
fn a_body_over_its_limit_is_refused_before_it_is_read() {
    let pair = Pair::of("supply-chain", &options());
    let host_name = format!("127.0.0.1:{}", pair.server.addr().port());
    let bearer = format!("Bearer {}", AGENT);
    // says 13 MB and sends nothing: a server refuses it at once
    let mut s = TcpStream::connect(pair.server.addr()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(s, "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", host_name, bearer, 13 * 1024 * 1024).unwrap();
    let mut head = [0u8; 12];
    s.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 413");
    drop(s);
    // and a host, which never reads it
    struct NeverRead;
    impl Read for NeverRead {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("the body of a request over its limit was read");
        }
    }
    let ask = Ask::new("POST", "/mcp").header("Host", &host_name).header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(13 * 1024 * 1024), NeverRead);
    let reply = pair.host.answer("shop", &pair.b.0, None, ask).unwrap();
    assert_eq!(reply.status, 413);
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    assert!(text.contains("larger than 12 MB"), "{}", text);
    // one turned away at the door is never read either
    let ask = Ask::new("POST", "/mcp").header("Host", &host_name).header("Content-Type", "application/json").body(Some(10), NeverRead);
    assert_eq!(pair.host.answer("shop", &pair.b.0, None, ask).unwrap().status, 401);
    // and one that says no length is read only up to its limit and a byte
    let ask = Ask::new("POST", "/api/check").header("Host", &host_name).header("Authorization", &bearer).body(None, std::io::repeat(b'x'));
    assert_eq!(pair.host.answer("shop", &pair.b.0, None, ask).unwrap().status, 413);
    pair.server.stop().unwrap();
}

/// A host opens no notification stream (it would hold a thread): it answers `GET /mcp` and `initialize` as
/// a server with streams off does (#116), byte for byte, whatever the options say.
#[test]
fn a_host_answers_as_a_server_with_streams_off() {
    let pair = Pair::of("supply-chain", &options().mcp_streams(false));
    let bearer = format!("Bearer {}", AGENT);
    let init = pair.both("POST", "/mcp", &[("Authorization", &bearer), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }).to_string());
    assert_eq!(init.status, 200);
    assert!(!init.body.contains("listChanged\":true"), "{}", init.body);
    let stream = |more: &[(&str, &str)]| {
        let mut h = vec![("Authorization", bearer.as_str()), ("Accept", "text/event-stream"), ("Mcp-Session-Id", "whatever")];
        h.extend_from_slice(more);
        pair.both("GET", "/mcp", &h, "")
    };
    let refused = stream(&[]);
    assert_eq!(refused.status, 405);
    assert_eq!(refused.header("Allow"), Some("POST, DELETE"));
    assert_eq!(stream(&[("Origin", "https://elsewhere.example")]).status, 403);
    assert_eq!(pair.both("GET", "/mcp", &[("Accept", "text/event-stream")], "").status, 401);
    pair.server.stop().unwrap();

    // a host given options with streams on still opens none, and says the same
    let space = Copy::of("supply-chain");
    let host = Host::new(&options());
    let ask = Ask::new("GET", "/mcp").header("Authorization", &bearer).header("Accept", "text/event-stream").header("Mcp-Session-Id", "whatever");
    let reply = host.answer("shop", &space.0, None, ask).unwrap();
    assert_eq!(reply.status, 405);
    assert!(reply.headers.iter().any(|(k, v)| k == "Allow" && v == "POST, DELETE"), "{:?}", reply.headers);
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    assert_eq!(text, refused.body);
}

/// The app's upload limit (#128) reaches a host's spaces: a 13 MB message to `/mcp`, over today's 12 MB, is
/// read and answered alike with `max_upload_mb(20)`.
#[test]
fn the_apps_upload_limit_reaches_a_hosts_spaces() {
    let pair = Pair::of("supply-chain", &options().max_upload_mb(20));
    let bearer = format!("Bearer {}", AGENT);
    let big = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Supplier", "pad": "x".repeat(13 * 1024 * 1024) } } }).to_string();
    let got = pair.both("POST", "/mcp", &[("Authorization", &bearer), ("Content-Type", "application/json")], &big);
    assert_eq!(got.status, 200, "{}", &got.body[..got.body.len().min(300)]);
    assert!(got.body.contains("Supplier"));
    pair.server.stop().unwrap();
}

/// The app's functions (#114) reach a host's spaces: a guardrail that reads `app("fraud_score", …)` blocks
/// and passes alike on a server and a host.
#[test]
fn the_apps_functions_reach_a_hosts_spaces() {
    let shop = |d: &Path| {
        for (rel, text) in [
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\ninstances:\n  - { order_id: O-1 }\n  - { order_id: O-2 }\n"),
            ("actions/refund.yaml", "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n"),
            ("constraints/refunds.yaml", "constraints:\n  - id: RF-010\n    name: No refund on a risky order\n    applies_to: refund\n    rule: 'app(\"fraud_score\", order.order_id) <= 80'\n    severity: block\n    rationale: The fraud model says this order is likely fraud.\n"),
        ] {
            fs::create_dir_all(d.join(rel).parent().unwrap()).unwrap();
            fs::write(d.join(rel), text).unwrap();
        }
    };
    let opts = options().function("fraud_score", |args| match args.first().and_then(|a| a.as_str()) {
        Some("O-1") => Ok(json!(95)),
        Some(_) => Ok(json!(10)),
        None => Err("no order number".into()),
    });
    let pair = Pair::on(Copy::made(&shop), Copy::made(&shop), &opts);
    let bearer = format!("Bearer {}", AGENT);
    for (key, verdict) in [("O-1", "fail"), ("O-2", "pass")] {
        let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "validate", "arguments": { "action": "refund", "inputs": { "order": key } } } });
        let got = pair.both("POST", "/mcp", &[("Authorization", &bearer), ("Content-Type", "application/json")], &msg.to_string());
        let reply: Json = serde_json::from_str(&got.body).unwrap();
        let answer: Json = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(answer["verdict"], verdict, "{}", answer);
    }
    pair.server.stop().unwrap();
}

#[test]
fn a_space_opens_on_its_first_request_and_closes_when_asked() {
    let space = Copy::of("supply-chain");
    let host = Host::new(&options());
    assert_eq!(host.open_spaces(), 0, "nothing opens until a request comes");
    let health = || host.answer("shop", &space.0, None, Ask::new("GET", "/healthz")).unwrap().status;
    assert_eq!(health(), 200);
    assert_eq!(host.open_spaces(), 1);
    host.close("shop").unwrap();
    assert_eq!(host.open_spaces(), 0);
    host.close("shop").unwrap();
    host.close("never-opened").unwrap();
    // opened again on its next request
    assert_eq!(health(), 200);
    assert_eq!(host.open_spaces(), 1);
    // open from one folder, it is refused from another until it is closed
    let other = Copy::of("supply-chain");
    match host.answer("shop", &other.0, None, Ask::new("GET", "/healthz")) {
        Err(Error::Refused { message }) => assert!(message.contains("is open from") && message.contains("close it"), "{}", message),
        r => panic!("{:?}", r.map(|r| r.status)),
    }
    host.close("shop").unwrap();
    assert_eq!(host.answer("shop", &other.0, None, Ask::new("GET", "/healthz")).unwrap().status, 200);
    let debug = format!("{:?}", host);
    assert!(debug.contains("open: 1"), "{}", debug);
}

#[test]
fn past_most_open_the_least_used_space_closes() {
    let spaces: Vec<Copy> = (0..3).map(|_| Copy::of("supply-chain")).collect();
    let host = Host::new(&options()).most_open(2);
    let ask = |i: usize| host.answer(&format!("space-{}", i), &spaces[i].0, None, Ask::new("GET", "/healthz")).unwrap().status;
    assert_eq!((ask(0), ask(1)), (200, 200));
    assert_eq!(host.open_spaces(), 2);
    // 0 is used again, so 1 is the least used when 2 opens
    assert_eq!(ask(0), 200);
    assert_eq!(ask(2), 200);
    assert_eq!(host.open_spaces(), 2);
    let debug = format!("{:?}", host);
    assert!(debug.contains("most_open: 2"), "{}", debug);
    // 1 opens again on its next request, and 0 is the least used now
    assert_eq!(ask(1), 200);
    assert_eq!(host.open_spaces(), 2);
}

#[test]
fn what_a_host_refuses_it_says_in_words() {
    let space = Copy::of("supply-chain");
    let host = Host::new(&options());
    match host.answer("shop", space.0.join("not-here"), None, Ask::new("GET", "/healthz")) {
        Err(Error::NotFound { dir }) => assert!(dir.ends_with("not-here")),
        r => panic!("{:?}", r.map(|r| r.status)),
    }
    for ask in [Ask::new("GÉT", "/healthz"), Ask::new("GET", "/healthz").header("X-Name", "Zoë")] {
        match host.answer("shop", &space.0, None, ask) {
            Err(Error::Refused { message }) => assert!(message.contains("HTTP") && !message.contains("Zoë"), "{}", message),
            r => panic!("{:?}", r.map(|r| r.status)),
        }
    }
    let short = Host::new(&ServeOptions::new().login_token("short-login").agent_token(AGENT));
    match short.answer("shop", &space.0, None, Ask::new("GET", "/healthz")) {
        Err(Error::Refused { message }) => assert!(message.contains("at least 16") && !message.contains("short-login"), "{}", message),
        r => panic!("{:?}", r.map(|r| r.status)),
    }
    // a request's Debug shows no token
    let ask = Ask::new("GET", &format!("/?token={}", LOGIN)).header("Authorization", &format!("Bearer {}", AGENT));
    let shown = format!("{:?}", ask);
    assert!(!shown.contains(LOGIN) && !shown.contains(AGENT) && shown.contains("Authorization"), "{}", shown);
    let reply = host.answer("shop", &space.0, None, ask).unwrap();
    let shown = format!("{:?}", reply);
    assert!(!shown.contains(LOGIN) && !shown.contains("HttpOnly"), "{}", shown);
}

#[test]
fn many_requests_for_many_spaces_are_answered_at_once() {
    let spaces: Vec<Copy> = (0..6).map(|_| Copy::of("supply-chain")).collect();
    let host = Arc::new(Host::new(&options()));
    let bearer = format!("Bearer {}", AGENT);
    let msg = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Supplier" } } }).to_string();
    std::thread::scope(|s| {
        let waits: Vec<_> = (0..48)
            .map(|i| {
                let (host, dir, bearer, msg) = (Arc::clone(&host), spaces[i % 6].0.clone(), bearer.clone(), msg.clone());
                s.spawn(move || {
                    let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(msg.len() as u64), std::io::Cursor::new(msg.into_bytes()));
                    let reply = host.answer(&format!("space-{}", i % 6), &dir, None, ask).unwrap();
                    let status = reply.status;
                    let mut text = String::new();
                    reply.into_reader().read_to_string(&mut text).unwrap();
                    (status, text.contains("Supplier"))
                })
            })
            .collect();
        for w in waits {
            assert_eq!(w.join().unwrap(), (200, true));
        }
    });
    assert_eq!(host.open_spaces(), 6);
}

/// The options reach a host's spaces as a server's: the app's own sign-in (#73) and its events (#74).
#[test]
fn the_apps_sign_in_and_its_events_reach_a_hosts_spaces() {
    let space = Copy::of("supply-chain");
    let told: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&told);
    let opts = options().on_event(Arc::new(move |e: &lorefile::Event| seen.lock().unwrap().push(e.kind().to_string()))).identify(|req| Some(HostCaller::new(Verified::new(req.header("X-Acme-User")?, "acme-sign-in").ok()?, TokenLevel::Propose)));
    let host = Host::new(&opts);
    let send = |msg: Json, user: Option<&str>| {
        let body = msg.to_string();
        let mut ask = Ask::new("POST", "/mcp").header("Content-Type", "application/json");
        if let Some(u) = user {
            ask = ask.header("X-Acme-User", u);
        }
        host.answer("shop", &space.0, None, ask.body(Some(body.len() as u64), std::io::Cursor::new(body.into_bytes()))).unwrap()
    };
    assert_eq!(send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }), None).status, 401, "nobody the app signed in");
    assert_eq!(send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }), Some("support-agent")).status, 200);
    let proposed = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "purchase", "means": "PurchaseOrder", "description": "What Support calls an order." } } }), Some("support-agent"));
    assert_eq!(proposed.status, 200);
    // told once each request is answered, as a server tells it
    let kinds = told.lock().unwrap().clone();
    assert!(kinds.contains(&"token_used".to_string()) && kinds.contains(&"proposal_created".to_string()), "{:?}", kinds);
}

/// The app's menu links (#112) and the page trusting the app's sign-in (#113) reach a host's spaces: the
/// page, signed in only by the app's own session cookie, is the same bytes from a server and a host, with
/// the app's links in it, and each person gets the level the app gave them.
#[test]
fn the_apps_menu_and_its_sign_in_on_the_page_reach_a_hosts_spaces() {
    let opts = options().allow_edit(true).menu("Your account", [("Workspaces", "/account/workspaces"), ("Billing", "https://billing.example.com/acme")]).identify(|req| {
        if req.path().ends_with("/mcp") {
            return None;
        }
        let session = req.header("Cookie")?.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        let (name, level) = session.split_once(':')?;
        let level = if level == "read" { TokenLevel::Read } else { TokenLevel::Direct };
        Some(HostCaller::new(Verified::new(name, "acme-sign-in").ok()?, level))
    });
    let pair = Pair::of("supply-chain", &opts);
    // Sam, signed in to the app, opens the page: no Lorefile token anywhere
    let page = pair.both("GET", "/", &[("Cookie", "theme=dark; acme_session=Sam:direct")], "");
    assert_eq!(page.status, 200, "{:?}", page.headers);
    assert!(page.body.contains("/account/workspaces") && page.body.contains("Billing"), "the app's links are on the page");
    assert_eq!(pair.both("GET", "/api/spaces", &[("Cookie", "acme_session=Sam:direct")], "").status, 200);
    // Rita may only read: an edit is refused alike
    let edit = r#"{"op":"set_type_description","type":"Supplier","text":"Who sells us parts."}"#;
    let refused = pair.both("POST", "/api/patch", &[("Cookie", "acme_session=Rita:read"), ("X-Lorefile", "page"), ("Content-Type", "application/json")], edit);
    assert!(refused.status >= 400, "{:?}", refused);
    // nobody the app signed in is turned away alike
    assert_eq!(pair.both("GET", "/api/spaces", &[("Cookie", "theme=dark")], "").status, 401);
    pair.server.stop().unwrap();
}

/// Inside links (#136) and the page's own items (#137) reach a host's spaces: the page is the same bytes
/// and headers from a server and a host, its frames show this site alone on both, and what a server
/// refuses at start, a host refuses alike.
#[test]
fn inside_links_and_the_pages_items_reach_a_hosts_spaces() {
    let opts = options().menu("Your account", [("Billing", "inside:/_app/billing"), ("Help", "https://wiki.example.com/x")]).replace_item("how_to_use", "Connect AI", "inside:/_app/connect-ai").replace_item("connect_agent", "Connect AI", "inside:/_app/connect-ai").hide_item("agents").identify(|req| {
        if req.path().ends_with("/mcp") {
            return None;
        }
        Some(HostCaller::new(Verified::new("Sam", "acme-sign-in").ok()?, TokenLevel::Read))
    });
    let pair = Pair::of("supply-chain", &opts);
    let page = pair.both("GET", "/", &[], "");
    assert_eq!(page.status, 200, "{:?}", page.headers);
    assert!(page.body.contains(r#"{"label":"Billing","href":"/_app/billing","inside":"billing"}"#) && page.body.contains(r#""agents":null"#) && page.body.contains(r#""inside":"connect-ai""#), "the block is on the page");
    assert_eq!(page.header("Content-Security-Policy"), Some("frame-ancestors 'none'; frame-src 'self'"));
    assert_eq!(page.header("X-Frame-Options"), Some("DENY"));
    pair.server.stop().unwrap();
    let space = Copy::of("supply-chain");
    for (bad, said) in [(options().hide_item("settings"), "no item `settings`"), (options().hide_item("agents").hide_item("agents"), "twice"), (options().menu("Your account", [("Billing", "inside:https://pay.example.com")]), "opens inside the page")] {
        match Host::new(&bad).answer("shop", &space.0, None, Ask::new("GET", "/healthz")) {
            Err(Error::Refused { message }) => assert!(message.contains(said), "{}", message),
            r => panic!("{:?}", r.map(|r| r.status)),
        }
        assert!(matches!(Server::start(&space.0, &bad), Err(Error::Refused { .. })));
    }
}

/// A slow sender holds up nobody else (security review S4): a host reads a request's body on the app's own
/// thread, so seventeen requests whose bodies take two seconds each, more than the host has threads, don't
/// keep another space's request waiting.
#[test]
fn slow_senders_hold_up_no_other_space() {
    struct Slow(Option<std::io::Cursor<Vec<u8>>>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if let Some(c) = self.0.as_mut() {
                if c.position() == 0 {
                    std::thread::sleep(Duration::from_secs(2));
                }
                return c.read(buf);
            }
            Ok(0)
        }
    }
    let (a, b) = (Copy::of("supply-chain"), Copy::of("supply-chain"));
    let host = Arc::new(Host::new(&options()));
    assert_eq!(host.answer("b", &b.0, None, Ask::new("GET", "/healthz")).unwrap().status, 200);
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let bearer = format!("Bearer {}", AGENT);
    std::thread::scope(|s| {
        let slow: Vec<_> = (0..17)
            .map(|_| {
                let (host, dir, msg, bearer) = (Arc::clone(&host), a.0.clone(), msg.clone(), bearer.clone());
                s.spawn(move || {
                    let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(msg.len() as u64), Slow(Some(std::io::Cursor::new(msg.into_bytes()))));
                    host.answer("a", &dir, None, ask).unwrap().status
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(300));
        let asked = std::time::Instant::now();
        assert_eq!(host.answer("b", &b.0, None, Ask::new("GET", "/healthz")).unwrap().status, 200);
        assert!(asked.elapsed() < Duration::from_secs(1), "another space waited {:?}", asked.elapsed());
        for w in slow {
            assert_eq!(w.join().unwrap(), 200);
        }
    });
}

/// Uploads (security review S1): a body that reading as JSON would blow up (`[0,0,0,…]`, forty times its
/// size) is refused before it is read as JSON, even under a large upload setting; a body of text that size
/// is read; a batch of more than 100 messages to `/mcp` is refused.
#[test]
fn a_body_too_costly_to_read_and_a_batch_too_long_are_refused() {
    let space = Copy::of("supply-chain");
    let host = Host::new(&options().max_upload_mb(50));
    let login = format!("Bearer {}", LOGIN);
    let send = |path: &str, bearer: &str, body: String| {
        let ask = Ask::new("POST", path).header("Authorization", bearer).header("Content-Type", "application/json").body(Some(body.len() as u64), std::io::Cursor::new(body.into_bytes()));
        let reply = host.answer("shop", &space.0, None, ask).unwrap();
        let status = reply.status;
        let mut text = String::new();
        reply.into_reader().read_to_string(&mut text).unwrap();
        (status, text)
    };
    let zeros = format!("[{}0]", "0,".repeat(10 * 1024 * 1024));
    let (status, text) = send("/api/query", &login, zeros);
    assert_eq!(status, 413, "{}", &text[..text.len().min(300)]);
    assert!(text.contains("too many values"), "{}", text);
    // twenty megabytes of text is no trouble
    let (status, text) = send("/api/query", &login, json!({ "sql": "select 1", "note": "x".repeat(20 * 1024 * 1024) }).to_string());
    assert_ne!(status, 413, "{}", &text[..text.len().min(300)]);
    assert_ne!(status, 503);
    let bearer = format!("Bearer {}", AGENT);
    let batch = |n: usize| json!((0..n).map(|i| json!({ "jsonrpc": "2.0", "id": i, "method": "tools/list" })).collect::<Vec<_>>()).to_string();
    let (status, text) = send("/mcp", &bearer, batch(101));
    assert_eq!(status, 400);
    assert!(text.contains("at most 100"), "{}", text);
    assert_eq!(send("/mcp", &bearer, batch(100)).0, 200);
}

/// The app checks the tenant (security review, notes): its sign-in sees which space a request is for
/// (`HostRequest::space`), so a person of one tenant is nobody in another's space.
#[test]
fn the_apps_sign_in_sees_which_space_a_request_is_for() {
    let (acme, globex) = (Copy::of("supply-chain"), Copy::of("supply-chain"));
    // the app's session cookie names the person and their tenant
    let opts = options().identify(|req| {
        let session = req.header("Cookie")?.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        let (name, tenant) = session.split_once('@')?;
        if req.space() != Some(tenant) {
            return None;
        }
        Some(HostCaller::new(Verified::new(name, "acme-sign-in").ok()?, TokenLevel::Read))
    });
    let host = Host::new(&opts);
    let as_sam = |space: &str, dir: &Path| host.answer(space, dir, None, Ask::new("GET", "/api/spaces").header("Cookie", "acme_session=Sam@acme")).unwrap().status;
    assert_eq!(as_sam("acme", &acme.0), 200);
    assert_eq!(as_sam("globex", &globex.0), 401, "Sam is nobody in another tenant's space");
}

/// A request handed to a host with no address (security review, notes): `X-Forwarded-For` is not believed
/// for OAuth's sign-up limit, so a sender can't dodge it by naming a new address each time.
#[test]
fn with_no_address_a_forwarded_one_is_not_believed() {
    let space = Copy::of("supply-chain");
    let host = Host::new(&options().oauth(true));
    let register = |forwarded: &str| {
        let body = json!({ "client_name": "Robot", "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"] }).to_string();
        let ask = Ask::new("POST", "/oauth/register").header("Host", "lore.example.com").header("X-Forwarded-Proto", "https").header("X-Forwarded-For", forwarded).header("Content-Type", "application/json").body(Some(body.len() as u64), std::io::Cursor::new(body.into_bytes()));
        host.answer("shop", &space.0, None, ask).unwrap().status
    };
    // a new address each time: with no address of its own, every one is the same sender, and the limit comes
    let statuses: Vec<u16> = (0..12).map(|i| register(&format!("203.0.113.{}", i))).collect();
    assert_eq!(statuses.iter().filter(|s| **s == 201).count(), 10, "{:?}", statuses);
    assert_eq!(statuses[10..], [429, 429], "{:?}", statuses);
}

/// The app's "Maya" is not the team's Maya (security review S3): her page edits go on a draft of her own,
/// `drafts/host--maya`, never on the team member's `drafts/maya`, and she is still shown as Maya.
#[test]
fn an_app_user_never_writes_on_a_team_members_draft() {
    let git = |dir: &Path, args: &[&str]| -> String {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    if std::process::Command::new("git").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        return;
    }
    let space = Copy::made(&|d: &Path| {
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        fs::write(d.join("types/shift.yaml"), "entity: Shift\ndescription: One person's hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n").unwrap();
    });
    git(&space.0, &["init", "-q", "-b", "main"]);
    fs::write(space.0.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&space.0, &["add", "-A"]);
    git(&space.0, &["commit", "-q", "-m", "first"]);
    lorefile::Team::open(&space.0).unwrap().add("Maya").unwrap();
    let opts = options().allow_edit(true).identify(|req| {
        let name = req.header("Cookie")?.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, TokenLevel::Propose))
    });
    let host = Host::new(&opts);
    let edit = json!({ "op": "set_type_description", "type": "Shift", "text": "A line on the rota." }).to_string();
    let ask = Ask::new("POST", "/api/patch").header("Cookie", "acme_session=Maya").header("X-Lorefile", "page").header("Content-Type", "application/json").body(Some(edit.len() as u64), std::io::Cursor::new(edit.into_bytes()));
    let reply = host.answer("hr", &space.0, None, ask).unwrap();
    let status = reply.status;
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    assert_eq!(status, 200, "{}", text);
    let branches = git(&space.0, &["branch", "--list"]);
    assert!(branches.contains("drafts/host--maya-") && !branches.lines().any(|b| b.trim() == "drafts/maya"), "{}", branches);
    // she is still Maya, on her own draft
    let reply = host.answer("hr", &space.0, None, Ask::new("GET", "/api/draft").header("Cookie", "acme_session=Maya")).unwrap();
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    let draft: Json = serde_json::from_str(&text).unwrap();
    assert!(draft["name"].as_str() == Some("Maya") && draft["branch"].as_str().is_some_and(|b| b.starts_with("drafts/host--maya-")), "{}", text);
}

/// A space with a history of its own, so people's page edits go on their drafts.
fn with_history() -> Option<Copy> {
    let git = |dir: &Path, args: &[&str]| {
        std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().map(|o| o.status.success()).unwrap_or(false)
    };
    let space = Copy::made(&|d: &Path| {
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        fs::write(d.join("types/shift.yaml"), "entity: Shift\ndescription: One person's hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n").unwrap();
        fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
    });
    let made = git(&space.0, &["init", "-q", "-b", "main"]) && git(&space.0, &["add", "-A"]) && git(&space.0, &["commit", "-q", "-m", "first"]);
    made.then_some(space)
}

/// No typed name, and no other person the app names alike, reaches an app user's draft (ontology review):
/// the owner typing "Maya" writes on the typed name's draft, and the app's "maya" has a draft of her own.
#[test]
fn no_typed_name_and_no_namesake_reaches_an_app_users_draft() {
    let Some(space) = with_history() else { return };
    let opts = options().allow_edit(true).identify(|req| {
        let name = req.header("Cookie")?.split(';').map(str::trim).find_map(|p| p.strip_prefix("acme_session=").map(str::to_string))?;
        Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, TokenLevel::Direct))
    });
    let host = Host::new(&opts);
    let call = |method: &str, path: &str, cookie: &str, me: Option<&str>, body: Option<Json>| -> (u16, Json) {
        let mut ask = Ask::new(method, path).header("Cookie", cookie).header("X-Lorefile", "page");
        if let Some(m) = me {
            ask = ask.header("X-Lorefile-Me", m);
        }
        if let Some(b) = body {
            let b = b.to_string();
            ask = ask.header("Content-Type", "application/json").body(Some(b.len() as u64), std::io::Cursor::new(b.into_bytes()));
        }
        let reply = host.answer("hr", &space.0, None, ask).unwrap();
        let status = reply.status;
        let mut text = String::new();
        reply.into_reader().read_to_string(&mut text).unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Json::String(text)))
    };
    let describe = |text: &str| Some(json!({ "op": "set_type_description", "type": "Shift", "text": text }));
    let branch = |cookie: &str, me: Option<&str>| call("GET", "/api/draft", cookie, me, None).1["branch"].as_str().unwrap_or_default().to_string();
    // the app's Maya
    assert_eq!(call("POST", "/api/patch", "acme_session=Maya", None, describe("Maya's words.")).0, 200);
    let mayas = branch("acme_session=Maya", None);
    assert!(mayas.starts_with("drafts/host--maya-"), "{}", mayas);
    // the owner, signed in with the login token, types "Maya": the typed name's draft, not hers
    let signed = host.answer("hr", &space.0, None, Ask::new("GET", &format!("/?token={}", LOGIN))).unwrap();
    let owner = signed.headers.iter().find(|(k, _)| k == "Set-Cookie").unwrap().1.split(';').next().unwrap().to_string();
    let (s, r) = call("POST", "/api/patch", &owner, Some("Maya"), describe("The owner's words."));
    assert_eq!(s, 200, "{}", r);
    assert_eq!(branch(&owner, Some("Maya")), "drafts/maya");
    // another person the app names "maya" has a draft of her own
    assert_eq!(call("POST", "/api/patch", "acme_session=maya", None, describe("The other maya's words.")).0, 200);
    let other = branch("acme_session=maya", None);
    assert!(other.starts_with("drafts/host--maya-") && other != mayas, "{} and {}", other, mayas);
    // and Maya's draft still says hers
    let (_, d) = call("GET", "/api/describe?name=Shift", "acme_session=Maya", None, None);
    assert!(d.to_string().contains("Maya's words.") && !d.to_string().contains("owner's") && !d.to_string().contains("other maya"), "{}", d);
}

/// A host's space learns nothing of the folder beside it (security review B1, with lane C's fix): a
/// guardrail asking whether `globex` defines something gets the answer it gets for a space that isn't
/// there, and a `uses:` of `globex` reads nothing. A server on plain folders still sees its neighbour.
#[test]
fn a_hosts_space_learns_nothing_of_the_one_beside_it() {
    let top = Copy::made(&|_| {});
    let at = top.1.clone();
    let space = |dir: &Path, ontology: &str, rule: Option<&str>| {
        for (rel, text) in [
            ("ontology.yaml", ontology.to_string()),
            ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\ninstances:\n  - { order_id: O-1 }\n".to_string()),
            ("actions/refund.yaml", "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n".to_string()),
        ] {
            fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
            fs::write(dir.join(rel), text).unwrap();
        }
        if let Some(rule) = rule {
            fs::write(dir.join("constraints.yaml"), format!("constraints:\n  - id: NB-1\n    name: Only what globex defines\n    applies_to: refund\n    rule: '{}'\n    severity: block\n    rationale: A test.\n", rule.replace('\'', "''"))).unwrap();
        }
    };
    let globex = |dir: &Path| {
        fs::create_dir_all(dir.join("types")).unwrap();
        fs::write(dir.join("ontology.yaml"), "name: globex\nformat: 5\n").unwrap();
        fs::write(dir.join("types/secret_plan.yaml"), "entity: SecretPlan\ndescription: What globex plans.\nproperties:\n  id: { type: string, key: true, description: Its number. }\n").unwrap();
    };
    for (pair, other) in [("plain", "globex"), ("one", "globex"), ("two", "nobody")] {
        space(&at.join(pair).join("acme"), "name: acme\nformat: 5\n", Some(&format!(r#"defined("{}:entity:SecretPlan")"#, other)));
        globex(&at.join(pair).join("globex"));
    }
    let bearer = format!("Bearer {}", AGENT);
    let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "validate", "arguments": { "action": "refund", "inputs": { "order": "O-1" } } } }).to_string();
    let host = Host::new(&options());
    let through_host = |name: &str, dir: &Path| {
        let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(msg.len() as u64), std::io::Cursor::new(msg.clone().into_bytes()));
        let mut text = String::new();
        host.answer(name, dir, None, ask).unwrap().into_reader().read_to_string(&mut text).unwrap();
        text
    };
    let server = Server::start(at.join("plain/acme"), &options()).unwrap();
    let plain = to_server(server.addr(), "POST", "/mcp", &[("Host", "127.0.0.1"), ("Authorization", &bearer), ("Content-Type", "application/json")], &msg).body;
    server.stop().unwrap();
    let verdict = |text: &str| -> String {
        let reply: Json = serde_json::from_str(text).unwrap();
        let answer: Json = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        answer["verdict"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(verdict(&plain), "pass", "a plain folder sees globex beside it: {}", plain);
    let (named, nobody) = (through_host("one", &at.join("one/acme")), through_host("two", &at.join("two/acme")));
    assert_ne!(verdict(&named), "pass", "{}", named);
    assert_eq!(named, nobody.replace("nobody", "globex"), "globex there or not, the same answer");
    // a `uses:` of globex reads nothing beside it, through the host
    space(&at.join("three/acme"), "name: acme\nformat: 5\nuses:\n  - space: globex\n", None);
    globex(&at.join("three/globex"));
    let ask = Ask::new("GET", "/api/describe?name=SecretPlan").header("Authorization", &format!("Bearer {}", LOGIN));
    assert_eq!(host.answer("three", at.join("three/acme"), None, ask).unwrap().status, 404);
}

/// A close on a busy space holds none of the host's threads (security re-check B): while a slow upload to
/// `a` finishes and `close("a")` waits for it, twenty more requests for `a` wait on their own threads, and
/// a request for `b` is answered at once. Then `a` opens again.
#[test]
fn closing_a_busy_space_holds_up_no_other_space() {
    struct Slow(std::io::Cursor<Vec<u8>>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.position() == 0 {
                std::thread::sleep(Duration::from_secs(3));
            }
            self.0.read(buf)
        }
    }
    let (a, b) = (Copy::of("supply-chain"), Copy::of("supply-chain"));
    let host = Host::new(&options());
    let health = |name: &str, dir: &Path| host.answer(name, dir, None, Ask::new("GET", "/healthz")).unwrap().status;
    assert_eq!((health("a", &a.0), health("b", &b.0)), (200, 200));
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let bearer = format!("Bearer {}", AGENT);
    std::thread::scope(|s| {
        let upload = s.spawn(|| {
            let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(list.len() as u64), Slow(std::io::Cursor::new(list.clone().into_bytes())));
            host.answer("a", &a.0, None, ask).unwrap().status
        });
        std::thread::sleep(Duration::from_millis(300));
        let close = s.spawn(|| host.close("a"));
        std::thread::sleep(Duration::from_millis(300));
        let waiting: Vec<_> = (0..20).map(|_| s.spawn(|| health("a", &a.0))).collect();
        std::thread::sleep(Duration::from_millis(300));
        let asked = std::time::Instant::now();
        assert_eq!(health("b", &b.0), 200);
        assert!(asked.elapsed() < Duration::from_secs(1), "another space waited {:?}", asked.elapsed());
        assert_eq!(upload.join().unwrap(), 200, "the upload finishes");
        close.join().unwrap().unwrap();
        for w in waiting {
            assert_eq!(w.join().unwrap(), 200, "and the requests that waited open it anew");
        }
    });
    assert_eq!(host.open_spaces(), 2);
}

/// Nobody without a token fills what request bodies may hold (security re-check A): before signing in, a
/// body is a few kilobytes at most, so 128 senders who start a sign-in of 4 MB, or of a body that never
/// ends, and then send nothing more, don't stop the owner's request or an AI app's.
#[test]
fn stalled_senders_with_no_token_stop_nobody() {
    let space = Copy::of("supply-chain");
    let server = Server::start(&space.0, &options()).unwrap();
    let addr = server.addr();
    let mut stalled = Vec::new();
    for i in 0..128 {
        let mut c = TcpStream::connect(addr).unwrap();
        if i % 2 == 0 {
            // says 4 MB, sends a little
            write!(c, "POST /api/login HTTP/1.1\r\nHost: {}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\ntoken=", addr, 4 * 1024 * 1024 - 1).unwrap();
        } else {
            // says no length, sends 15 KB in a chunk, then nothing
            write!(c, "POST /api/login HTTP/1.1\r\nHost: {}\r\nContent-Type: application/x-www-form-urlencoded\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n", addr, 15_000, "x".repeat(15_000)).unwrap();
        }
        stalled.push(c);
    }
    std::thread::sleep(Duration::from_millis(500));
    // the 4 MB ones were refused by their length at once
    let mut first = stalled.remove(0);
    first.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut head = [0u8; 12];
    first.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 413");
    drop(first);
    // an AI app's call and the owner's sign-in are answered as ever
    let host_name = format!("127.0.0.1:{}", addr.port());
    let bearer = format!("Bearer {}", AGENT);
    let listed = to_server(addr, "POST", "/mcp", &[("Host", &host_name), ("Authorization", &bearer), ("Content-Type", "application/json")], r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
    assert_eq!(listed.status, 200, "{:?}", &listed.body[..listed.body.len().min(200)]);
    let signed = to_server(addr, "POST", "/api/login", &[("Host", &host_name), ("Content-Type", "application/x-www-form-urlencoded")], &format!("token={}", LOGIN));
    assert!(signed.status == 303 || signed.status == 200, "{:?}", signed);
    // a host's space the same: a sign-in of 4 MB is refused before a byte of it is read
    let host = Host::new(&options());
    struct Never;
    impl Read for Never {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("a sign-in's body over its limit was read");
        }
    }
    let ask = Ask::new("POST", "/api/login").header("Content-Type", "application/x-www-form-urlencoded").body(Some(4 * 1024 * 1024 - 1), Never);
    assert_eq!(host.answer("shop", &space.0, None, ask).unwrap().status, 413);
    drop(stalled);
    server.stop().unwrap();
}

