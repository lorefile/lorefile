//! `retired:` (format 5 spec, D6, build step 10): a definition that was replaced stays, so nothing
//! built on it breaks. `describe` says so first, `summary` counts it without showing it, `search`
//! and `list` show it last and marked, a check of a retired action answers as before with a note,
//! and `validate` warns (W163) about what still points at it. `set_retired` writes it. Every
//! space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-retired-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn cli_text(dir: &Path, args: &[&str]) -> String {
    let out = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// One MCP session over stdio (`--allow-edit` when asked): one reply per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = bin().args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn text(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

const MANIFEST: &str = "name: shop\nformat: 5\n";
const SOURCE: &str = "connection: wh\nkind: bigquery\ndescription: The warehouse.\n";
const ORDER: &str = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number, description: What was paid. }\n";
const GUARDRAIL: &str = "constraints:\n  - id: OR-001\n    name: An amount is never below zero\n    applies_to: Order\n    rule: amount >= 0\n    severity: block\n    owner: Finance\n";

fn metrics(gross_retired: bool) -> String {
    let retired = if gross_retired { "    retired:\n      since: 2026-11-03\n      use: net_revenue\n      reason: Gross counted refunded orders.\n" } else { "" };
    format!(
        "metrics:\n  - metric: gross_revenue\n    description: Revenue before refunds.\n    owner: Finance\n    basis: transactional\n    unit: USD\n{}    source: {{ connection: wh, table: orders, measure: sum(amount) }}\n  - metric: net_revenue\n    description: Revenue after refunds.\n    owner: Finance\n    basis: transactional\n    unit: USD\n    source: {{ connection: wh, table: orders, filter: \"refunded = false\", measure: sum(amount) }}\n",
        retired
    )
}

fn actions(refund_retired: bool) -> String {
    let retired = if refund_retired { "    retired: { since: 2026-11-03, use: issue_refund }\n" } else { "" };
    format!("actions:\n  - action: refund_order\n    description: Refund an order.\n    inputs: {{ order: Order }}\n{}  - action: issue_refund\n    description: Refund an order, the new way.\n    inputs: {{ order: Order }}\n", retired)
}

fn shop(tag: &str, retired: bool) -> Space {
    let m = metrics(retired);
    let a = actions(retired);
    Space::new(tag, &[("ontology.yaml", MANIFEST), ("sources/wh.yaml", SOURCE), ("types/order.yaml", ORDER), ("constraints/orders.yaml", GUARDRAIL), ("logic/metrics.yaml", &m), ("actions/refunds.yaml", &a)])
}

#[test]
fn a_retired_metric_is_said_first_counted_and_listed_last() {
    let sp = shop("metric", true);
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "W163").is_empty(), "nothing points at gross_revenue: {:?}", ds);

    // describe: the retired lines first, in the answer and in the words
    let j = cli(&sp.0, &["describe", "gross_revenue"]);
    let first = j.as_object().unwrap().keys().next().cloned();
    assert_eq!(first.as_deref(), Some("retired"), "{}", j);
    assert_eq!(j["retired"]["words"][0], "RETIRED on 3 Nov 2026. Use net_revenue.", "{}", j);
    assert_eq!(j["retired"]["words"][1], "Why: Gross counted refunded orders.", "{}", j);
    let md = cli_text(&sp.0, &["describe", "gross_revenue"]);
    assert!(md.starts_with("RETIRED on 3 Nov 2026. Use net_revenue.\nWhy: Gross counted refunded orders."), "{}", md);
    // the one that replaced it says nothing about retiring
    assert!(cli(&sp.0, &["describe", "net_revenue"]).get("retired").is_none());

    // search: the retired one after the current one, marked
    let hits = cli(&sp.0, &["search", "revenue"]);
    let hits = hits["hits"].as_array().or_else(|| hits.as_array()).cloned().unwrap_or_else(|| panic!("{}", hits));
    let at = |n: &str| hits.iter().position(|h| h["name"] == n).unwrap_or_else(|| panic!("{} not found: {:?}", n, hits));
    assert!(at("net_revenue") < at("gross_revenue"), "{:?}", hits);
    assert!(hits[at("gross_revenue")]["snippet"].as_str().unwrap_or("").starts_with("(retired, use net_revenue)"), "{:?}", hits[at("gross_revenue")]);

    // summary counts it and never names it; list puts it last and marks it
    let r = mcp(&sp.0, false, &[("summary", json!({})), ("list", json!({ "kind": "metric" }))]);
    let summary = text(&r[0]);
    // gross_revenue and the action refund_order
    assert!(summary.contains("2 retired, not shown: `describe` says what replaced each."), "{}", summary);
    assert!(!summary.contains("gross_revenue") && !summary.contains("**refund_order**"), "{}", summary);
    assert!(summary.contains("net_revenue"), "{}", summary);
    let list = text(&r[1]);
    let net = list.find("- net_revenue").unwrap_or_else(|| panic!("{}", list));
    let gross = list.find("- gross_revenue").unwrap_or_else(|| panic!("{}", list));
    assert!(net < gross, "{}", list);
    let line = list[gross..].lines().next().unwrap();
    assert!(line.ends_with("(retired, use net_revenue)"), "{}", line);
}

#[test]
fn a_check_of_a_retired_action_gives_the_same_verdict_with_the_note() {
    let old = shop("action-old", false);
    let new = shop("action-new", true);
    for (order, want) in [(r#"order={"order_id":"o1","amount":5}"#, "pass"), (r#"order={"order_id":"o2","amount":-1}"#, "fail")] {
        let before = cli(&old.0, &["check", "refund_order", order]);
        let after = cli(&new.0, &["check", "refund_order", order]);
        assert_eq!(before["verdict"], want, "{}", before);
        assert_eq!(after["verdict"], before["verdict"], "retiring never changes a verdict: {}", after);
        assert_eq!(after["results"], before["results"], "{}", after);
        let notes: Vec<&str> = after["notes"].as_array().unwrap().iter().filter_map(|n| n.as_str()).collect();
        assert!(notes.contains(&"retired on 3 Nov; use issue_refund"), "{:?}", notes);
        assert!(!before["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap_or("").contains("retired")), "{}", before);
    }
}

#[test]
fn a_word_that_still_means_a_retired_entity_is_w163() {
    let sp = Space::new(
        "word",
        &[
            ("ontology.yaml", MANIFEST),
            ("types/vendor.yaml", "entity: Vendor\ndescription: Who we bought from, before suppliers.\nproperties:\n  vendor_id: { type: string, key: true }\nretired: { since: 2026-11-03, use: Supplier }\n"),
            ("types/supplier.yaml", "entity: Supplier\ndescription: Who we buy from.\nproperties:\n  supplier_id: { type: string, key: true }\n"),
            ("glossary.yaml", "terms:\n  - term: seller\n    means: Vendor\n"),
        ],
    );
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    let w = coded(&ds, "W163");
    assert_eq!(w, vec!["word seller means Vendor, which was retired on 3 Nov 2026: point it at Supplier.".to_string()], "{:?}", ds);
    // pointed at the successor, the warning goes
    fs::write(sp.0.join("glossary.yaml"), "terms:\n  - term: seller\n    means: Supplier\n").unwrap();
    assert!(coded(&diags(&sp.0), "W163").is_empty());
}

#[test]
fn set_retired_writes_it_and_an_empty_since_brings_it_back() {
    let sp = shop("set", false);
    let r = mcp(
        &sp.0,
        true,
        &[(
            "propose_patch",
            json!({ "op": "set_retired", "kind": "metric", "name": "gross_revenue", "since": "2026-11-03", "use": "net_revenue", "why": "Gross counted refunded orders.", "reason": "Finance replaced it." }),
        )],
    );
    // `why` is the file's `reason:`; the op's own `reason` says why the change was sent
    let t = text(&r[0]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", t);
    let yaml = sp.read("logic/metrics.yaml");
    assert!(yaml.contains("retired:") && yaml.contains("use: net_revenue") && yaml.contains("reason: Gross counted refunded orders."), "{}", yaml);
    assert!(!yaml.contains("Finance replaced it."), "{}", yaml);
    let j = cli(&sp.0, &["describe", "gross_revenue"]);
    assert_eq!(j["retired"]["words"][0], "RETIRED on 3 Nov 2026. Use net_revenue.", "{}", j);
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));

    // a field of an entity, written as one word before
    let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "set_retired", "kind": "entity", "name": "Order", "field": "amount", "since": "2026-11-03" }))]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", text(&r[0]));
    assert!(sp.read("types/order.yaml").contains("retired:"), "{}", sp.read("types/order.yaml"));
    let order = cli(&sp.0, &["describe", "Order"]);
    let amount = order["properties"].as_array().unwrap().iter().find(|p| p["name"] == "amount").cloned().unwrap();
    assert_eq!(amount["retired"]["since"], "2026-11-03", "{}", order);
    assert_eq!(amount["type"], "number", "{}", order);

    // an empty `since` brings it back
    let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "set_retired", "kind": "metric", "name": "gross_revenue", "since": "" }))]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", text(&r[0]));
    assert!(!sp.read("logic/metrics.yaml").contains("retired:"), "{}", sp.read("logic/metrics.yaml"));

    // never a guardrail, and never `use` without the day
    let r = mcp(
        &sp.0,
        true,
        &[
            ("propose_patch", json!({ "op": "set_retired", "kind": "guardrail", "name": "OR-001", "since": "2026-11-03" })),
            ("propose_patch", json!({ "op": "set_retired", "kind": "action", "name": "refund_order", "since": "", "use": "issue_refund" })),
        ],
    );
    assert!(text(&r[0]).contains("a guardrail is never retired"), "{}", text(&r[0]));
    assert!(text(&r[1]).contains("set_retired needs `since`"), "{}", text(&r[1]));
    assert!(!sp.read("actions/refunds.yaml").contains("retired"), "{}", sp.read("actions/refunds.yaml"));
}
