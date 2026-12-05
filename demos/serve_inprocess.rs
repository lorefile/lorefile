//! Lorefile's server inside an app: start it on a space, answer one request, stop it. It prints
//! nothing but what this program prints. `cargo run --example serve_inprocess --no-default-features
//! --features serve -- examples/ecommerce`. (#38, experimental: `lorefile::Server`.)

use std::io::{Read, Write};

fn main() -> Result<(), lorefile::Error> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "examples/ecommerce".into());
    let server = lorefile::Server::start(&dir, &lorefile::ServeOptions::new())?;
    // what the app's own settings screen would show: where agents connect (never the login link)
    println!("agents connect to {}", server.mcp_url());
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let mut s = std::net::TcpStream::connect(server.addr()).map_err(|e| lorefile::Error::Io { message: e.to_string() })?;
    let req = format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", server.addr(), server.agent_token(), ping.len(), ping);
    s.write_all(req.as_bytes()).map_err(|e| lorefile::Error::Io { message: e.to_string() })?;
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    println!("{}", reply.lines().next().unwrap_or(""));
    server.stop()
}
