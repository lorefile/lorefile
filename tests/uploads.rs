//! Uploads bigger than 4 MB (#128): `lorefile serve --max-upload-mb` (`ServeOptions::max_upload_mb`)
//! raises the largest request body on the page and the largest bundle. Without it the limits are as
//! before, and a body over its limit is refused by its declared length, before it is read.
#![cfg(all(unix, feature = "cli"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const MB: usize = 1024 * 1024;

fn plain() -> Place {
    Place { address: String::new(), env: Vec::new() }
}

/// A server of the program on a restaurant space of its own, started with `extra`.
fn server(tag: &str, extra: &[&str]) -> Server {
    let dir = scratch(tag).join("hr");
    restaurant(&dir);
    Server::try_start(&dir, &plain(), extra).unwrap_or_else(|e| panic!("{}", e))
}

/// About `mb` megabytes of new definitions, in 40 files: one entity each, with a long description.
fn bundle(mb: usize) -> Json {
    let each = mb * MB / 40;
    let files: Vec<Json> = (0..40)
        .map(|i| {
            let phrase = "a guest who comes back often and orders the same thing ";
            let words = phrase.repeat(each / phrase.len() + 1);
            json!({ "path": format!("types/regular_{}.yaml", i), "content": format!("entity: Regular{}\ndescription: {}\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", i, words.trim_end()) })
        })
        .collect();
    json!({ "files": files, "reason": "The regulars, from the old system." })
}

/// `propose_bundle` from an AI app, over `/mcp` on the server at `port`.
fn mcp_at(port: u16, args: &Json) -> (u16, Json) {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_bundle", "arguments": args } }).to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(300))).unwrap();
    let head = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n", port, AGENT, body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes()));
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let text = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), serde_json::from_str(&text).unwrap_or(Json::String(text)))
}

fn over_mcp(srv: &Server, args: &Json) -> (u16, Json) {
    mcp_at(srv.port, args)
}

/// `propose_bundle` from the page, as Dana.
fn from_page(srv: &Server, args: &Json) -> (u16, Json) {
    srv.page("/api/tool", "Dana", json!({ "name": "propose_bundle", "arguments": args }))
}

/// The tool's own words, from `/mcp`'s answer or the page's.
fn said(j: &Json) -> String {
    let r = if j.get("result").is_some() { &j["result"] } else { j };
    r["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// The proposal the bundle was queued as, or what was said instead.
fn queued(j: &Json) -> Result<String, String> {
    let text = said(j);
    serde_json::from_str::<Json>(&text).ok().and_then(|q| q["queued"].as_str().map(str::to_string)).ok_or(text)
}

/// A request that says it carries `len` bytes and sends none of them: the answer comes anyway.
fn declared_only(srv: &Server, path: &str, headers: &str, len: usize) -> (u16, String, Duration) {
    let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let start = Instant::now();
    s.write_all(format!("POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\n\r\n", path, srv.port, headers, len).as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let raw = String::from_utf8_lossy(&raw).into_owned();
    (raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), raw, start.elapsed())
}

/// "Done when": a 20 MB import goes in with the setting, over `/mcp` and from the page, and is
/// refused without it, before its body is read.
#[test]
fn a_20_mb_import_goes_in_with_the_setting_and_is_refused_without() {
    let twenty = bundle(20);
    let size = twenty.to_string().len();
    assert!((20 * MB..22 * MB).contains(&size), "{}", size);

    // without the setting: 4 MB on the page, 12 MB on /mcp, as before
    let before = server("uploads-before", &[]);
    let (st, j) = over_mcp(&before, &twenty);
    assert_eq!(st, 413, "{}", j);
    assert!(j["error"].as_str().unwrap_or("").contains("larger than 12 MB"), "{}", j);
    let (st, j) = from_page(&before, &twenty);
    assert_eq!(st, 413, "{}", j);
    assert!(j["error"].as_str().unwrap_or("").contains("larger than 4 MB"), "{}", j);
    // by its declared length: the server answers without waiting for 20 MB that never come
    let (st, raw, took) = declared_only(&before, "/mcp", &format!("Authorization: Bearer {}\r\n", AGENT), size);
    assert!(st == 413 && took < Duration::from_secs(10), "{} after {:?}: {}", st, took, raw);
    assert!(!before.dir.join(".lorefile/proposals").exists() || std::fs::read_dir(before.dir.join(".lorefile/proposals")).unwrap().next().is_none(), "nothing was queued");

    // with --max-upload-mb 50: both go in, and wait for a person
    let after = server("uploads-after", &["--max-upload-mb", "50"]);
    let (st, j) = over_mcp(&after, &twenty);
    assert_eq!(st, 200, "{}", j);
    let id = queued(&j).unwrap_or_else(|e| panic!("not queued over /mcp: {}", e));
    assert_eq!(after.card(&id)["status"], "pending");
    let (st, j) = from_page(&after, &json!({ "files": twenty["files"].as_array().unwrap().iter().map(|f| json!({ "path": f["path"].as_str().unwrap().replace("regular_", "guest_"), "content": f["content"].as_str().unwrap().replace("entity: Regular", "entity: Guest") })).collect::<Vec<_>>(), "reason": "The guests." }));
    assert_eq!(st, 200, "{}", j);
    let id = queued(&j).unwrap_or_else(|e| panic!("not queued from the page: {}", e));
    assert_eq!(after.card(&id)["status"], "pending");
}

/// With the setting, the bundle has its own limit too, and the page's body: past them, refused in words.
#[test]
fn past_the_setting_it_is_refused_in_words() {
    let srv = server("uploads-eight", &["--max-upload-mb", "8"]);
    let ten = bundle(10);
    // /mcp takes 18 MB now, so the body is read, and the tool says the bundle is too big
    let (st, j) = over_mcp(&srv, &ten);
    assert_eq!(st, 200, "{}", j);
    let e = queued(&j).unwrap_err();
    assert!(e.contains("at most 8 MB") && e.contains("nothing was queued"), "{}", e);
    let (st, j) = from_page(&srv, &ten);
    assert_eq!(st, 413, "{}", j);
    assert!(j["error"].as_str().unwrap_or("").contains("larger than 8 MB"), "{}", j);
    // 6 MB of text: over today's 5 MB, under the server's 8
    let (st, j) = over_mcp(&srv, &bundle(6));
    assert_eq!(st, 200, "{}", j);
    queued(&j).unwrap_or_else(|e| panic!("{}", e));
}

/// A number the server can't take stops the start, in words; the library says the same.
#[test]
fn a_number_out_of_range_is_refused() {
    let dir = scratch("uploads-zero").join("hr");
    restaurant(&dir);
    for n in ["0", "101", "2000"] {
        let e = Server::try_start(&dir, &plain(), &["--max-upload-mb", n]).err().unwrap_or_else(|| panic!("{} was taken", n));
        assert!(e.contains("--max-upload-mb") && e.contains("1 to 100"), "{}", e);
    }

    use lorefile::{Error, ServeOptions, Server as Lib};
    let base = ServeOptions::new().login_token(TOKEN).agent_token(AGENT);
    assert!(format!("{:?}", base.clone().max_upload_mb(50)).contains("max_upload_mb: Some(50)"));
    match Lib::start(&dir, &base.clone().max_upload_mb(0)) {
        Err(Error::Refused { message }) => assert!(message.contains("max_upload_mb is 1 to 100"), "{}", message),
        other => panic!("{:?}", other.map(|s| s.addr())),
    }
    // and with a good one, the library's server takes the larger bundle
    let lib = Lib::start(&dir, &base.max_upload_mb(8)).unwrap();
    let (st, j) = mcp_at(lib.addr().port(), &bundle(6));
    assert_eq!(st, 200, "{}", j);
    queued(&j).unwrap_or_else(|e| panic!("{}", e));
    lib.stop().unwrap();
}
