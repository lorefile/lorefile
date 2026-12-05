//! A helper command an MCP client starts (Claude Desktop, Open WebUI), answered by the library in
//! this process: `cargo run --example mcp_helper -- examples/ecommerce`. What the client suggests is
//! queued for a person; nothing is written. (#38, experimental: `lorefile::McpSession`.)

fn main() -> Result<(), lorefile::Error> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "examples/ecommerce".into());
    let mut session = lorefile::McpSession::open(&dir, &lorefile::McpOptions::new())?;
    let stdin = std::io::stdin();
    session.run(stdin.lock(), std::io::stdout().lock())
}
