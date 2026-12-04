//! The PR #27 security review's S7: N unclosed `[` cost the parser N² before it gave up, so a 39 KB
//! proposal held the server for 38 s. A file whose brackets nest past 64 is refused in one sentence
//! before any parser reads it. Every space here is made up. No test starts a server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "review27_migrate_helpers.rs"]
mod helpers;

use helpers::*;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------
// S7. Brackets nested deep
// ---------------------------------------------------------------------------------------------

#[test]
fn s7_brackets_nested_past_64_are_refused_before_the_parser_reads_them() {
    let d = Dir::new("deep");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    // 40,000 unclosed `[`: 0.4.0 spent seconds on each read of it before "recursion limit exceeded"
    d.write("types/thing.yaml", &format!("entity: Thing\ndescription: A thing.\nproperties:\n  thing_id: {{ type: string, key: true }}\nextra:\n  k: {}\n", "[".repeat(40_000)));
    d.write("types/fine.yaml", &format!("entity: Fine\ndescription: Nested, but not deep.\nproperties:\n  fine_id: {{ type: string, key: true }}\nextra:\n  k: {}1{}\n", "[".repeat(60), "]".repeat(60)));
    let t = Instant::now();
    let es = errors(&d.0);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert_eq!(es.iter().filter(|e| e.contains("types/thing.yaml nests lists or maps in brackets ([ ], { }) more than 64 deep, so Lorefile did not read it: write it flatter.")).count(), 1, "{:?}", es);
    assert!(!es.iter().any(|e| e.contains("types/fine.yaml")), "60 levels are read: {:?}", es);
    // a format 4 space: refused by the move as well, with nothing written
    let f4 = Dir::new("deep4");
    f4.write("ontology.yaml", "name: shop\nformat: 4\n");
    f4.write("types/thing.yaml", &format!("type: Thing\ndescription: A thing.\nproperties:\n  thing_id: {{ type: string, key: true }}\n  tags: {{ type: string, values: {} }}\n", "[".repeat(40_000)));
    let before = snapshot(&f4.0);
    let t = Instant::now();
    let (code, out, err) = migrate(&f4.0, &[]);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("more than 64 deep"), "{}", err);
    assert_eq!(snapshot(&f4.0), before);
    // and trust.yaml, which Lorefile writes, is never parsed when it is that deep
    let tr = Dir::new("deeptrust");
    tr.write("ontology.yaml", "name: shop\nformat: 5\n");
    tr.write("trust.yaml", &format!("trust: {}\n", "{a: ".repeat(40_000)));
    let t = Instant::now();
    let es = errors(&tr.0);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert!(es.iter().any(|e| e.contains("trust.yaml nests lists or maps in brackets")), "{:?}", es);
}

/// The same through MCP: `propose_change` and `propose_bundle` with 39,000 unclosed `[` (the review's
/// 38-second request) are refused in the same sentence before any step parses the text, with a
/// private definition in the space so the private check (which parses too) would run first.
#[test]
fn s7_a_deep_proposal_over_mcp_is_refused_at_once() {
    use std::io::Write;
    let d = Dir::new("deep-mcp");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    d.write("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    d.write("types/client.yaml", "entity: Client\nprivate: true\ndescription: A client.\nproperties:\n  client_id: { type: string, key: true }\n");
    let deep = format!("entity: Order\ndescription: One order.\nextra:\n  k: {}\n", "[".repeat(39_000));
    let calls = [
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_change","arguments":{"file":"types/order.yaml","content":deep,"reason":"r"}}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"propose_bundle","arguments":{"files":[{"path":"types/new.yaml","content":deep}],"reason":"r"}}}),
    ];
    let t = Instant::now();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--no-examples", "--allow-edit", "--no-history", "--dir"]).arg(&d.0).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for c in &calls {
            writeln!(stdin, "{}", c).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    let replies: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 2);
    for r in &replies {
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert_eq!(r["result"]["isError"], true, "{}", r);
        assert!(text.contains("more than 64 deep, so Lorefile did not read it"), "{}", text);
    }
    assert!(!d.0.join("types/new.yaml").exists());
}
