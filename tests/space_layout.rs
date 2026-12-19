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

const FOUR: [&str; 4] = ["AcmeOrders", "AcmeRefunds", "AcmeSessions", "AcmeSpendGoogleDma"];

/// What every AI that may suggest is told at `initialize`: when to suggest the layout, what it is, that it is only
/// suggested, and which ops do it. (A connection that only reads: `mcp::tests::a_reader_hears_the_kinds_sentence_for_reading`.)
#[test]
fn the_instructions_say_when_and_how_to_suggest_the_layout() {
    let dir = space("words", &[]);
    let r = talk(&dir, &[]);
    let words = r[0]["result"]["instructions"].as_str().unwrap();
    for said in [
        "When some definitions in a space belong to one customer, brand, store, region or tenant the business serves (several entities named after it, or reading its own dataset), suggest a layout of spaces to the user, and never make it unasked:",
        "one internal space for the business's own side;",
        "a shared base for what every customer has in common, its entities named for what they are (`SpendGoogleDma`, not `AcmeSpendGoogleDma`), with the customer's dataset written `{{dataset}}` in each binding's table;",
        "one space per customer that builds on the base (`uses: [{ space: <base> }]` and `params: { dataset: … }` in its `ontology.yaml`), holding only that customer's bindings and specifics.",
        "Once the user agrees, send `split_space` or `move` (each waits for a person), never an add in one space and a delete in another.",
        "(W195)",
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
    assert!(fix.starts_with("Tell the user what you saw and suggest a layout of spaces; change nothing unless they agree.") && fix.contains("`split_space {new_space, names: [{kind, name}]}`"), "{}", fix);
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
    let dir = space("summary", &["AcmeCustomers", "AcmeOrders", "AcmeRefunds", "AcmeSessions", "AcmeSpendGoogleDma", "AcmeSpendMetaDaily"]);
    let summary = text(&talk(&dir, &[call(1, "summary", json!({}))])[1]);
    assert!(summary.contains("\n\nA layout of spaces to suggest (W195): 6 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 3 more): they look like one customer's"), "{}", summary);
    assert!(summary.contains("keeps them apart (`split_space`). Suggest the layout to the user: one internal space for the business's own side, a shared base for what every customer has in common, and a space per customer built on it; change nothing unless they agree.\n"), "{}", summary);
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
