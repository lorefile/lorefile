//! Bodies that stop coming (security re-check A): after `body_idle` with no byte (half a second here,
//! through `LOREFILE_TEST_BODY_MS`, which this file sets for its own process; 30 seconds for real), a
//! server and a host answer 408 and let go of what was read, instead of waiting for as long as the sender
//! likes.
#![cfg(feature = "serve")]

use lorefile::{Ask, Host, ServeOptions, Server};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LOGIN: &str = "slow-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "slow-test-agent-token-0123456789abcdefghijklmn";

fn options() -> ServeOptions {
    std::env::set_var("LOREFILE_TEST_BODY_MS", "500");
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT)
}

fn space(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-slow-{}-{}", tag, std::process::id())).join("hr");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    d
}

fn clean(d: &Path) {
    let _ = fs::remove_dir_all(d.parent().unwrap());
}

/// A server: the body says 50,000 bytes, ten come, then nothing. The connection is given up, 408. (Over
/// 1 KB, so tiny_http hands the request over before its body has come; a smaller one it reads itself.)
#[cfg(unix)]
#[test]
fn a_server_gives_up_a_body_that_stops_coming() {
    let dir = space("server");
    let server = Server::start(&dir, &options()).unwrap();
    let mut c = std::net::TcpStream::connect(server.addr()).unwrap();
    write!(c, "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 50000\r\n\r\n{{\"jsonrpc\"", server.addr(), AGENT).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let began = Instant::now();
    let mut head = [0u8; 12];
    c.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 408");
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    drop(c);
    server.stop().unwrap();
    clean(&dir);
}

/// A host: the app's reader gives ten bytes and then never returns. The host answers 408 on the app's
/// thread anyway, and the space answers the next request.
#[test]
fn a_host_gives_up_a_body_that_stops_coming() {
    struct Stops(bool);
    impl Read for Stops {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !self.0 {
                self.0 = true;
                buf[..10].copy_from_slice(b"{\"jsonrpc\"");
                return Ok(10);
            }
            std::thread::sleep(Duration::from_secs(3600));
            Ok(0)
        }
    }
    let dir = space("host");
    let host = Host::new(&options());
    let bearer = format!("Bearer {}", AGENT);
    let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(1000), Stops(false));
    let began = Instant::now();
    assert_eq!(host.answer("hr", &dir, None, ask).unwrap().status, 408);
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(list.len() as u64), std::io::Cursor::new(list.as_bytes().to_vec()));
    assert_eq!(host.answer("hr", &dir, None, ask).unwrap().status, 200);
    clean(&dir);
}
