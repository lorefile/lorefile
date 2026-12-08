//! A notification stream read as an MCP client reads it (#61): `GET /mcp` with
//! `Accept: text/event-stream` and the session id, then each event or comment as it comes.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// What the next look at a stream found.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// An event (`data: …`) or a comment (`: …`), as sent.
    Line(String),
    /// The stream ended: its last chunk came, or the connection closed.
    Ended,
    /// Nothing came in the time given.
    Quiet,
}

pub struct Stream {
    pub status: u16,
    /// The response's head, as sent.
    pub head: String,
    /// The body of an answer that is not a stream (an error's JSON).
    pub body: String,
    r: BufReader<TcpStream>,
}

/// `GET path` on `addr` with `headers` (the bearer, the session id, the Accept; `Host` is this
/// machine's unless they give one).
pub fn open(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> Stream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("GET {} HTTP/1.1\r\n", path);
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: 127.0.0.1:{}\r\n", addr.port()));
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut r = BufReader::new(s);
    let mut head = String::new();
    loop {
        let mut l = String::new();
        if r.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
            break;
        }
        head.push_str(&l);
    }
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut st = Stream { status, head, body: String::new(), r };
    if status != 200 {
        let len = st.header("Content-Length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        let mut b = vec![0; len];
        let _ = st.r.read_exact(&mut b);
        st.body = String::from_utf8_lossy(&b).into_owned();
    }
    st
}

impl Stream {
    pub fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }

    /// The next event or comment within `wait`. Chunk sizes and blank lines are skipped.
    pub fn next(&mut self, wait: Duration) -> Next {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Next::Quiet;
            }
            self.r.get_ref().set_read_timeout(Some(left)).unwrap();
            let mut l = String::new();
            match self.r.read_line(&mut l) {
                Ok(0) => return Next::Ended,
                Ok(_) => {
                    let t = l.trim_end();
                    if t == "0" {
                        return Next::Ended;
                    }
                    if t.starts_with("data:") || t.starts_with(':') {
                        return Next::Line(t.to_string());
                    }
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Next::Quiet,
                Err(_) => return Next::Ended,
            }
        }
    }

    /// The first line containing `what` within `within`; else what came instead.
    pub fn until(&mut self, what: &str, within: Duration) -> Result<String, Vec<Next>> {
        let until = Instant::now() + within;
        let mut seen = Vec::new();
        loop {
            match self.next(until.saturating_duration_since(Instant::now())) {
                Next::Line(l) if l.contains(what) => return Ok(l),
                Next::Line(l) => seen.push(Next::Line(l)),
                other => {
                    seen.push(other);
                    return Err(seen);
                }
            }
        }
    }

    /// Whether the stream ends within `within` (lines before the end are passed over).
    pub fn ends_within(&mut self, within: Duration) -> bool {
        let until = Instant::now() + within;
        loop {
            match self.next(until.saturating_duration_since(Instant::now())) {
                Next::Ended => return true,
                Next::Quiet => return false,
                Next::Line(_) => {}
            }
        }
    }

    /// The events (`data: …`, comments left out) that come within `within`.
    pub fn events(&mut self, within: Duration) -> Vec<String> {
        let until = Instant::now() + within;
        let mut out = Vec::new();
        loop {
            match self.next(until.saturating_duration_since(Instant::now())) {
                Next::Line(l) if l.starts_with("data:") => out.push(l),
                Next::Line(_) => {}
                _ => return out,
            }
        }
    }
}
