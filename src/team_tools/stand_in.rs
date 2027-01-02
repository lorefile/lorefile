//! The stand-in MCP of the unit tests: the one the integration tests have (`tests/support/mcp.rs`), under a made-up public
//! name that leads to this computer.

#[path = "../../tests/support/mcp.rs"]
mod mcp;
pub use mcp::{a_real_ones_shape, page_of, tool, Mcp, Rules};

/// One at `https://mcp.<name>.example`, with its sign-in server at `https://login.<name>.example`.
pub fn up(name: &str, rules: Rules) -> Mcp {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (host, login) = (format!("mcp.{}.example", name), format!("login.{}.example", name));
    for h in [&host, &login] {
        super::outside::stand_ins::set(h, Some(l.local_addr().unwrap()));
    }
    Mcp::on(l, format!("https://{}", host), host, login, rules)
}
