//! 0.4.29: an AI connected over MCP suggests a layout of spaces on its own when one customer's definitions sit
//! beside the business's own. Lorefile tells it how when it connects; `summary` and a save's answer say W195, with
//! its fix, the moment a space looks like that; the AI raises it with the user and never moves anything unasked.
//! Every name is made up (Acme, Globex).
#![cfg(feature = "cli")]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A space of an agency's own side (retainers, invoices, engagements) and `acme` of one customer's entities.
fn space(tag: &str, acme: &[&str]) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-space-layout-{}-{}-{}", tag, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: agency-ops\nformat: 5\n").unwrap();
    for name in ["Retainer", "Invoice", "Engagement"].iter().chain(acme) {
        let description = if let Some(rest) = name.strip_prefix("Acme") { format!("The {} rows of Acme, as its shop exports them.", rest) } else { format!("One {} of the agency.", name.to_lowercase()) };
        fs::write(dir.join(format!("types/{}.yaml", name.to_lowercase())), format!("entity: {}\ndescription: {}\nproperties: {{ id: {{ type: string, key: true }}, amount: number }}\n", name, description)).unwrap();
    }
    dir
}

/// One MCP session: `initialize`, then each request; every reply, `initialize`'s first.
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
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn answer(reply: &Value) -> Value {
    serde_json::from_str(&text(reply)).unwrap_or_else(|_| json!({ "text": text(reply) }))
}

const FOUR: [&str; 4] = ["AcmeOrders", "AcmeRefunds", "AcmeSessions", "AcmeShipments"];

/// What every AI that may suggest is told at `initialize`: when to suggest the layout, what it is, that it is only
/// suggested, and which ops do it. (A connection that only reads: `mcp::tests::a_reader_hears_the_kinds_sentence_for_reading`.)
#[test]
fn the_instructions_say_when_and_how_to_suggest_the_layout() {
    let dir = space("words", &[]);
    let r = talk(&dir, &[]);
    let words = r[0]["result"]["instructions"].as_str().unwrap();
    for said in [
        "When some definitions in a space belong to one customer, brand, store, region or tenant the business serves (several entities named after it, or reading where its own tables are), suggest a layout of spaces to the user, and never make it unasked:",
        "one internal space for the business's own side;",
        "a shared base for what every customer has in common, its entities named for what they are (`Orders`, not `AcmeOrders`), with where a customer's tables are (its schema, dataset, catalog or database) written `{{customer_tables}}` in each binding's table and declared in the base with a `default:` that names no customer;",
        "one space per customer that builds on the base (`uses: [{ space: <base> }]` and `params: { customer_tables: … }` in its `ontology.yaml`), holding only that customer's bindings and specifics.",
        "Once the user agrees, send `split_space` or `move` (each waits for a person), never an add in one space and a delete in another.",
        "(W195)",
        "When the business reads them side by side and no customer reads its own, keep one space and make each customer's table a kind of one entity (`extends`), as below.",
    ] {
        assert!(words.contains(said), "missing {:?} in {}", said, words);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The save that makes the fifth: its answer names W195 with the fix, as a question for the user (never a fix to
/// make alone); the corrected one is never sent round again for it.
#[test]
fn the_save_that_makes_the_fifth_hears_it_with_its_fix() {
    let dir = space("save", &FOUR);
    let r = talk(&dir, &[call(1, "summary", json!({}))]);
    assert!(!text(&r[1]).contains("W195"), "four are not enough: {}", text(&r[1]));
    let add = json!({ "op": "add_type", "name": "AcmeCustomers", "description": "One of Acme's customers, as its shop knows them.", "properties": { "id": { "type": "string", "key": true }, "email_domain": "string" }, "reason": "Acme sent its customer table" });
    let a = answer(&talk(&dir, &[call(3, "propose_patch", add.clone())])[1]);
    let w: Vec<&Value> = a["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W195").collect();
    assert_eq!(w.len(), 1, "{}", a);
    assert!(w[0]["message"].as_str().unwrap().starts_with("5 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 2 more): they look like one customer's"), "{}", w[0]);
    let fix = w[0]["fix"].as_str().unwrap();
    assert!(fix.starts_with("Tell the user what you saw and suggest a layout; change nothing unless they agree.") && fix.contains("`{{customer_tables}}`") && fix.contains("a `default:` that names no customer") && fix.contains("`split_space {new_space, names: [{kind, name}]}`"), "{}", fix);
    assert!(a["still_open"].is_null(), "a layout is never the agent's to fix alone: {}", a);
    let id = a["queued"].as_str().expect("queued for a person").to_string();
    let note = a["note"].as_str().unwrap();
    assert!(note.contains("it asks 1 question about what it changes") && note.contains("Never change something only to make a question go away") && note.contains(&format!("`replaces: \"{}\"`", id)), "{}", note);
    // sent again as the corrected one: it still asks, and is never sent round again for that alone
    let mut again = add;
    again["replaces"] = json!(id);
    let b = answer(&talk(&dir, &[call(4, "propose_patch", again)])[1]);
    let note = b["note"].as_str().unwrap();
    assert!(note.contains("it still asks 1 question") && note.contains("don't send it again for it alone") && !note.contains("replaces:"), "{}", note);
    let _ = fs::remove_dir_all(&dir);
}

/// A space that already looks like that: `summary`, the first thing an AI reads, suggests the layout on a line of its
/// own, apart from what is wrong (and after it, when something is); `lorefile validate` says it too.
#[test]
fn summary_and_validate_say_it_of_a_space_that_looks_mixed() {
    let dir = space("summary", &["AcmeCustomers", "AcmeOrders", "AcmeRefunds", "AcmeSessions", "AcmeShipments", "AcmeReturns"]);
    let summary = text(&talk(&dir, &[call(1, "summary", json!({}))])[1]);
    assert!(summary.contains("\n\nA layout of spaces to suggest (W195): 6 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 3 more): they look like one customer's"), "{}", summary);
    assert!(summary.contains("each can be a kind of one shared entity (`extends`). Suggest a layout to the user (a space per customer on a shared base when each reads its own, or kinds of one entity in one space when the business reads them side by side); if the user wants a space per customer and the shared shapes sit in that customer's own space today (its tables are kinds of them), `split_space` with `as_base: true` moves them into a new base that space builds on, in one change, once what moves names no customer; change nothing unless they agree.\n"), "{}", summary);
    assert!(!summary.contains("Still wrong in how this space is modelled"), "nothing in it is wrong: {}", summary);
    // with something wrong too: that paragraph first, the layout after it
    fs::write(dir.join("types/retainer.yaml"), "entity: Retainer\ndescription: One retainer of the agency.\nproperties: { monthly_fee: number }\n").unwrap();
    let summary = text(&talk(&dir, &[call(1, "summary", json!({}))])[1]);
    let (wrong, layout) = (summary.find("Still wrong in how this space is modelled: 1 entity with no key (W171)").expect(&summary), summary.find("A layout of spaces to suggest (W195)").expect(&summary));
    assert!(wrong < layout && !summary[wrong..layout].contains("W195") && !summary[wrong..layout].contains("AcmeCustomers"), "{}", summary);
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success() && out.contains("W195") && out.contains("6 entities start with `Acme`"), "a warning, never an error: {}", out);
    let _ = fs::remove_dir_all(&dir);
}

/// 0.4.29 review: an AI that may not suggest here (a token that only reads; a customer key the same way) never
/// hears the layout of spaces in `summary`; one that may suggest still does.
#[test]
fn summary_says_it_only_to_an_ai_that_may_suggest() {
    use std::io::Read;
    use std::net::TcpStream;
    use std::time::{Duration, Instant};
    const LOGIN: &str = "space-layout-login-0123456789abcdef";
    const AGENT: &str = "space-layout-agent-0123456789abcdef";
    let port = 7429;
    let dir = space("http", &["AcmeCustomers", "AcmeOrders", "AcmeRefunds", "AcmeSessions", "AcmeShipments", "AcmeReturns"]);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["token", "add", "reports", "--level", "read", "--json", "--dir"]).arg(&dir).output().unwrap();
    let reader = serde_json::from_slice::<Value>(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))["token"].as_str().unwrap().to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--token", LOGIN, "--agent-token", AGENT, "--no-examples"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let summary = |bearer: &str| -> String {
        let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"summary","arguments":{}}}).to_string();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(s, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", port, bearer, body.len(), body).unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw);
        String::from_utf8_lossy(&raw).into_owned()
    };
    let (full, read) = (summary(AGENT), summary(&reader));
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
    assert!(full.contains("A layout of spaces to suggest (W195)"), "{}", full);
    assert!(read.contains("200 OK") && read.contains("Acme") && !read.contains("W195") && !read.contains("split_space"), "{}", read);
}

/// 0.4.31: `validate` asked about one of propose_patch's ops says it is an op and where to send it, never "unknown
/// action": an AI that checked a split that way read "unknown action `split_space`" as "this can't be done".
#[test]
fn validate_given_an_op_says_to_send_it_with_propose_patch() {
    let dir = space("op-names", &FOUR);
    let replies = talk(&dir, &[call(1, "validate", json!({ "action": "split_space", "inputs": {} })), call(2, "validate", json!({ "action": "merge_space", "inputs": {} })), call(3, "validate", json!({ "action": "add_type", "inputs": {} })), call(4, "validate", json!({ "action": "ship_it", "inputs": {} }))]);
    let said = |i: usize| text(&replies[i]);
    assert_eq!(said(1), "`split_space` is a change to the space, not one of its actions: a check (`validate`, `lorefile check`) runs an action the business does. An AI sends it with propose_patch, which checks it when it is sent and keeps it for a person to accept; on the command line, `lorefile space split`.");
    assert!(said(2).starts_with("`merge_space` is a change to the space") && said(2).ends_with("which keeps it for a person to accept; on the command line, `lorefile space merge`."), "{}", said(2));
    assert!(said(3).starts_with("`add_type` is a change to the space") && said(3).ends_with("which checks it."), "{}", said(3));
    // a name that is no op is still an unknown action
    assert!(said(4).contains("unknown action `ship_it`"), "{}", said(4));
    for i in 1..=3 {
        assert!(!said(i).contains("unknown action") && !said(i).contains("include_private"), "{}", said(i));
    }
    let _ = fs::remove_dir_all(&dir);
}

/// 0.4.31 (L4): the instructions say what Lorefile keeps is what things mean, not the work itself, so an AI never
/// makes it a task tracker, and an open question is never how the work stands.
#[test]
fn the_instructions_say_the_work_itself_stays_in_the_tool_that_runs_it() {
    let dir = space("work", &[]);
    let replies = talk(&dir, &[]);
    let said = replies[0]["result"]["instructions"].as_str().unwrap_or("").to_string();
    assert!(said.contains("Lorefile keeps what things mean and where they live, not the work itself: tasks, deadlines, who owes what and whether an invoice is paid stay in the tool that runs the work") && said.contains("An open question asks what a definition should say, never how the work stands."), "{}", said);
    let _ = fs::remove_dir_all(&dir);
}
