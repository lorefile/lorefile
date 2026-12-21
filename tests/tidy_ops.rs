//! 0.4.31: what an AI tidying a space could not do. It takes out a source nothing reads, or an open question that
//! is asked elsewhere now, and sets the space's own description, each through `propose_patch`. It reads a file's text
//! before changing it (`describe` with `yaml: true`), and `propose_change` with that text's `seen` is refused once the
//! file changed since. Every name is made up.
#![cfg(feature = "cli")]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A shop's space: Order reads shop_wh and has an open question and a decided entry; old_wh is read by nothing; the
/// guardrails file keeps a private guardrail beside a public one, and the glossary a private word beside a public one.
fn space(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-tidy-ops-{}-{}-{}", tag, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    let put = |rel: &str, text: &str| {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("ontology.yaml", "name: shop\nformat: 5\ndescription: \"shop. What this business does is not written here yet.\"\n");
    put(
        "sources/warehouses.yaml",
        "sources:\n  - connection: shop_wh\n    kind: postgres\n    description: The shop's database.\n  - connection: old_wh\n    kind: postgres\n    description: The database before the move.\n    decided:\n      - id: old-q\n        by: Sam Lee\n        statement: \"Is anything still reading old_wh?\"\n        status: open\n",
    );
    put(
        "types/order.yaml",
        "entity: Order\ndescription: One basket a shopper paid for.\nproperties:\n  order_id: { type: string, key: true, description: The shop's order number. }\nsource:\n  connection: shop_wh\n  table: orders\ndecided:\n  - id: order-q\n    by: Sam Lee\n    statement: \"Is an order one basket or one parcel?\"\n    status: open\n  - id: order-d\n    by: Sam Lee\n    at: 2026-12-01\n    statement: An order is one basket.\n    status: decided\n  - id: order-secret\n    by: Sam Lee\n    statement: \"Should the quiet discount end before the audit?\"\n    status: open\n    private: true\n",
    );
    put(
        "constraints/rules.yaml",
        "constraints:\n  - id: ORD-1\n    name: An order has a number\n    applies_to: Order\n    rule: order_id != null\n    severity: block\n    rationale: Every order is found by its number.\n  - id: ORD-2\n    name: A refund stays quiet\n    applies_to: Order\n    rule: \"true\"\n    severity: info\n    rationale: Kept between the owners.\n    private: true\n",
    );
    put("private/types/secret.yaml", "entity: Secret\ndescription: What only the owners read.\nproperties:\n  secret_id: { type: string, key: true, description: Its id. }\n");
    put("constraints/secret_rules.yaml", "constraints:\n  - id: SEC-1\n    name: A secret has an id\n    applies_to: Secret\n    rule: secret_id != null\n    severity: warn\n    rationale: Every secret is found by its id.\n  - id: ORD-3\n    name: An order is paid\n    applies_to: Order\n    rule: order_id != null\n    severity: info\n    rationale: An order counts once it is paid.\n");
    put("glossary.yaml", "terms:\n  - { term: hush order, means: Order, description: An order refunded quietly., private: true }\n  - { term: purchase, means: Order, description: What customers say. }\n");
    dir
}

/// One MCP session over stdio: `initialize`, then each request; every reply, `initialize`'s first.
fn talk(dir: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"chat"}}})).unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn call(id: u64, name: &str, args: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}

fn text(reply: &Value) -> String {
    reply["result"]["content"].as_array().map(|c| c.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

fn failed(reply: &Value) -> bool {
    reply["result"]["isError"].as_bool().unwrap_or(false)
}

#[test]
fn a_source_nothing_reads_is_taken_out_with_its_questions_and_one_still_read_is_refused() {
    let dir = space("source");
    let r = talk(&dir, &[call(1, "propose_patch", json!({ "op": "remove_source", "connection": "shop_wh", "reason": "tidy" })), call(2, "propose_patch", json!({ "op": "remove_source", "connection": "old_wh", "reason": "Nothing reads it since the move." }))]);
    assert!(failed(&r[1]) && text(&r[1]).contains("the source shop_wh is still read") && text(&r[1]).contains("Order"), "{}", text(&r[1]));
    assert!(!failed(&r[2]), "{}", text(&r[2]));
    assert!(text(&r[2]).contains("removed the source old_wh, which nothing reads; its open question went with it: “Is anything still reading old_wh?”"), "{}", text(&r[2]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_open_question_is_taken_out_and_a_decided_entry_never() {
    let dir = space("question");
    let r = talk(&dir, &[call(1, "propose_patch", json!({ "op": "remove_question", "kind": "entity", "name": "Order", "decision": "order-d", "reason": "tidy" })), call(2, "propose_patch", json!({ "op": "remove_question", "kind": "entity", "name": "Order", "decision": "order-q", "reason": "Asked in the client's space now." }))]);
    assert!(failed(&r[1]) && text(&r[1]).contains("that entry is decided"), "{}", text(&r[1]));
    assert!(!failed(&r[2]) && text(&r[2]).contains("took out the open question “Is an order one basket or one parcel?” on Order"), "{}", text(&r[2]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn describe_space_sets_the_space_s_description_within_2000_characters() {
    let dir = space("describe");
    let long = "x".repeat(2001);
    let r = talk(&dir, &[call(1, "propose_patch", json!({ "op": "describe_space", "text": "The shop's orders and where they live.", "reason": "It said nothing yet." })), call(2, "propose_patch", json!({ "op": "describe_space", "text": long, "reason": "too long" }))]);
    assert!(!failed(&r[1]) && text(&r[1]).contains("described the space"), "{}", text(&r[1]));
    assert!(failed(&r[2]) && text(&r[2]).contains("the space's description"), "{}", text(&r[2]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_ai_reads_a_file_before_it_changes_it_and_a_change_on_old_text_is_refused() {
    let dir = space("yaml");
    let p = json!(true);
    let r = talk(&dir, &[call(1, "describe", json!({ "name": "Order", "yaml": true, "include_private": p })), call(2, "describe", json!({ "name": "ORD-1", "yaml": true })), call(3, "describe", json!({ "name": "ORD-1", "yaml": true, "include_private": p }))]);
    let read: Value = serde_json::from_str(&text(&r[1])).unwrap_or_else(|_| panic!("{}", text(&r[1])));
    assert_eq!(read["file"], "types/order.yaml", "{}", read);
    assert!(read["yaml"].as_str().unwrap().contains("entity: Order") && read["seen"].as_str().unwrap().len() == 16, "{}", read);
    // a space that keeps private definitions: a file's text only with include_private (0.4.31 reviews)
    assert!(failed(&r[2]) && text(&r[2]).contains("This space keeps private definitions, so a file's text is read only with include_private: true") && !text(&r[2]).contains("A refund stays quiet"), "{}", text(&r[2]));
    assert!(!failed(&r[3]) && text(&r[3]).contains("A refund stays quiet"), "{}", text(&r[3]));
    // the change made on that text goes; one made on text that is out of date is refused, a real change in between
    let seen = read["seen"].as_str().unwrap().to_string();
    let new_text = read["yaml"].as_str().unwrap().replace("One basket a shopper paid for.", "One basket a shopper paid for, once it is paid.");
    let r = talk(&dir, &[call(1, "propose_change", json!({ "file": "types/order.yaml", "content": new_text, "reason": "Say when it counts.", "seen": seen, "include_private": p }))]);
    assert!(!text(&r[1]).contains("changed since you read it"), "{}", text(&r[1]));
    let now = fs::read_to_string(dir.join("types/order.yaml")).unwrap();
    fs::write(dir.join("types/order.yaml"), now.replace("The shop's order number.", "The shop's order number, as printed.")).unwrap();
    let r = talk(&dir, &[call(1, "propose_change", json!({ "file": "types/order.yaml", "content": new_text, "reason": "Say when it counts.", "seen": seen, "include_private": p }))]);
    assert!(failed(&r[1]) && text(&r[1]).contains("types/order.yaml changed since you read it") && text(&r[1]).contains("(nothing was written)"), "{}", text(&r[1]));
    // `seen` without include_private, on this space: refused, so no guess of the text is ever confirmed
    let r = talk(&dir, &[call(1, "propose_change", json!({ "file": "types/order.yaml", "content": new_text, "reason": "guess", "seen": "0123456789abcdef" }))]);
    assert!(failed(&r[1]) && text(&r[1]).contains("so `seen` is taken only with include_private"), "{}", text(&r[1]));
    let _ = fs::remove_dir_all(&dir);
}

/// A source a space built on this one reads is never taken out here (a shared base's source), and that space is not
/// named (0.4.31 reviews).
#[test]
fn a_source_a_space_built_on_this_one_reads_is_kept() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-tidy-ops-base-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    let put = |rel: &str, text: &str| {
        let p = top.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("base/ontology.yaml", "name: base\nformat: 5\ndescription: What every customer has.\n");
    put("base/types/campaign.yaml", "entity: Campaign\ndescription: One paid push.\nproperties:\n  campaign_id: { type: string, key: true, description: Its id. }\n");
    put("base/sources/shared.yaml", "sources:\n  - connection: shared_wh\n    kind: bigquery\n    description: The warehouse every customer's tables are in.\n");
    put("client-globex/ontology.yaml", "name: client-globex\nformat: 5\ndescription: Globex.\nuses:\n  - { space: base }\n");
    put("client-globex/types/spend.yaml", "entity: GlobexSpend\ndescription: Globex's spend.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\nsource:\n  connection: shared_wh\n  table: globex.spend\n");
    let r = talk(&top.join("base"), &[call(1, "propose_patch", json!({ "op": "remove_source", "connection": "shared_wh", "reason": "Nothing here reads it." }))]);
    assert!(failed(&r[1]) && text(&r[1]).contains("the source shared_wh is still read by a space built on this one") && !text(&r[1]).contains("client-globex"), "{}", text(&r[1]));
    let _ = fs::remove_dir_all(&top);
}

/// Over HTTP, an AI that may not read private definitions: `remove_question` on a private open question is refused as
/// private, its words never read back; `describe {yaml}` and `seen` are refused on a space that keeps private ones.
#[test]
fn an_ai_that_may_not_read_private_definitions_is_never_read_them_back() {
    use lorefile::{ServeOptions, Server, TokenSpec, Tokens};
    let dir = space("http");
    let server = Server::start(&dir, &ServeOptions::new().login_token("tidy-ops-login-0123456789abcdefghijklm").agent_token("tidy-ops-agent-0123456789abcdefghijklm")).unwrap();
    let token = Tokens::open(&dir).unwrap().add("nightly", &TokenSpec::propose()).unwrap();
    let addr = server.addr();
    let ask = |args: Value, tool: &str| -> Value {
        use std::io::Read;
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string();
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        let req = format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", addr, token, body.len(), body);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let json = out.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        serde_json::from_str(json.trim()).unwrap_or_else(|_| panic!("{}", out))
    };
    let r = ask(json!({ "op": "remove_question", "kind": "entity", "name": "Order", "decision": "order-secret", "reason": "tidy" }), "propose_patch");
    assert!(failed(&r) && !text(&r).contains("quiet discount"), "{}", text(&r));
    let r = ask(json!({ "name": "Order", "yaml": true }), "describe");
    assert!(failed(&r) && text(&r).contains("This space keeps private definitions") && !text(&r).contains("quiet discount"), "{}", text(&r));
    let r = ask(json!({ "file": "types/order.yaml", "content": "entity: Order\n", "reason": "guess", "seen": "0123456789abcdef" }), "propose_change");
    assert!(failed(&r) && text(&r).contains("so `seen` is taken only with include_private"), "{}", text(&r));
    server.stop().unwrap();
    let _ = fs::remove_dir_all(&dir);
}
