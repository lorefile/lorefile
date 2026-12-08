//! `lorefile serve --events-webhook` (#74), built with the `webhook` feature: a local receiver gets
//! each event as a signed JSON POST, and a dead one holds up no request. Every address is this
//! machine's: nothing here reaches the network.
#![cfg(feature = "webhook")]

use hmac::{Hmac, Mac};
use serde_json::{json, Value as Json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const AGENT: &str = "events-webhook-agent-token-0123456789abcdefgh";
const LOGIN: &str = "events-webhook-login-token-0123456789abcdefgh";
const SECRET: &str = "a-shared-secret-only-the-receiver-knows";

struct Child(std::process::Child, PathBuf);
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn shop(tag: &str) -> PathBuf {
    let top = std::env::temp_dir().join(format!("lorefile-webhook-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    let dir = top.join("shop");
    std::fs::create_dir_all(dir.join("types")).unwrap();
    std::fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    dir
}

fn serve(dir: &Path, port: u16, extra: &[&str]) -> Child {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--token", LOGIN])
        .args(extra)
        .env("LOREFILE_AGENT_TOKEN", AGENT)
        .env_remove("LOREFILE_TOKEN")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Child(child, dir.parent().unwrap().to_path_buf())
}

fn call(port: u16, name: &str, args: Json) -> u16 {
    let body = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let req = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", port, AGENT, body.len(), body);
    s.write_all(req.as_bytes()).unwrap();
    let mut text = String::new();
    let _ = s.read_to_string(&mut text);
    text.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// A receiver on this machine: each request's headers (lower-cased names) and body.
fn receiver() -> (u16, mpsc::Receiver<(Vec<(String, String)>, Vec<u8>)>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s);
            let mut headers = Vec::new();
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            loop {
                line.clear();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
                }
            }
            let n: usize = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
            let mut body = vec![0; n];
            let _ = r.read_exact(&mut body);
            let _ = r.get_mut().write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = tx.send((headers, body));
        }
    });
    (port, rx)
}

#[test]
fn a_receiver_gets_each_event_signed_and_a_dead_one_holds_up_nothing() {
    let dir = shop("signed");
    let secret = dir.parent().unwrap().join("hook.secret");
    std::fs::write(&secret, format!("{}\n", SECRET)).unwrap();
    let (port, got) = receiver();
    let url = format!("http://127.0.0.1:{}/hook/path-only-the-receiver-knows", port);
    let _server = serve(&dir, 7994, &["--events-webhook", &url, "--events-secret-file", secret.to_str().unwrap()]);
    assert_eq!(call(7994, "propose_patch", json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." })), 200);
    let (headers, body) = got.recv_timeout(Duration::from_secs(20)).expect("the receiver got a POST");
    let header = |k: &str| headers.iter().find(|(h, _)| h == k).map(|(_, v)| v.clone());
    assert_eq!(header("content-type").as_deref(), Some("application/json"));
    let event: Json = serde_json::from_slice(&body).unwrap();
    assert_eq!(event["kind"], "proposal_created");
    assert_eq!(event["space"], "shop");
    // the signature verifies with the shared secret, and not with another
    let sig = header("x-lorefile-signature").expect("signed");
    let hex = sig.strip_prefix("sha256=").unwrap();
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(&body);
    let want: String = mac.finalize().into_bytes().iter().map(|b| format!("{:02x}", b)).collect();
    assert_eq!(hex, want);
    let mut wrong = <Hmac<sha2::Sha256> as Mac>::new_from_slice(b"another secret").unwrap();
    wrong.update(&body);
    assert_ne!(hex, wrong.finalize().into_bytes().iter().map(|b| format!("{:02x}", b)).collect::<String>());

    // a receiver nobody answers at: requests are answered as fast as ever
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let dir2 = shop("dead");
    let _server2 = serve(&dir2, 7995, &["--events-webhook", &format!("http://127.0.0.1:{}/hook", dead)]);
    let t = Instant::now();
    for i in 0..5 {
        assert_eq!(call(7995, "propose_patch", json!({ "op": "add_term", "term": format!("word{}", i), "means": "Order", "description": "A word." })), 200);
    }
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
}

#[test]
fn the_webhook_refuses_plain_http_off_this_machine_and_a_password_in_the_address() {
    let dir = shop("refused");
    for (url, said) in [("http://hooks.example.invalid/x", "use https://"), ("https://me:pw@hooks.example.invalid/x", "--events-secret-file")] {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--dir", dir.to_str().unwrap(), "--port", "7996", "--no-examples", "--token", LOGIN, "--events-webhook", url]).env("LOREFILE_AGENT_TOKEN", AGENT).output().unwrap();
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(said) && !err.contains("pw@"), "{}", err);
    }
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
