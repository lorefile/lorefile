//! Lorefile 0.3.4, end to end with the real binary: what a check decides about links (B1), what a
//! row that leaves a field out reads (B2), and the format-4 additions. Every space here is a
//! made-up business written for the test.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-f4-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        let s = Space(dir);
        for (rel, text) in files {
            s.write(rel, text);
        }
        s
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// One MCP session over stdio (`--allow-edit` when asked): one reply per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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

/// One rule's outcome: (id, passed, error).
type Outcome = (String, bool, Option<String>);

/// `check` as (verdict, outcomes, notes).
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (String, Vec<Outcome>, Vec<String>) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    let j = cli(dir, &args);
    let results = j["results"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["passed"].as_bool().unwrap(), r["error"].as_str().map(|e| e.to_string()))).collect();
    let notes = j["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    (j["verdict"].as_str().unwrap().to_string(), results, notes)
}

fn outcome<'a>(rs: &'a [Outcome], id: &str) -> Option<&'a Outcome> {
    rs.iter().find(|r| r.0 == id)
}

// ---------------- B1: links between two entities keyed `id` ----------------

/// GAPS B1's three-file repro, with made-up names: a connector and a workspace both keyed `id`,
/// a rule on the link, and an action that takes both ends.
fn connectors(via: Option<&str>) -> Space {
    let link = match via {
        Some(v) => format!("relationships:\n  for_workspace: {{ to: Workspace, cardinality: many-to-one, description: The workspace it belongs to., via: {} }}\n", v),
        None => "relationships:\n  for_workspace: { to: Workspace, cardinality: many-to-one, description: The workspace it belongs to. }\n".to_string(),
    };
    let conn = format!("entity: Connector\ndescription: A data connector.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  workspace_id: {{ type: string, description: The workspace's id. }}\n{}", link);
    // one number in 0.4.x: `via:` needs nothing of the manifest
    let format = "";
    let sp = Space::new(
        "b1",
        &[
            ("ontology.yaml", &format!("name: connectors\nformat: 5\nversion: 0.1.0\n{}", format)),
            ("types/workspace.yaml", "entity: Workspace\ndescription: A customer's workspace.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  locked: { type: boolean, description: Locked by support. }\n"),
            ("types/connector.yaml", &conn),
            ("constraints/connectors.yaml", "constraints:\n  - { id: CN-001, name: No pausing in a locked workspace, applies_to: Connector.for_workspace, rule: workspace.locked != true, severity: block, rationale: Support has the workspace. }\n"),
            ("actions/pause.yaml", "action: pause_connector\ndescription: Pause a connector.\ninputs: { workspace: Workspace, connector: Connector }\n"),
        ],
    );
    sp
}

#[test]
fn b1_a_rows_own_key_is_never_read_as_its_link() {
    // conn.workspace_id = ws1 and a locked ws1: 0.3.2 said "not linked (c1's id is c1)" and passed
    let sp = connectors(None);
    let (verdict, results, notes) = check(&sp.0, "pause_connector", &[r#"connector={"id":"c1","workspace_id":"ws1"}"#, r#"workspace={"id":"ws1","locked":true}"#]);
    assert_eq!(verdict, "fail", "{:?} {:?}", results, notes);
    assert!(!outcome(&results, "CN-001").unwrap().1);
    assert!(!notes.iter().any(|n| n.contains("c1's id is c1")), "{:?}", notes);
    // and validate says the ends can't be told apart
    let ds = diags(&sp.0);
    let w = coded(&ds, "W135");
    assert_eq!(w.len(), 1, "{:?}", ds);
    assert!(w[0].contains("Connector.for_workspace") && w[0].contains("via:"), "{}", w[0]);
}

#[test]
fn b1_via_names_the_field_that_holds_the_other_ends_key() {
    let sp = connectors(Some("workspace_id"));
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
    assert!(coded(&diags(&sp.0), "W135").is_empty());
    // linked: the rule runs and blocks, with no "treated as linked"
    let j = cli(&sp.0, &["check", "pause_connector", r#"connector={"id":"c1","workspace_id":"ws1"}"#, r#"workspace={"id":"ws1","locked":true}"#]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    let r = j["results"].as_array().unwrap().iter().find(|r| r["id"] == "CN-001").unwrap();
    assert!(r.get("note").is_none() || r["note"].is_null(), "{}", r);
    // not linked: the rule is about another pair, and the notes say how the rows say so
    let (verdict, results, notes) = check(&sp.0, "pause_connector", &[r#"connector={"id":"c2","workspace_id":"ws2"}"#, r#"workspace={"id":"ws1","locked":true}"#]);
    assert_eq!(verdict, "pass", "{:?} {:?}", results, notes);
    assert!(notes.iter().any(|n| n.contains("CN-001") && n.contains("c2's workspace_id is ws2")), "{:?}", notes);
}

#[test]
fn b1_a_via_field_neither_end_has_is_an_error() {
    let sp = connectors(Some("workspace"));
    let e = coded(&diags(&sp.0), "E030");
    assert_eq!(e.len(), 1, "{:?}", diags(&sp.0));
    assert!(e[0].contains("via: workspace"), "{}", e[0]);
}

#[test]
fn b1_via_without_format_4_is_w118() {
    let sp = connectors(Some("workspace_id"));
    sp.write("ontology.yaml", "name: connectors\nformat: 5\nversion: 0.1.0\n");
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
}

// ---------------- B2: a field a row leaves out reads as null ----------------

fn orders() -> Space {
    Space::new(
        "b2",
        &[
            ("ontology.yaml", "name: shop\nformat: 5\nversion: 0.1.0\n"),
            (
                "types/order.yaml",
                "entity: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  status: { type: string, description: Paid or not. }\n  manual_hold: { type: boolean, description: Added later by the fraud team. }\ninstances:\n  - { order_id: O-1, status: paid }\n  - { order_id: O-2, status: paid, manual_hold: true }\n",
            ),
            ("constraints/orders.yaml", "constraints:\n  - { id: OR-001, name: No refund on hold, applies_to: Order, rule: manual_hold != true, severity: block, rationale: Fraud review first. }\n  - { id: OR-002, name: Paid, applies_to: Order, rule: status == \"paid\", severity: block, rationale: Nothing to refund. }\n"),
            ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\n"),
        ],
    )
}

#[test]
fn b2_a_field_left_out_of_an_inline_row_reads_as_null_and_is_said() {
    let sp = orders();
    let (verdict, results, notes) = check(&sp.0, "refund_order", &[r#"order={"order_id":"O-9","status":"paid"}"#]);
    assert_eq!(verdict, "pass", "{:?} {:?}", results, notes);
    assert!(results.iter().all(|r| r.2.is_none()), "{:?}", results);
    assert!(notes.iter().any(|n| n == "`manual_hold` is not in the row passed as `order`; read as null (OR-001 reads it)"), "{:?}", notes);
    // a name the entity doesn't declare is still an error
    sp.write("constraints/more.yaml", "constraints:\n  - { id: OR-003, name: Undeclared, applies_to: refund_order, rule: order.nonsense == 1, severity: warn, rationale: Test. }\n");
    let (_, results, _) = check(&sp.0, "refund_order", &[r#"order={"order_id":"O-9","status":"paid"}"#]);
    assert!(outcome(&results, "OR-003").unwrap().2.is_some(), "{:?}", results);
}

#[test]
fn b2_a_field_left_out_of_an_inline_instance_reads_as_null_and_is_said() {
    let sp = orders();
    let (verdict, results, notes) = check(&sp.0, "refund_order", &["order=O-1"]);
    assert_eq!(verdict, "pass", "{:?} {:?}", results, notes);
    assert!(notes.iter().any(|n| n.contains("`manual_hold` is not in Order's inline row O-1 (`instances:`); read as null")), "{:?}", notes);
    let (verdict, _, _) = check(&sp.0, "refund_order", &["order=O-2"]);
    assert_eq!(verdict, "fail");
    // instances lists the field, as null
    let rows = cli(&sp.0, &["instances", "Order"]);
    let first = rows["rows"].as_array().or_else(|| rows.as_array()).map(|a| a[0].clone()).unwrap_or(Json::Null);
    assert!(first.get("manual_hold").map(|v| v.is_null()).unwrap_or(false), "{}", rows);
}

#[test]
fn b2_has_reads_a_declared_field_left_out_as_present_like_a_files_missing_column() {
    // a file's missing column was already null; an inline row now reads the same way
    let sp = orders();
    sp.write("constraints/orders.yaml", "constraints:\n  - { id: OR-001, name: Hold said, applies_to: Order, rule: 'has(self.manual_hold) && self.manual_hold == null', severity: warn, rationale: Test. }\n");
    let (verdict, results, _) = check(&sp.0, "refund_order", &[r#"order={"order_id":"O-9"}"#]);
    assert_eq!(verdict, "pass", "{:?}", results);
    let _ = sp.read("ontology.yaml");
}

// ---------------- B3: smaller bugs and rough edges ----------------

fn rough_edges() -> Space {
    Space::new(
        "b3",
        &[
            ("ontology.yaml", "name: rough\nformat: 5\nversion: 0.1.0\n"),
            ("sources/shop.yaml", "connection: shop\nkind: bigquery\ndescription: The warehouse.\n"),
            ("sources/later.yaml", "connection: later\nkind: todo\ndescription: Not chosen yet.\n"),
            ("sources/odd.yaml", "connection: odd\nkind: carrier_pigeon\ndescription: An unusual system.\n"),
            ("types/plan.yaml", "entity: Plan\ndescription: A price plan.\nproperties:\n  plan_id: { type: string, key: true, description: The id. }\n  package: { type: string, description: The bundle. }\nsource: { connection: shop, table: plans, key: plan_id }\n"),
            ("logic/metrics.yaml", "metrics:\n  - metric: revenue\n    description: Paid orders.\n    owner: Finance team\n    source: { connection: shop, table: orders, measure: sum(total) }\nfunctions:\n  - function: update_stage\n    description: Move a deal.\n    runs: { kind: mcp, server: shop, tool: TODO_update_stage }\n"),
            ("glossary/sales.yaml", "terms:\n  - { term: Order Form, means: Plan, description: What sales sends. }\n  - { term: takings, means: revenue, description: Money in. }\n"),
            ("glossary/billing.yaml", "terms:\n  - { term: Order Form, means: revenue, description: What billing reads. }\n"),
            ("constraints/plans.yaml", "constraints:\n  - { id: PL-001, name: Plan bundles are named, applies_to: Plan, rule: self.package != \"\", severity: warn }\n  - { id: PL-002, name: Not stale, applies_to: Plan, rule: yesterday() > timestamp(\"2020-01-01T00:00:00Z\"), severity: warn }\n"),
        ],
    )
}

#[test]
fn b3a_describe_follows_a_word_to_the_metric_it_means() {
    let sp = rough_edges();
    let j = cli(&sp.0, &["describe", "takings"]);
    assert_eq!(j["kind"], "metric", "{}", j);
    assert_eq!(j["name"], "revenue");
    assert_eq!(j["word"]["term"], "takings");
}

#[test]
fn b3defg_validate_says_what_used_to_fail_later_or_point_at_the_wrong_file() {
    let sp = rough_edges();
    let ds = diags(&sp.0);
    // d: a reserved word as a field name, said at the field
    let w = coded(&ds, "W137");
    assert!(w.iter().any(|m| m.contains("Plan.package") && m.contains("self.package")), "{:?}", w);
    // e: a function the rule language lacks, said at validate, not at check time
    let w = coded(&ds, "W104");
    assert!(w.iter().any(|m| m.contains("PL-002") && m.contains("yesterday()")), "{:?}", w);
    // f: an unknown kind, a placeholder kind and a placeholder tool
    let w = coded(&ds, "W138");
    assert!(w.iter().any(|m| m.contains("`later`") && m.contains("placeholder")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`odd`") && m.contains("doesn't know")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("update_stage") && m.contains("TODO_update_stage")), "{:?}", w);
    assert!(!w.iter().any(|m| m.contains("`shop`")), "{:?}", w);
    // g: a word with two meanings in two files names both
    let w: Vec<&Json> = ds.iter().filter(|d| d["code"] == "W117").collect();
    assert!(w.iter().any(|d| d["message"].as_str().unwrap().contains("glossary/sales.yaml") && d["message"].as_str().unwrap().contains("glossary/billing.yaml")), "{:?}", w);
    assert!(w.iter().all(|d| d["file"] != "glossary.yaml"), "{:?}", w);
}

#[test]
fn b3c_a_long_guardrail_name_with_a_comma_validates_and_an_angle_bracket_warns() {
    let sp = rough_edges();
    sp.write("constraints/more.yaml", "constraints:\n  - { id: PL-003, name: \"Don't sell a plan twice, even if asked: it costs 2%\", applies_to: Plan, rule: \"true\", severity: info }\n  - { id: PL-004, name: \"<b>bold</b>\", applies_to: Plan, rule: \"true\", severity: info }\n");
    let w = coded(&diags(&sp.0), "W136");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("PL-004"), "{}", w[0]);
}

// ---------------- item 1: decision notes ----------------

const AGENCY_METRICS: &str = "# the client's numbers\nmetrics:\n  # kept: a comment on the first metric\n  - metric: revenue\n    description: Paid store orders.\n    owner: Analytics team\n    basis: transactional\n    source: { connection: store, table: orders, filter: \"channel != 'staff'\", measure: sum(total) }\n    decided:\n      - id: D-1\n        by: Head of finance\n        at: 2026-11-20\n        source: { kind: gmail, ref: 7f3e91ab04, link: \"https://mail.example/7f3e91ab04\" }\n        statement: Revenue excludes staff orders.\n      - by: Head of finance\n        at: 2026-11-22\n        source: { kind: call, ref: kickoff }\n        statement: Refunds are netted on the order's day.\n  # kept: a comment on the second metric\n  - metric: orders\n    description: Paid store orders, counted.\n    source: { connection: store, table: orders, measure: count(*) }\n  - metric: renewal_value\n    description: What a renewal is worth.\n    source: { connection: store, table: results, measure: sum(value) }\n    decided:\n      - by: Sales lead\n        statement: The pricing page says plans renew monthly; the order form says yearly.\n        status: conflict\n        source: [{ kind: document, ref: pricing-page }, { kind: document, ref: order-form }]\n";

fn agency() -> Space {
    Space::new(
        "dec",
        &[
            ("ontology.yaml", "name: agency-client\nversion: 0.1.0\nformat: 5\n"),
            ("sources/store.yaml", "connection: store\nkind: bigquery\ndescription: The client's warehouse.\n"),
            ("logic/metrics.yaml", AGENCY_METRICS),
            ("types/settings.yaml", "entity: Settings\ndescription: The client's settings, one row.\nproperties:\n  client_id: { type: string, key: true, description: The client. }\n  margin: { type: number, description: Contribution margin. }\n  currency: { type: string, description: Reporting currency. }\ninstances:\n  - { client_id: acme, currency: USD }\n"),
            ("types/order.yaml", "entity: Order\ndescription: A store order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  discount_pct: { type: number, description: Discount given. }\nwaivers:\n  - { rule: OR-001, row: O-7, by: Founder, at: 2026-11-21, reason: A launch-partner rate agreed once. }\n"),
            ("constraints/orders.yaml", "constraints:\n  - { id: OR-001, name: Never discount, applies_to: Order, rule: discount_pct == null || discount_pct == 0, severity: block, rationale: Price integrity. }\n  - { id: OR-002, name: Orders are paid, applies_to: Order, rule: \"true\", severity: warn, rationale: Test. }\n"),
            ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\nskips:\n  - { id: OR-002, reason: A refund is how an unpaid order is undone., by: Finance lead, at: 2026-11-19, source: { kind: slack, ref: C01-finance } }\n"),
            ("glossary.yaml", "terms:\n  - { term: takings, means: revenue, description: Money in. }\n"),
        ],
    )
}

#[test]
fn item1_a_metric_carries_its_decisions_as_structure_and_describe_returns_them() {
    let sp = agency();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "W139").is_empty(), "{:?}", coded(&ds, "W139"));
    let j = cli(&sp.0, &["describe", "revenue"]);
    let d = j["decided"].as_array().unwrap();
    assert_eq!(d.len(), 2, "{}", j);
    assert_eq!(d[0]["by"], "Head of finance");
    assert_eq!(d[0]["source"]["kind"], "gmail");
    assert_eq!(d[1]["statement"], "Refunds are netted on the order's day.");
}

#[test]
fn item1_list_and_sql_find_decisions_and_the_open_conflict() {
    let sp = agency();
    let open = text(&mcp(&sp.0, false, &[("list", json!({ "kind": "decision", "status": "open" }))])[0]);
    assert!(open.contains("conflict · metric renewal_value") && open.contains("1 in all"), "open includes a conflict: {}", open);
    let r = mcp(&sp.0, false, &[("list", json!({ "kind": "decision", "status": "conflict" })), ("list", json!({ "kind": "decision", "source_kind": "gmail" })), ("list", json!({ "kind": "decision", "about": "revenue" })), ("list", json!({ "kind": "decision", "by": "finance" }))]);
    let conflict = text(&r[0]);
    assert!(conflict.contains("conflict · metric renewal_value") && conflict.contains("1 in all"), "{}", conflict);
    assert!(text(&r[1]).contains("Revenue excludes staff orders.") && text(&r[1]).contains("1 in all"), "{}", text(&r[1]));
    assert!(text(&r[2]).contains("2 in all"), "{}", text(&r[2]));
    // the skip and the waiver are decisions too
    let by = text(&r[3]);
    assert!(by.contains("skip refund_order skips OR-002") && by.contains("metric revenue"), "{}", by);
    // the SQL `decisions` table: `query` needs the `duckdb` feature (tests/README.md)
    if cfg!(feature = "duckdb") {
        let q = cli(&sp.0, &["query", "select on_kind, on_name, status, decided_by, source_kind from decisions order by on_name, decided_at"]);
        let rows = q["rows"].as_array().unwrap_or_else(|| panic!("{}", q));
        assert!(rows.len() >= 5, "{}", q);
        assert!(rows.iter().any(|r| r.to_string().contains("conflict")), "{}", q);
    }
}

#[test]
fn item1_set_metric_on_another_metric_keeps_the_decisions_and_comments() {
    let sp = agency();
    let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "set_metric", "metric": "orders", "owner": "Analytics team", "reason": "owner" }))]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", r[0]);
    let t = sp.read("logic/metrics.yaml");
    assert!(t.contains("# kept: a comment on the first metric") && t.contains("# kept: a comment on the second metric"), "{}", t);
    let j = cli(&sp.0, &["describe", "revenue"]);
    assert_eq!(j["decided"].as_array().map(|a| a.len()), Some(2), "{}", t);
    assert_eq!(cli(&sp.0, &["describe", "orders"])["owner"], "Analytics team");
}

#[test]
fn item1_every_decision_kind_is_one_op() {
    let sp = agency();
    let dec = |what: &str| json!({ "by": "Head of finance", "at": "2026-11-25", "source": { "kind": "gmail", "ref": "abc123", "link": "https://mail.example/abc123" }, "statement": what });
    let calls = vec![
        // a variant on an existing metric
        ("propose_patch", json!({ "op": "add_variant", "metric": "revenue", "when": "connector == \"copy_b\"", "connection": "store", "table": "orders_copy_b", "measure": "sum(total)", "decided": dec("The copy B rows count too."), "reason": "r" })),
        // an existing metric's filter
        ("propose_patch", json!({ "op": "set_filter", "metric": "revenue", "filter": "channel not in ('staff', 'sample')", "decided": dec("Samples are out too."), "reason": "r" })),
        // a caveat
        ("propose_patch", json!({ "op": "set_metric", "metric": "orders", "caveats": "A tracking change on 3 Nov breaks the series.", "decided": dec("The tracking break is a caveat."), "reason": "r" })),
        // a guardrail
        ("propose_patch", json!({ "op": "add_constraint", "applies_to": "Order", "name": "No discount over 30%, ever", "rule": "discount_pct == null || discount_pct <= 0.3", "severity": "block", "rationale": "Agreed cap.", "decided": dec("Discounts are capped at 30%."), "reason": "r" })),
        // a word
        ("propose_patch", json!({ "op": "add_term", "term": "net sales", "means": "Order", "decided": dec("Net sales means store orders."), "reason": "r" })),
        // a field (a control variable)
        ("propose_patch", json!({ "op": "add_property", "type": "Order", "property": "promo_active", "datatype": "boolean", "description": "A promotion ran that day.", "decided": dec("Promotions are a control."), "reason": "r" })),
        // a row (the margin)
        ("propose_patch", json!({ "op": "set_row", "type": "Settings", "key": "acme", "set": { "margin": 0.42 }, "decided": dec("The contribution margin is 42%."), "reason": "r" })),
        // a decision on its own, on a business event's metric
        ("propose_patch", json!({ "op": "add_decision", "kind": "metric", "name": "orders", "decided": dec("The autumn promotion is a one-off, not a trend."), "reason": "r" })),
    ];
    let r = mcp(&sp.0, true, &calls);
    for (i, x) in r.iter().enumerate() {
        assert!(!x["result"]["isError"].as_bool().unwrap_or(false), "op {}: {}", i, x);
    }
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "W139").is_empty(), "{:?}", coded(&ds, "W139"));
    let rows = text(&mcp(&sp.0, false, &[("list", json!({ "kind": "decision", "by": "Head of finance", "limit": 200 }))])[0]);
    for (on, what) in [("variant revenue [connector == \"copy_b\"]", "copy B"), ("metric revenue", "Samples"), ("metric orders", "tracking break"), ("guardrail OR-003", "capped"), ("word net sales", "Net sales"), ("field Order.promo_active", "control"), ("row Settings:acme", "42%"), ("metric orders", "autumn promotion")] {
        assert!(rows.lines().any(|l| l.contains(on) && l.contains(what)), "{} / {}: {}", on, what, rows);
    }
    let m = cli(&sp.0, &["describe", "revenue"]);
    assert_eq!(m["source"]["filter"], "channel not in ('staff', 'sample')");
    assert_eq!(m["decided"].as_array().unwrap().len(), 3, "{}", m);
    let settings = sp.read("types/settings.yaml");
    assert!(settings.contains("margin: 0.42"), "{}", settings);
    // the row's decision is not a field: instances doesn't list it
    let rows = cli(&sp.0, &["instances", "Settings"]);
    assert!(!rows.to_string().contains("\"decided\""), "{}", rows);
}

#[test]
fn item1_a_statement_is_our_own_words_and_a_rewrite_keeps_decisions() {
    let sp = agency();
    let r = mcp(&sp.0, true, &[
        ("propose_patch", json!({ "op": "add_decision", "kind": "metric", "name": "orders", "decided": { "by": "Finance lead", "at": "2026-11-25", "statement": "On Tue Sam wrote: count it", "source": { "kind": "gmail" } }, "reason": "r" })),
        ("propose_patch", json!({ "op": "add_decision", "kind": "metric", "name": "orders", "decided": { "by": "sam@client.example", "at": "2026-11-25", "statement": "Count it.", "source": { "kind": "gmail" } }, "reason": "r" })),
        // a whole new text that leaves revenue's decisions out
        ("propose_change", json!({ "file": "logic/metrics.yaml", "content": "metrics:\n  - metric: revenue\n    description: Paid store orders, net.\n    owner: Analytics team\n    basis: transactional\n    source: { connection: store, table: orders, filter: \"channel != 'staff'\", measure: sum(total) }\n  - metric: orders\n    description: Paid store orders, counted.\n    source: { connection: store, table: orders, measure: count(*) }\n  - metric: renewal_value\n    description: What a renewal is worth.\n    source: { connection: store, table: results, measure: sum(value) }\n", "reason": "tidy" })),
    ]);
    assert!(r[0]["result"]["isError"].as_bool().unwrap_or(false) && text(&r[0]).contains("own words"), "{}", r[0]);
    assert!(r[1]["result"]["isError"].as_bool().unwrap_or(false), "{}", r[1]);
    let j = cli(&sp.0, &["describe", "revenue"]);
    assert_eq!(j["description"], "Paid store orders, net.");
    assert_eq!(j["decided"].as_array().map(|a| a.len()), Some(2), "{}", sp.read("logic/metrics.yaml"));
    assert_eq!(cli(&sp.0, &["describe", "renewal_value"])["decided"][0]["status"], "conflict");
}

#[test]
fn item1_a_waiver_lets_one_row_through_and_a_skip_says_who_and_when() {
    let sp = agency();
    let (verdict, results, notes) = check(&sp.0, "refund_order", &[r#"order={"order_id":"O-7","discount_pct":0.5}"#]);
    assert_eq!(verdict, "pass", "{:?} {:?}", results, notes);
    assert!(notes.iter().any(|n| n.contains("OR-001") && n.contains("waived for O-7 by Founder, 2026-11-21")), "{:?}", notes);
    assert!(notes.iter().any(|n| n == "skipped OR-002 (Finance lead, 2026-11-19 (slack C01-finance)): A refund is how an unpaid order is undone."), "{:?}", notes);
    let (verdict, _, _) = check(&sp.0, "refund_order", &[r#"order={"order_id":"O-8","discount_pct":0.5}"#]);
    assert_eq!(verdict, "fail");
}

#[test]
fn item1_decisions_are_checked_and_need_format_4() {
    let sp = agency();
    sp.write("ontology.yaml", "name: agency-client\nformat: 5\nversion: 0.1.0\n");
    sp.write("constraints/more.yaml", "constraints:\n  - id: OR-009\n    name: Another\n    applies_to: Order\n    rule: \"true\"\n    decided: [{ by: Ops, at: yesterday, statement: x, status: maybe, source: { kind: fax } }]\n");
    let ds = diags(&sp.0);
    let w118 = coded(&ds, "W118");
    assert!(w118.is_empty(), "W118 is retired in 0.4.x: {:?}", w118);
    let w = coded(&ds, "W139");
    assert!(w.iter().any(|m| m.contains("OR-009") && m.contains("not a date")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("maybe")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("fax")), "{:?}", w);
}

// ---------------- item 6: an action names the function that does it ----------------

fn ops_team() -> Space {
    Space::new(
        "does",
        &[
            ("ontology.yaml", "name: ops-team\nversion: 0.1.0\nformat: 5\n"),
            ("sources/models.yaml", "connection: models\nkind: mcp\nserver: models\ndescription: The modelling service's MCP server.\n"),
            ("sources/billing.yaml", "connection: billing\nkind: mcp\nserver: billing\ndescription: The billing provider's MCP server.\n"),
            ("types/run.yaml", "entity: ModelRun\ndescription: One model run.\nproperties:\n  run_id: { type: string, key: true, description: The id. }\n  kind: { type: enum, values: [train, accuracy], description: What it runs. }\n  study_id: { type: string, description: The study. }\n"),
            ("types/study.yaml", "entity: Study\ndescription: A modelling study.\nproperties:\n  study_id: { type: string, key: true, description: The id. }\n"),
            ("types/invoice.yaml", "entity: Invoice\ndescription: An invoice.\nproperties:\n  invoice_id: { type: string, key: true, description: The id. }\n  customer: { type: string, description: Who pays. }\n"),
            (
                "logic/functions.yaml",
                "functions:\n  - function: train_model\n    description: Train a model for a study.\n    inputs: { study_id: string }\n    runs: { kind: mcp, server: models, tool: train_study, args: { study: \"{{study_id}}\" } }\n    writes_back: [{ entity: ModelRun }, { entity: Study }]\n  - function: check_accuracy\n    description: Check a model's accuracy.\n    inputs: { run: ModelRun }\n    runs: { kind: mcp, server: models, tool: check_accuracy, args: { study: \"{{run.study_id}}\" } }\n    writes_back: { entity: ModelRun }\n  - function: bill_customer\n    description: Create, fill and finalise an invoice.\n    inputs: { invoice: Invoice }\n    auth: api_key\n    runs:\n      kind: mcp\n      server: billing\n      steps:\n        - { tool: create_invoice, args: { customer: \"{{invoice.customer}}\" } }\n        - { tool: add_invoice_item }\n        - { tool: finalize_invoice }\n    writes_back: { entity: Invoice }\n  - function: pause_in_console\n    description: Pause in the admin console; a person signed in does it.\n    inputs: { invoice: Invoice }\n    auth: session_only\n    runs: { kind: manual }\n",
            ),
            ("actions/start_model_run.yaml", "action: start_model_run\ndescription: Start a model run.\ninputs: { run: ModelRun }\ndoes:\n  - { when: 'run.kind == \"train\"', function: train_model, with: { study_id: \"{{run.study_id}}\" } }\n  - { when: 'run.kind == \"accuracy\"', function: check_accuracy }\n"),
            ("actions/issue.yaml", "action: issue_invoice\ndescription: Issue an invoice.\ninputs: { invoice: Invoice }\ndoes: bill_customer\n"),
        ],
    )
}

#[test]
fn item6_an_action_names_its_function_and_describe_returns_the_contract() {
    let sp = ops_team();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    // train_model writes back Study too, which start_model_run doesn't take
    let w = coded(&ds, "W140");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("writes back Study"), "{}", w[0]);
    let j = cli(&sp.0, &["describe", "start_model_run"]);
    let does = j["does"].as_array().unwrap_or_else(|| panic!("{}", j));
    assert_eq!(does.len(), 2);
    assert_eq!(does[0]["function"], "train_model");
    assert_eq!(does[0]["when"], "run.kind == \"train\"");
    assert_eq!(does[0]["contract"]["runs"]["tool"], "train_study");
    assert!(j["does_words"].as_str().unwrap().contains("never runs it"), "{}", j);
    let inv = cli(&sp.0, &["describe", "issue_invoice"]);
    assert_eq!(inv["does"][0]["function"], "bill_customer", "{}", inv);
    let f = cli(&sp.0, &["describe", "check_accuracy"]);
    assert_eq!(f["used_by_actions"], json!(["start_model_run"]), "{}", f);
}

#[test]
fn item6_validate_refuses_a_does_whose_inputs_cant_be_filled() {
    let sp = ops_team();
    sp.write("actions/bad.yaml", "actions:\n  - action: retrain\n    description: Takes a study, not the run the function needs.\n    inputs: { study: Study }\n    does: check_accuracy\n  - action: ghost\n    description: Names a function nobody wrote.\n    inputs: { run: ModelRun }\n    does: { function: train_modle }\n  - action: odd_when\n    description: Reads an input it doesn't have.\n    inputs: { run: ModelRun }\n    does: [{ when: 'study.kind == \"x\"', function: check_accuracy }]\n  - action: two_invoices\n    description: Which invoice?\n    inputs: { a: Invoice, b: Invoice }\n    does: bill_customer\n");
    let ds = diags(&sp.0);
    let e32 = coded(&ds, "E032");
    assert!(e32.iter().any(|m| m.contains("retrain") && m.contains("`run`") && m.contains("with:")), "{:?}", e32);
    // a value the action doesn't fill is the agent's to supply, and describe says so
    sp.write("actions/free.yaml", "action: retrain_any\ndescription: The agent picks the study id.\ninputs: { run: ModelRun }\ndoes: train_model\n");
    assert!(!coded(&diags(&sp.0), "E032").iter().any(|m| m.contains("retrain_any")));
    assert_eq!(cli(&sp.0, &["describe", "retrain_any"])["does"][0]["agent_supplies"], json!(["study_id"]));
    assert!(e32.iter().any(|m| m.contains("two_invoices") && m.contains("say which")), "{:?}", e32);
    let e31 = coded(&ds, "E031");
    assert!(e31.iter().any(|m| m.contains("ghost") && m.contains("train_modle") && m.contains("train_model")), "{:?}", e31);
    assert!(e31.iter().any(|m| m.contains("odd_when") && m.contains("`study`")), "{:?}", e31);
}

#[test]
fn item6_steps_auth_and_placeholders_are_checked() {
    let sp = ops_team();
    assert!(coded(&diags(&sp.0), "W141").is_empty());
    let j = cli(&sp.0, &["describe", "issue_invoice"]);
    let how = j["does"][0]["contract"]["how"].as_str().unwrap_or("").to_string();
    assert!(how.contains("3 calls") && how.contains("`create_invoice` on `billing`") && how.contains("then `finalize_invoice`"), "{}", how);
    assert_eq!(j["does"][0]["contract"]["auth"], "api_key");
    sp.write("logic/more.yaml", "functions:\n  - function: oddity\n    description: A typo in a placeholder and an unknown auth word.\n    inputs: { invoice: Invoice }\n    auth: password\n    runs: { kind: mcp, server: billing, tool: x, args: { who: \"{{invoice.custmer}}\", n: \"{{count}}\" } }\n");
    let w = coded(&diags(&sp.0), "W141");
    assert!(w.iter().any(|m| m.contains("custmer")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`count`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("auth: password")), "{:?}", w);
}

#[test]
fn item6_set_does_links_an_existing_action_and_refuses_an_unknown_function() {
    let sp = ops_team();
    sp.write("actions/void.yaml", "action: void_invoice\ndescription: Void an invoice.\ninputs: { invoice: Invoice }\n");
    let r = mcp(&sp.0, true, &[
        ("propose_patch", json!({ "op": "set_does", "action": "void_invoice", "does": "nope", "reason": "r" })),
        ("propose_patch", json!({ "op": "set_does", "action": "void_invoice", "does": "pause_in_console", "reason": "r" })),
        ("propose_patch", json!({ "op": "add_function", "function": "draft_email", "kind": "mcp", "server": "billing", "steps": [{ "tool": "draft" }, { "tool": "send" }], "auth": "oauth", "writes_back": ["Invoice", "Study"], "description": "Draft then send.", "reason": "r" })),
    ]);
    assert!(r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", r[0]);
    assert!(!r[1]["result"]["isError"].as_bool().unwrap_or(false), "{}", r[1]);
    assert!(!r[2]["result"]["isError"].as_bool().unwrap_or(false), "{}", r[2]);
    assert!(sp.read("actions/void.yaml").contains("does: pause_in_console"), "{}", sp.read("actions/void.yaml"));
    let f = cli(&sp.0, &["describe", "draft_email"]);
    assert_eq!(f["writes_back"].as_array().map(|a| a.len()), Some(2), "{}", f);
    assert_eq!(f["runs"]["steps"].as_array().map(|a| a.len()), Some(2), "{}", f);
}

// ---------------- item 2: rules that count, check existence and know today ----------------

fn cli_at(dir: &Path, now: &str, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).env("LOREFILE_NOW", now).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn services() -> Space {
    Space::new(
        "agg",
        &[
            ("ontology.yaml", "name: services\nversion: 0.1.0\nformat: 5\ntime_zone: America/New_York\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: The tracker's rows.\n"),
            ("sources/warehouse.yaml", "connection: warehouse\nkind: bigquery\ndescription: Not read here.\n"),
            ("types/engagement.yaml", "entity: Engagement\ndescription: A client engagement.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: engagements, key: id }\n"),
            ("types/decision.yaml", "entity: Decision\ndescription: A decision about an engagement.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  engagement_id: { type: string, description: The engagement. }\n  status: { type: enum, values: [captured, accepted], description: Where it is. }\nrelationships:\n  for_engagement: { to: Engagement, cardinality: many-to-one, via: engagement_id, description: The engagement. }\nsource: { connection: files, table: decisions, key: id }\n"),
            ("types/question.yaml", "entity: Question\ndescription: An open question.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  engagement_id: { type: string, description: The engagement. }\n  blocking: { type: boolean, description: Blocks work. }\nrelationships:\n  blocks: { to: Engagement, cardinality: many-to-one, via: engagement_id, description: The engagement it blocks. }\nsource: { connection: warehouse, table: questions, key: id }\n"),
            ("types/plan.yaml", "entity: Plan\ndescription: A workspace's plan.\nproperties:\n  plan_id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: FREE or PAID. }\n  past_due_since: { type: date, description: When the card failed. }\n"),
            ("types/promo.yaml", "entity: Promo\ndescription: A promotion.\nproperties:\n  promo_id: { type: string, key: true, description: The id. }\n  starts_on: { type: date, description: First day. }\n  ends_on: { type: date, description: Last day; empty while it runs. }\n"),
            ("types/test.yaml", "entity: Test\ndescription: A holdout test.\nproperties:\n  test_id: { type: string, key: true, description: The id. }\n  starts_on: { type: date, description: First day. }\n  ends_on: { type: date, description: Last day. }\n"),
            ("data/engagements.csv", "id\nE1\nE2\n"),
            ("data/decisions.csv", "id,engagement_id,status\nD1,E1,captured\nD2,E1,accepted\nD3,E2,accepted\n"),
            (
                "constraints/rules.yaml",
                "constraints:\n  - { id: ENG-001, name: No run while a decision is unsaved, applies_to: start_run, rule: 'count(rows(engagement, \"Decision.for_engagement\"), d, d.status != \"accepted\") == 0', severity: block, rationale: Decisions first. }\n  - { id: ENG-002, name: No run while a question blocks, applies_to: start_run, rule: '!exists(rows(engagement, \"Question.blocks\"), q, q.blocking == true)', severity: block, rationale: Answer first. }\n  - { id: PL-001, name: Past due drops to free after seven days, applies_to: Plan, rule: 'past_due_since == null || plan == \"FREE\" || today() - past_due_since <= duration(\"7d\")', severity: warn, rationale: Grace period. }\n  - { id: PL-002, name: Today is a business day here, applies_to: check_today, rule: 'today() == \"2026-11-30\" && days(today() - \"2026-11-20\") == 10 && \"2026-11-20\" + duration(\"10d\") == today()', severity: warn, rationale: Test of the clock. }\n  - { id: TS-001, name: No test during a promotion, applies_to: plan_test, rule: '!overlaps(promo.starts_on, promo.ends_on, test.starts_on, test.ends_on)', severity: block, rationale: Confounded. }\n",
            ),
            ("actions/start_run.yaml", "action: start_run\ndescription: Start a model run.\ninputs: { engagement: Engagement }\n"),
            ("actions/check_plan.yaml", "action: check_plan\ndescription: Look at a plan.\ninputs: { plan: Plan }\n"),
            ("actions/check_today.yaml", "action: check_today\ndescription: Look at the clock.\ninputs: { plan: Plan }\n"),
            ("actions/plan_test.yaml", "action: plan_test\ndescription: Plan a test.\ninputs: { promo: Promo, test: Test }\n"),
        ],
    )
}

fn verdict_of(j: &Json, id: &str) -> (bool, Option<String>) {
    let r = j["results"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("{} not in {}", id, j));
    (r["passed"].as_bool().unwrap(), r["error"].as_str().map(|s| s.to_string()))
}

#[test]
fn item2_a_rule_counts_linked_rows_read_here() {
    let sp = services();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W104").is_empty() && coded(&ds, "W142").is_empty(), "{:?}", ds);
    let q = r#"engagement={"id":"E1","Question.blocks":[]}"#;
    let j = cli(&sp.0, &["check", "start_run", q]);
    assert_eq!(verdict_of(&j, "ENG-001"), (false, None), "E1 has a captured decision: {}", j);
    let j = cli(&sp.0, &["check", "start_run", r#"engagement={"id":"E2","Question.blocks":[]}"#]);
    assert_eq!(verdict_of(&j, "ENG-001"), (true, None), "{}", j);
    assert_eq!(j["verdict"], "pass", "{}", j);
}

#[test]
fn item2_rows_not_read_here_are_asked_for_as_a_list() {
    let sp = services();
    let j = cli(&sp.0, &["check", "start_run", "engagement=E2"]);
    let (passed, err) = verdict_of(&j, "ENG-002");
    assert!(!passed && err.as_deref().unwrap_or("").contains("pass them as a list") && err.as_deref().unwrap_or("").contains("Question.blocks"), "{}", j);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    let j = cli(&sp.0, &["check", "start_run", r#"engagement={"id":"E2","Question.blocks":[{"id":"Q1","engagement_id":"E2","blocking":true}]}"#]);
    assert_eq!(verdict_of(&j, "ENG-002"), (false, None), "{}", j);
    assert_eq!(j["verdict"], "fail");
}

#[test]
fn item2_today_is_the_spaces_day_and_dates_subtract() {
    let sp = services();
    // 03:00 UTC on 1 Dec is still 30 Nov in New York
    let j = cli_at(&sp.0, "2026-12-01T03:00:00Z", &["check", "check_today", r#"plan={"plan_id":"P0"}"#]);
    assert_eq!(verdict_of(&j, "PL-002"), (true, None), "{}", j);
    let late = r#"plan={"plan_id":"P1","plan":"PAID","past_due_since":"2026-11-20"}"#;
    let j = cli_at(&sp.0, "2026-12-01T15:00:00Z", &["check", "check_plan", late]);
    assert_eq!(verdict_of(&j, "PL-001"), (false, None), "11 days past due: {}", j);
    let j = cli_at(&sp.0, "2026-11-25T15:00:00Z", &["check", "check_plan", late]);
    assert_eq!(verdict_of(&j, "PL-001"), (true, None), "5 days past due: {}", j);
}

#[test]
fn item2_overlaps_reads_open_ended_spans() {
    let sp = services();
    let j = cli(&sp.0, &["check", "plan_test", r#"promo={"promo_id":"S1","starts_on":"2026-03-01","ends_on":null}"#, r#"test={"test_id":"T1","starts_on":"2026-04-01","ends_on":"2026-04-28"}"#]);
    assert_eq!(verdict_of(&j, "TS-001"), (false, None), "a promotion still running overlaps: {}", j);
    let j = cli(&sp.0, &["check", "plan_test", r#"promo={"promo_id":"S1","starts_on":"2026-03-01","ends_on":"2026-03-03"}"#, r#"test={"test_id":"T1","starts_on":"2026-03-04","ends_on":"2026-04-28"}"#]);
    assert_eq!(verdict_of(&j, "TS-001"), (true, None), "the day after ends: {}", j);
    let j = cli(&sp.0, &["check", "plan_test", r#"promo={"promo_id":"S1","starts_on":"2026-03-01","ends_on":"2026-03-04"}"#, r#"test={"test_id":"T1","starts_on":"2026-03-04","ends_on":"2026-04-28"}"#]);
    assert_eq!(verdict_of(&j, "TS-001"), (false, None), "sharing the last day: {}", j);
}

#[test]
fn item2_validate_checks_rows_and_the_time_zone() {
    let sp = services();
    sp.write("ontology.yaml", "name: services\nversion: 0.1.0\nformat: 5\ntime_zone: Mars/Olympus\n");
    sp.write("constraints/bad.yaml", "constraints:\n  - { id: BAD-1, name: Bad link, applies_to: start_run, rule: 'count(rows(engagement, \"Nope.none\"), d, true) == 0', severity: warn }\n  - { id: BAD-2, name: Bad name, applies_to: start_run, rule: 'count(rows(client, \"Decision.for_engagement\"), d, true) == 0', severity: warn }\n");
    let ds = diags(&sp.0);
    assert!(coded(&ds, "W142").iter().any(|m| m.contains("Mars/Olympus")), "{:?}", ds);
    let w = coded(&ds, "W104");
    assert!(w.iter().any(|m| m.contains("BAD-1") && m.contains("no link `Nope.none`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("BAD-2") && m.contains("`client`")), "{:?}", w);
}

#[cfg(feature = "duckdb")]
#[test]
fn item2_a_guardrails_sql_runs_on_rows_read_here() {
    let sp = services();
    sp.write("constraints/sql.yaml", "constraints:\n  - id: DEC-SQL\n    name: Each engagement has at most one captured decision\n    applies_to: Decision\n    rule: \"true\"\n    sql: \"select engagement_id, count(*) as n from Decision where status = 'captured' group by engagement_id having count(*) > 0\"\n    severity: warn\n  - id: DEC-ROW\n    name: This engagement has no captured decision\n    applies_to: start_run\n    rule: \"true\"\n    sql: \"select id from Decision where engagement_id = {{engagement.id}} and status = 'captured'\"\n    severity: warn\n");
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--rows", "--json", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap();
    let w = coded(j["diagnostics"].as_array().unwrap(), "W143");
    assert!(w.iter().any(|m| m.contains("DEC-SQL") && m.contains("1 row")), "{:?}", w);
    let j = cli(&sp.0, &["check", "start_run", r#"engagement={"id":"E1","Question.blocks":[]}"#]);
    assert_eq!(verdict_of(&j, "DEC-ROW"), (false, None), "{}", j);
    let j = cli(&sp.0, &["check", "start_run", r#"engagement={"id":"E2","Question.blocks":[]}"#]);
    assert_eq!(verdict_of(&j, "DEC-ROW"), (true, None), "{}", j);
}

// ---------------- items 4 and 5: metrics as structure, basis words, derived metrics ----------------

const MEASURE_METRICS: &str = r#"metrics:
  - metric: attributed_revenue
    description: Revenue a channel is credited with, one attribution model and window at a time.
    owner: Measurement team
    basis: attributed
    source: { connection: warehouse, table: touch_credits, filter: "credit_model = {{credit_model}}", measure: sum(revenue) }
    time: { field: order_date, of: TouchCredit, zone: UTC }
    grain: { per: [order_date, channel], table: [conversion_id, touchpoint_id, credit_model, window_days] }
    must_fix: [credit_model, window_days]
    window: { param: window_days, values: [7, 30, 90], default: 30, anchor: order_date, direction: before }
    unit: { currency_from: currency }
    settles_after: 7d
  - metric: credited_revenue_all_models
    description: A sum over every row, models and windows together.
    owner: Measurement team
    basis: attributed
    source: { connection: warehouse, table: touch_credits, measure: sum(revenue) }
  - metric: survey_share
    description: The share of buyers who say a channel brought them.
    owner: Measurement team
    basis: self_reported
    unit: share
    source: { connection: warehouse, table: survey_answers, measure: avg(said_channel) }
  - metric: mta_share
    description: The share of credit a channel gets.
    owner: Measurement team
    basis: attributed
    unit: share
    source: { connection: warehouse, table: touch_credits, filter: "credit_model = 'linear' and window_days = 30", measure: avg(credit) }
  - metric: blended_share
    description: Survey and credit added (on purpose? no).
    owner: Measurement team
    derived: { from: [survey_share, mta_share], op: add }
  - metric: revenue
    description: Money in.
    owner: Finance team
    variants:
      - { name: collected, when: "view == 'collected'", basis: transactional, unit: USD, source: { connection: warehouse, table: payments, measure: sum(amount) } }
  - metric: cost_to_serve
    description: What serving a client costs.
    owner: Finance team
    variants:
      - { name: direct, when: "costs == 'direct'", basis: transactional, unit: USD, source: { connection: warehouse, table: direct_costs, measure: sum(amount) } }
      - { name: allocated, when: "costs == 'allocated'", basis: allocated, unit: USD, source: { connection: warehouse, table: shared_costs, measure: sum(share) } }
  - metric: margin_per_customer
    description: Revenue collected less what the client costs.
    owner: Finance team
    variants:
      - { name: after_direct, when: "costs == 'direct'", basis: transactional, derived: { from: ["revenue[collected]", "cost_to_serve[direct]"], op: subtract } }
      - { name: after_allocated, when: "costs == 'allocated'", derived: { from: ["revenue[collected]", "cost_to_serve[allocated]"], op: subtract } }
"#;

fn measurement() -> Space {
    Space::new(
        "metrics",
        &[
            ("ontology.yaml", "name: measurement\nversion: 0.1.0\nformat: 5\n"),
            ("sources/warehouse.yaml", "connection: warehouse\nkind: bigquery\ndescription: The warehouse.\n"),
            ("types/credit.yaml", "entity: TouchCredit\ndescription: One touchpoint's credit for one conversion, under one model and window.\nproperties:\n  credit_id: { type: string, key: true, description: The id. }\n  order_date: { type: date, description: The conversion's day. }\n  channel: { type: string, description: The channel. }\n  credit_model: { type: string, description: The model. }\n  window_days: { type: integer, description: The window. }\n  revenue: { type: number, description: Credited revenue. }\n  currency: { type: string, description: The pixel's currency. }\n"),
            ("logic/metrics.yaml", MEASURE_METRICS),
        ],
    )
}

#[test]
fn item4_a_metric_carries_time_must_fix_and_window_and_an_unpinned_sum_warns() {
    let sp = measurement();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    let w = coded(&ds, "W144");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("credited_revenue_all_models") && w[0].contains("`credit_model`") && w[0].contains("`window_days`"), "{}", w[0]);
    assert!(coded(&ds, "W145").is_empty(), "{:?}", coded(&ds, "W145"));
    let j = cli(&sp.0, &["describe", "attributed_revenue"]);
    assert_eq!(j["time"]["field"], "order_date", "{}", j);
    assert_eq!(j["must_fix"], json!(["credit_model", "window_days"]));
    assert_eq!(j["window"]["default"], 30);
    assert_eq!(j["grain"]["table"].as_array().map(|a| a.len()), Some(4));
    let md = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["describe", "attributed_revenue", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let md = String::from_utf8_lossy(&md.stdout).to_string();
    assert!(md.contains("Pin before you add it up: credit_model, window_days") && md.contains("Window: `window_days`, one of 7, 30, 90, default 30"), "{}", md);
    // a wrong field, zone and default are said
    sp.write("logic/more.yaml", "metrics:\n  - metric: odd\n    description: Odd.\n    owner: Measurement team\n    source: { connection: warehouse, table: t, measure: count(*) }\n    time: { field: bought_on, of: TouchCredit, zone: Mars/Base }\n    window: { param: days, values: [7, 30], default: 14, direction: sideways }\n");
    let w = coded(&diags(&sp.0), "W145");
    assert_eq!(w.len(), 4, "{:?}", w);
}

#[test]
fn item5_new_basis_words_and_derived_metrics_keep_bases_apart() {
    let sp = measurement();
    let ds = diags(&sp.0);
    let w = coded(&ds, "W146");
    // survey share (self-reported) + MTA credit (attributed): never added
    assert!(w.iter().any(|m| m.contains("blended_share") && m.contains("self_reported") && m.contains("attributed")), "{:?}", w);
    // margin after direct costs: one basis; after allocated: transactional and allocated
    assert!(!w.iter().any(|m| m.contains("after_direct")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("after_allocated") && m.contains("allocated")), "{:?}", w);
    // saying the combination, with the decision behind it, quiets it
    let t = sp.read("logic/metrics.yaml").replace("    description: Revenue collected less what the client costs.\n", "    description: Revenue collected less what the client costs.\n    combines: [transactional, allocated]\n    decided:\n      - { by: Finance lead, at: 2026-11-20, statement: Margin after allocated costs mixes counted and allocated numbers on purpose., source: { kind: meeting, ref: finance-review } }\n");
    sp.write("logic/metrics.yaml", &t);
    let w = coded(&diags(&sp.0), "W146");
    assert!(!w.iter().any(|m| m.contains("margin_per_customer")), "{:?}", w);
    // a derived metric naming nothing is an error
    sp.write("logic/bad.yaml", "metrics:\n  - metric: ghost\n    description: From nothing.\n    owner: Finance team\n    derived: { from: [\"revenue[nope]\", missing_metric], op: blend }\n");
    let e = coded(&diags(&sp.0), "E033");
    assert!(e.iter().any(|m| m.contains("no variant named `nope`")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("no metric `missing_metric`")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("blend")), "{:?}", e);
}

#[test]
fn item5_metric_structure_needs_format_4_and_the_basis_filter_knows_the_new_words() {
    let sp = measurement();
    sp.write("ontology.yaml", "name: measurement\nformat: 5\nversion: 0.1.0\n");
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
    let r = mcp(&sp.0, false, &[("list", json!({ "kind": "metric", "basis": "self_reported" }))]);
    assert!(text(&r[0]).contains("survey_share") && text(&r[0]).contains("1 in all"), "{}", text(&r[0]));
}

// ---------------- item 3: spaces built on a shared base ----------------

#[test]
fn item3_the_three_packs_compose_into_one_space_with_prefixes_and_no_copied_files() {
    let sp = Space::new("uses", &[("ontology.yaml", "name: client-a\nversion: 0.1.0\nformat: 5\nuses:\n  - { pack: shopify }\n  - { pack: meta-ads, prefix: Meta }\n  - { pack: google-ads, prefix: Google }\n")]);
    let ds = diags(&sp.0);
    // no errors and, with Shopify's SH-007 now run by count_line_item, no warnings either
    assert!(ds.is_empty(), "{:?}", ds);
    let files: Vec<String> = fs::read_dir(&sp.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    assert_eq!(files, vec!["ontology.yaml".to_string()], "nothing copied");
    for name in ["Order", "MetaCampaign", "GoogleCampaign", "meta_pause_campaign", "google_pause_campaign"] {
        let j = cli(&sp.0, &["describe", name]);
        assert!(j.get("name").is_some() || j.get("action").is_some(), "{} is here: {}", name, j);
    }
    let roas = cli(&sp.0, &["describe", "Meta ROAS"]);
    assert!(roas.to_string().contains("Meta"), "{}", roas);
    // a pack's rules still run on its own actions, under the new names
    let a = cli(&sp.0, &["describe", "meta_pause_campaign"]);
    assert!(a["inputs"].to_string().contains("MetaCampaign"), "{}", a);
    let ma010 = cli(&sp.0, &["describe", "MA-010"]);
    assert_eq!(ma010["applies_to"], "MetaCampaign", "{}", ma010);
    assert!(ma010["checked_by"].to_string().contains("meta_pause_campaign"), "{}", ma010);
    // Google's freeze is its own rule on its own campaign
    let ga012 = cli(&sp.0, &["describe", "GA-012"]);
    assert_eq!(ga012["applies_to"], "GoogleCampaign", "{}", ga012);
}

fn client_base_and(client: &str) -> (Space, PathBuf) {
    let sp = Space::new(
        "base",
        &[
            ("client-base/ontology.yaml", "name: client-base\nversion: 0.1.0\nformat: 5\nparams:\n  connector_tool: { description: Which copy of the store the warehouse has., values: [airbyte, fivetran], default: airbyte }\n  dataset: { description: The client's dataset. }\n"),
            ("client-base/sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The client's warehouse.\n"),
            ("client-base/types/order.yaml", "entity: Order\ndescription: A store order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: \"{{dataset}}.orders\", key: order_id }\n"),
            ("client-base/logic/metrics.yaml", "metrics:\n  - metric: revenue\n    description: Store revenue.\n    owner: Analytics team\n    variants:\n      - { when: connector_tool == \"airbyte\", source: { connection: wh, table: \"{{dataset}}.raw_orders\", measure: sum(total) } }\n      - { when: connector_tool == \"fivetran\", source: { connection: wh, table: \"{{dataset}}.order\", measure: sum(total) } }\n"),
            ("acme/ontology.yaml", client),
        ],
    );
    let acme = sp.0.join("acme");
    (sp, acme)
}

#[test]
fn item3_a_client_space_fills_the_bases_params() {
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  connector_tool: fivetran\n  dataset: acme_shop\n");
    let ds = diags(&acme);
    assert!(errors(&ds).is_empty() && coded(&ds, "W148").is_empty(), "{:?}", ds);
    let m = cli(&acme, &["describe", "revenue"]);
    let v = m["variants"].as_array().unwrap();
    assert_eq!(v.len(), 1, "{}", m);
    assert_eq!(v[0]["source"]["table"], "acme_shop.order");
    assert_eq!(m["not_here"], json!(["connector_tool == \"airbyte\""]));
    assert_eq!(cli(&acme, &["describe", "Order"])["source"]["table"], "acme_shop.orders");
}

#[test]
fn item3_unfilled_or_wrong_params_and_overrides_are_said() {
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  connector_tool: stitch\n");
    fs::create_dir_all(acme.join("sources")).unwrap();
    fs::write(acme.join("sources/wh.yaml"), "connection: wh\nkind: bigquery\ndescription: The client's own warehouse project.\nproject: acme-dw\n").unwrap();
    let ds = diags(&acme);
    let w = coded(&ds, "W148");
    assert!(w.iter().any(|m| m.contains("stitch")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("Order's binding") && m.contains("{{dataset}}")), "{:?}", w);
    let o = coded(&ds, "W147");
    assert!(o.iter().any(|m| m.contains("source wh overrides the one from space client-base")), "{:?}", o);
    // stitch matches neither variant, so both are left out, and describe says so
    let m = cli(&acme, &["describe", "revenue"]);
    assert_eq!(m["not_here"].as_array().map(|a| a.len()), Some(2), "{}", m);
}

#[test]
fn item3_lorefile_new_makes_a_client_space_in_one_command() {
    let (sp, _acme) = client_base_and("name: acme\nformat: 5\nversion: 0.1.0\n");
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["new", "beta", "--from", "client-base", "--param", "connector_tool=airbyte", "--param", "dataset=beta_shop", "--json", "--dir"]).arg(&sp.0).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    assert_eq!(j["missing_params"], json!([]), "{}", j);
    let beta = sp.0.join("beta");
    assert!(errors(&diags(&beta)).is_empty(), "{:?}", diags(&beta));
    // the manifest says only what it means: no empty description or areas
    let m = fs::read_to_string(beta.join("ontology.yaml")).unwrap();
    assert!(!m.contains("description: ''") && !m.contains("areas: []") && m.contains("uses:"), "{}", m);
    assert_eq!(cli(&beta, &["describe", "revenue"])["variants"][0]["source"]["table"], "beta_shop.raw_orders");
    // a param the base doesn't declare is refused
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["new", "gamma", "--from", "client-base", "--param", "colour=blue", "--dir"]).arg(&sp.0).output().unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("colour"), "{}", String::from_utf8_lossy(&out.stderr));
}

// ---------------- items 10, 11 and 12: sensitivity, scoped words, a source that doesn't exist yet ----------------

fn tracker() -> Space {
    Space::new(
        "small",
        &[
            ("ontology.yaml", "name: tracker\nversion: 0.1.0\nformat: 5\n"),
            ("sources/tracker.yaml", "connection: tracker\nkind: google_sheets\nstatus: proposed\ndescription: The delivery tracker we mean to build.\n"),
            ("sources/odd.yaml", "connection: odd\nkind: bigquery\nstatus: sometime\ndescription: A source with an unknown status.\n"),
            ("types/thread.yaml", "entity: EmailPointer\ndescription: A pointer to a thread, never its text.\nforbidden: [subject, body, snippet]\nproperties:\n  thread_id: { type: string, key: true, description: The thread's id. }\n  saved_by: { type: string, description: Who saved it., sensitivity: personal }\nsource: { connection: tracker, table: pointers, key: thread_id }\n"),
            ("types/engagement.yaml", "entity: Engagement\ndescription: Running work.\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n"),
            ("types/offer.yaml", "entity: Offer\ndescription: Priced work.\nproperties:\n  offer_id: { type: string, key: true, description: The id. }\n"),
            ("glossary.yaml", "terms:\n  - { term: trial, means: Offer, in: Sales, description: When priced. }\n  - { term: trial, means: Engagement, in: Delivery, description: When running. }\n"),
            ("actions/save.yaml", "action: save_pointer\ndescription: Save a pointer.\ninputs: { pointer: EmailPointer }\n"),
        ],
    )
}

#[test]
fn item12_a_proposed_source_is_said_on_every_binding() {
    let sp = tracker();
    let w = cli(&sp.0, &["where", "EmailPointer"]);
    assert_eq!(w["system_status"], "proposed", "{}", w);
    assert!(w["hint"].as_str().unwrap().starts_with("This system doesn't exist yet"), "{}", w);
    let ds = diags(&sp.0);
    assert!(coded(&ds, "W129").iter().any(|m| m.contains("status `sometime`")), "{:?}", ds);
    assert!(cli(&sp.0, &["describe", "tracker"])["status_words"].as_str().unwrap_or("").contains("doesn't exist yet"));
}

#[test]
fn item11_a_word_may_mean_one_thing_per_area() {
    let sp = tracker();
    assert!(coded(&diags(&sp.0), "W117").is_empty(), "{:?}", diags(&sp.0));
    sp.write("glossary.yaml", "terms:\n  - { term: trial, means: Offer, description: When priced. }\n  - { term: trial, means: Engagement, description: When running. }\n");
    assert_eq!(coded(&diags(&sp.0), "W117").len(), 1);
}

#[test]
fn item10_forbidden_fields_and_field_sensitivity() {
    let sp = tracker();
    let d = cli(&sp.0, &["describe", "EmailPointer"]);
    assert_eq!(d["forbidden"], json!(["subject", "body", "snippet"]), "{}", d);
    let saved_by = d["properties"].as_array().unwrap().iter().find(|p| p["name"] == "saved_by").unwrap().clone();
    assert_eq!(saved_by["sensitivity"], "personal");
    // a row that carries a forbidden field is refused
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["check", "save_pointer", r#"pointer={"thread_id":"t1","subject":"Re: revenue"}"#, "--json", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(all.contains("must never carry") && all.contains("subject"), "{}", all);
    // declaring one is an error
    sp.write("types/thread.yaml", "entity: EmailPointer\ndescription: A pointer.\nforbidden: [subject]\nproperties:\n  thread_id: { type: string, key: true, description: The id. }\n  subject: { type: string, description: Oops. }\n");
    assert!(coded(&diags(&sp.0), "E034").iter().any(|m| m.contains("EmailPointer.subject")));
}

// ---------------- item 9: optional, either-or and value inputs ----------------

/// A made-up decisions desk: a decision comes from an email, a chat thread or a call note; a
/// proof client is optional; a deal moves to a stage named by value.
fn desk(format: &str) -> Space {
    Space::new(
        "inputs",
        &[
            ("ontology.yaml", &format!("name: desk\nversion: 0.1.0\n{}", format)),
            ("types/email.yaml", "entity: EmailThread\ndescription: An email thread.\nproperties:\n  thread_id: { type: string, key: true, description: The id. }\n  from_domain: { type: string, description: The sender's domain. }\ninstances:\n  - { thread_id: T-1, from_domain: client.example }\n  - { thread_id: T-2, from_domain: spam.example }\n"),
            ("types/chat.yaml", "entity: ChatThread\ndescription: A chat thread.\nproperties:\n  thread_ts: { type: string, key: true, description: The id. }\n  archived: { type: boolean, description: Archived. }\ninstances:\n  - { thread_ts: C-1, archived: true }\n"),
            ("types/call.yaml", "entity: CallNote\ndescription: Notes from a call.\nproperties:\n  note_id: { type: string, key: true, description: The id. }\n  recorded: { type: boolean, description: Whether the call was recorded with consent. }\n"),
            ("types/client.yaml", "entity: Client\ndescription: A client.\nproperties:\n  client_id: { type: string, key: true, description: The id. }\n  consented: { type: boolean, description: Agreed to be named. }\n  anonymised: { type: boolean, description: Named only anonymously. }\n"),
            ("types/deal.yaml", "entity: Deal\ndescription: A deal.\nproperties:\n  deal_id: { type: string, key: true, description: The id. }\n"),
            (
                "constraints/desk.yaml",
                "constraints:\n  - { id: EM-001, name: Not from a spam domain, applies_to: EmailThread, rule: 'email_thread.from_domain != \"spam.example\"', severity: block, rationale: Spam is no decision. }\n  - { id: CH-001, name: An archived thread is history, applies_to: ChatThread, rule: chat_thread.archived != true, severity: warn, rationale: Someone may have changed their mind since. }\n  - { id: CA-001, name: A call note was recorded with consent, applies_to: CallNote, rule: call_note.recorded == true, severity: block, rationale: No consent means no record. }\n  - { id: CL-001, name: A named client agreed, applies_to: Client, rule: client.consented == true, severity: block, rationale: Only clients who agreed are named. }\n  - { id: CD-001, name: A proof client is anonymised, applies_to: capture_decision, rule: proof_client == null || proof_client.anonymised == true, severity: warn, rationale: Proof is shared outside. }\n  - { id: MD-001, name: A win has an amount, applies_to: move_deal, rule: 'target_stage != \"won\" || (amount != null && amount > 0)', severity: block, rationale: A win with no amount books nothing. }\n",
            ),
            ("actions/capture.yaml", "action: capture_decision\ndescription: Save a decision and where it was made.\ninputs:\n  source: EmailThread | ChatThread | CallNote\n  proof_client: Client?\n  decided_on: date\n"),
            ("actions/move.yaml", "action: move_deal\ndescription: Move a deal to a stage.\ninputs:\n  deal: Deal\n  target_stage: enum[open, won, lost]\n  amount: { type: number, optional: true }\n"),
        ],
    )
}

fn check_err(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("check").args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    assert!(!out.status.success(), "{:?} should be refused: {}", args, String::from_utf8_lossy(&out.stdout));
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn item9_an_either_or_input_is_read_as_the_entity_its_key_or_row_names() {
    let sp = desk("format: 5\n");
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W118").is_empty(), "{:?}", ds);
    // a key only EmailThread's rows have: its rules run, the others' do not apply
    let (v, rs, notes) = check(&sp.0, "capture_decision", &["source=T-2", "decided_on=2026-11-20"]);
    assert_eq!(v, "fail", "{:?} {:?}", rs, notes);
    assert!(outcome(&rs, "EM-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    assert!(outcome(&rs, "CH-001").is_none() && outcome(&rs, "CA-001").is_none(), "{:?}", rs);
    assert!(notes.iter().any(|n| n.contains("`source` was read as an EmailThread")), "{:?}", notes);
    assert!(notes.iter().any(|n| n.starts_with("CA-001") && n.contains("`source` is an EmailThread") && n.contains("does not apply")), "{:?}", notes);
    // a row whose fields only CallNote declares
    let (v, rs, _) = check(&sp.0, "capture_decision", &["source={\"note_id\":\"N-1\",\"recorded\":false}", "decided_on=2026-11-20"]);
    assert_eq!(v, "fail");
    assert!(outcome(&rs, "CA-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    assert!(outcome(&rs, "EM-001").is_none(), "{:?}", rs);
    // a row any of them could be: say which, and `--kind` does
    let e = check_err(&sp.0, &["capture_decision", "source={}", "decided_on=2026-11-20"]);
    assert!(e.contains("say which with `kinds"), "{}", e);
    let (v, rs, _) = check(&sp.0, "capture_decision", &["source=C-1", "decided_on=2026-11-20", "--kind", "source=ChatThread"]);
    assert_eq!(v, "warn", "{:?}", rs);
    assert!(outcome(&rs, "CH-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    let e = check_err(&sp.0, &["capture_decision", "source=C-1", "decided_on=2026-11-20", "--kind", "source=Client"]);
    assert!(e.contains("Client is none of them"), "{}", e);
}

#[test]
fn item9_an_optional_input_left_out_reads_null_and_its_rules_do_not_apply() {
    let sp = desk("format: 5\n");
    let (v, rs, notes) = check(&sp.0, "capture_decision", &["source=T-1", "decided_on=2026-11-20"]);
    assert_eq!(v, "pass", "{:?} {:?}", rs, notes);
    assert!(outcome(&rs, "CL-001").is_none(), "{:?}", rs);
    assert!(outcome(&rs, "CD-001").map(|o| o.1 && o.2.is_none()).unwrap_or(false), "{:?}", rs);
    assert!(notes.iter().any(|n| n.contains("`proof_client` (a Client, optional) was not given")), "{:?}", notes);
    // given, its entity's rules run and the action's rule reads it
    let (v, rs, _) = check(&sp.0, "capture_decision", &["source=T-1", "decided_on=2026-11-20", "proof_client={\"client_id\":\"K-1\",\"consented\":false,\"anonymised\":false}"]);
    assert_eq!(v, "fail");
    assert!(outcome(&rs, "CL-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    assert!(outcome(&rs, "CD-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    // a required one left out is still refused
    let e = check_err(&sp.0, &["capture_decision", "decided_on=2026-11-20"]);
    assert!(e.contains("missing input `source`"), "{}", e);
}

#[test]
fn item9_a_value_input_is_checked_and_read_as_it_is() {
    let sp = desk("format: 5\n");
    let (v, rs, _) = check(&sp.0, "move_deal", &["deal={\"deal_id\":\"D-1\"}", "target_stage=won"]);
    assert_eq!(v, "fail", "{:?}", rs);
    assert!(outcome(&rs, "MD-001").map(|o| !o.1 && o.2.is_none()).unwrap_or(false), "{:?}", rs);
    let (v, _, _) = check(&sp.0, "move_deal", &["deal={\"deal_id\":\"D-1\"}", "target_stage=Won", "amount=1200"]);
    assert_eq!(v, "pass");
    let (v, _, _) = check(&sp.0, "move_deal", &["deal={\"deal_id\":\"D-1\"}", "target_stage=open"]);
    assert_eq!(v, "pass");
    let e = check_err(&sp.0, &["move_deal", "deal={\"deal_id\":\"D-1\"}", "target_stage=wonn"]);
    assert!(e.contains("takes one of open, won, lost"), "{}", e);
    let e = check_err(&sp.0, &["capture_decision", "source=T-1", "decided_on=2026-13-45"]);
    assert!(e.contains("takes a date"), "{}", e);
    let e = check_err(&sp.0, &["move_deal", "deal={\"deal_id\":\"D-1\"}", "target_stage=won", "amount=lots"]);
    assert!(e.contains("takes a number"), "{}", e);
    // describe says what each input takes, and how to pass it
    let d = cli(&sp.0, &["describe", "move_deal"]);
    assert_eq!(d["inputs"]["amount"], "number?", "{}", d);
    assert_eq!(d["input_kinds"]["target_stage"]["values"], json!(["open", "won", "lost"]), "{}", d);
    assert!(d["how_to_validate"].as_str().unwrap().contains("<one of open | won | lost>"), "{}", d);
    let c = cli(&sp.0, &["describe", "capture_decision"]);
    assert_eq!(c["input_kinds"]["source"]["entities"].as_array().map(|a| a.len()), Some(3), "{}", c);
    assert!(c["how_to_validate"].as_str().unwrap().contains("kinds="), "{}", c);
    // the check plan says when each alternative's rules run
    let plan = cli(&sp.0, &["describe", "CA-001"]);
    assert!(plan.to_string().contains("when `source` is a CallNote"), "{}", plan);
}

#[test]
fn item9_validate_says_what_an_input_cant_take_and_needs_format_4() {
    let sp = desk("format: 5\n");
    sp.write("actions/bad.yaml", "action: bad_inputs\ndescription: Wrong on purpose.\ninputs:\n  stage: enum\n  mixed: string | Client\n  text: text\n  src: EmailThread | ChatThread\n  client: Client\neffects:\n  - create: { relationship: about, from: src, to: client }\n");
    sp.write("types/email.yaml", &sp.read("types/email.yaml").replace("instances:", "relationships:\n  about: { to: Client, cardinality: many-to-one, description: The client it is about. }\ninstances:"));
    let ds = diags(&sp.0);
    let e5 = coded(&ds, "E005");
    assert!(e5.iter().any(|m| m.contains("`stage`") && m.contains("enum[open, won, lost]")), "{:?}", e5);
    assert!(e5.iter().any(|m| m.contains("`mixed`") && m.contains("takes entities only")), "{:?}", e5);
    assert!(e5.iter().any(|m| m.contains("`text`") && m.contains("a value input takes string")), "{:?}", e5);
    let e7 = coded(&ds, "E007");
    assert!(e7.iter().any(|m| m.contains("`src`") && m.contains("one entity each")), "{:?}", e7);
    // the new spellings without `format: 4`
    let old = desk("format: 5\n");
    let w = coded(&diags(&old.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
}

#[test]
fn item9_add_action_takes_the_new_spellings() {
    let sp = desk("format: 5\n");
    let r = mcp(&sp.0, true, &[("propose_patch", json!({"op": "add_action", "action": "log_call", "inputs": {"source": "EmailThread | CallNote", "client": "client?", "outcome": "enum[kept, lost]", "on": "date"}, "reason": "test"}))]);
    let t = text(&r[0]);
    let path = sp.0.join("actions/log_call.yaml");
    assert!(path.exists(), "{}", t);
    let written = sp.read("actions/log_call.yaml");
    assert!(written.contains("source: EmailThread | CallNote") && written.contains("client: Client?") && written.contains("outcome: enum[kept, lost]") && written.contains("on: date"), "{}", written);
    let r = mcp(&sp.0, true, &[("propose_patch", json!({"op": "add_action", "action": "log_more", "inputs": {"source": "EmailThread | Nothing"}, "reason": "test"}))]);
    assert!(text(&r[0]).contains("not `Nothing`"), "{}", text(&r[0]));
}

#[test]
fn item9_a_used_base_renames_each_entity_an_input_may_be() {
    let sp = Space::new(
        "inbase",
        &[
            ("base/ontology.yaml", "name: base\nversion: 0.1.0\nformat: 5\n"),
            ("base/types/note.yaml", "entity: Note\ndescription: A note.\nproperties:\n  note_id: { type: string, key: true, description: The id. }\n"),
            ("base/types/mail.yaml", "entity: Mail\ndescription: A mail.\nproperties:\n  mail_id: { type: string, key: true, description: The id. }\n"),
            ("base/actions/file.yaml", "action: file_it\ndescription: File a note or a mail.\ninputs:\n  item: Note | Mail\n  about: Note?\n  on: date\n"),
            ("acme/ontology.yaml", "name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: base, prefix: Desk }\n"),
        ],
    );
    let acme = sp.0.join("acme");
    let ds = diags(&acme);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    let d = cli(&acme, &["describe", "desk_file_it"]);
    assert_eq!(d["inputs"]["item"], "DeskNote | DeskMail", "{}", d);
    assert_eq!(d["inputs"]["about"], "DeskNote?", "{}", d);
    assert_eq!(d["inputs"]["on"], "date", "{}", d);
}

// ---------------- item 7: bindings that say more ----------------

/// A made-up SaaS billing export: subscriptions in a file whose amounts are cents, whose period
/// end is Unix seconds and whose plan sits inside a JSON column; only workspace plans count.
fn billing_export() -> Space {
    Space::new(
        "bind",
        &[
            ("ontology.yaml", "name: billing\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: The billing export.\n"),
            ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
            ("sources/app.yaml", "connection: app\nkind: postgres\ndescription: The app's database.\n"),
            ("data/subs.csv", "id,amount,current_period_end,metadata,status\nsub_1,4900,1767225600,\"{\"\"type\"\": \"\"workspace_plan\"\", \"\"plan\"\": \"\"team\"\"}\",active\nsub_2,9900,1767225600,\"{\"\"type\"\": \"\"addon\"\", \"\"plan\"\": \"\"seats\"\"}\",active\nsub_3,0,1764547200,\"{\"\"type\"\": \"\"workspace_plan\"\", \"\"plan\"\": \"\"free\"\"}\",canceled\n"),
            (
                "types/sub.yaml",
                "entity: Subscription\ndescription: A workspace plan subscription.\nproperties:\n  subscription_id: { type: string, key: true, description: The id. }\n  amount: { type: number, description: Dollars a period. }\n  period_end: { type: date, description: When the period ends. }\n  plan: { type: string, description: The plan. }\n  status: { type: string, description: Its status. }\nsource:\n  connection: files\n  table: subs\n  key: id\n  columns: { subscription_id: id, period_end: current_period_end, plan: metadata.plan }\n  filter: { metadata.type: workspace_plan }\n  convert: { amount: cents, period_end: unix_seconds }\ncopies:\n  - { connection: wh, table: stripe_subscriptions, key: id, lag: 1h, columns: { subscription_id: id }, description: The warehouse copy the analysts read. }\n",
            ),
        ],
    )
}

fn with_billing_rules(sp: &Space) {
    sp.write("constraints/billing.yaml", "constraints:\n  - { id: SB-001, name: A live plan is paid, applies_to: Subscription, rule: 'subscription.status != \"active\" || subscription.amount > 0', severity: block, rationale: A live plan at zero is a mistake. }\n  - { id: SB-002, name: Renew before the period ends, applies_to: Subscription, rule: 'subscription.period_end >= \"2025-12-15\"', severity: warn, rationale: Late renewals lapse. }\n");
    sp.write("actions/renew.yaml", "action: renew_plan\ndescription: Renew a plan.\ninputs: { subscription: Subscription }\n");
}

#[test]
fn item7_a_binding_keeps_only_its_rows_and_converts_columns() {
    let sp = billing_export();
    with_billing_rules(&sp);
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W118").is_empty() && coded(&ds, "W133").is_empty(), "{:?}", ds);
    let rows = cli(&sp.0, &["instances", "Subscription"]);
    let rows = rows["rows"].as_array().cloned().unwrap_or_else(|| panic!("{}", rows));
    assert_eq!(rows.len(), 2, "the add-on is not a workspace plan: {:?}", rows);
    let one = rows.iter().find(|r| r["subscription_id"] == "sub_1").unwrap();
    assert_eq!(one["amount"], json!(49.0), "{}", one);
    assert_eq!(one["period_end"], "2026-01-01", "{}", one);
    assert_eq!(one["plan"], "team", "{}", one);
    // the SQL door reads the same rows (`query` needs the `duckdb` feature, tests/README.md)
    if cfg!(feature = "duckdb") {
        let q = cli(&sp.0, &["query", "select subscription_id, amount, plan from Subscription order by subscription_id"]);
        assert_eq!(q["rows"].as_array().map(|r| r.len()), Some(2), "{}", q);
        assert_eq!(q["rows"][0]["amount"], json!(49.0), "{}", q);
        assert_eq!(q["rows"][0]["plan"], "team", "{}", q);
    }
    // a check reads converted values; a row the filter leaves out is not found
    let (v, rs, _) = check(&sp.0, "renew_plan", &["subscription=sub_1"]);
    assert_eq!(v, "pass", "{:?}", rs);
    let (v, rs, _) = check(&sp.0, "renew_plan", &["subscription=sub_3"]);
    assert_eq!(v, "warn", "{:?}", rs);
    assert!(outcome(&rs, "SB-002").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    let (v, _, notes) = check(&sp.0, "renew_plan", &["subscription=sub_2"]);
    assert_eq!(v, "unknown", "{:?}", notes);
    assert!(notes.iter().any(|n| n.contains("sub_2 was not found")), "{:?}", notes);
}

#[test]
fn item7_where_is_and_describe_say_the_filter_conversions_and_copies() {
    let sp = billing_export();
    let w = cli(&sp.0, &["where", "Subscription"]);
    assert_eq!(w["filter"]["metadata.type"], "workspace_plan", "{}", w);
    assert_eq!(w["convert"]["amount"], "cents, divided by 100", "{}", w);
    assert_eq!(w["copies"][0]["lag"], "1h", "{}", w);
    assert_eq!(w["copies"][0]["authority"], "copy", "{}", w);
    assert!(w["copies"][0]["recipe"]["query"].as_str().unwrap_or("").contains("stripe_subscriptions"), "{}", w);
    assert!(w["hint"].as_str().unwrap().contains("The record (`files`) wins when they disagree"), "{}", w);
    let d = cli(&sp.0, &["describe", "Subscription"]);
    assert!(d["source"]["filter_words"].as_str().unwrap_or("").contains("metadata.type is workspace_plan"), "{}", d);
    assert!(d["copies_words"].as_str().unwrap_or("").contains("wh.stripe_subscriptions, up to 1h behind"), "{}", d);
    // the same binding without `format: 4` asks for it
    sp.write("ontology.yaml", "name: billing\nversion: 0.1.0\nformat: 5\n");
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
}

/// An invoice is either the billing provider's or one written by hand: the parent's rows are its
/// kinds', each keyed its own way.
fn invoices() -> Space {
    Space::new(
        "kinds",
        &[
            ("ontology.yaml", "name: invoices\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Exports.\n"),
            ("data/provider_invoices.csv", "invoice_id,amount,paid\nin_1,120,true\nin_2,80,false\n"),
            ("types/invoice.yaml", "entity: Invoice\ndescription: An invoice, whoever issued it.\nproperties:\n  amount: { type: number, description: What it asks for. }\n  paid: { type: boolean, description: Paid in full. }\nrows: kinds\n"),
            ("types/provider.yaml", "entity: ProviderInvoice\ndescription: An invoice the billing provider issued.\nextends: Invoice\nproperties:\n  invoice_id: { type: string, key: true, description: The provider's id. }\nsource: { connection: files, table: provider_invoices, key: invoice_id }\n"),
            ("types/manual.yaml", "entity: ManualInvoice\ndescription: An invoice written by hand.\nextends: Invoice\nproperties:\n  number: { type: string, key: true, description: Its number. }\n  signed_by: { type: string, description: Who signed it. }\ninstances:\n  - { number: M-7, amount: 500, paid: false }\n"),
            ("constraints/inv.yaml", "constraints:\n  - { id: IN-001, name: A hand invoice is signed, applies_to: ManualInvoice, rule: manual_invoice.signed_by != null, severity: block, rationale: Unsigned paper is not an invoice. }\n  - { id: IN-002, name: Only unpaid invoices are chased, applies_to: Invoice, rule: invoice.paid != true, severity: block, rationale: Chasing a paid invoice annoys the customer. }\n"),
            ("actions/chase.yaml", "action: chase_invoice\ndescription: Remind the customer to pay.\ninputs: { invoice: Invoice }\n"),
        ],
    )
}

#[test]
fn item7_a_parents_rows_are_its_kinds_each_found_by_its_own_key() {
    let sp = invoices();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W149").is_empty(), "{:?}", ds);
    let rows = cli(&sp.0, &["instances", "Invoice"]);
    assert_eq!(rows["rows"].as_array().map(|r| r.len()), Some(3), "{}", rows);
    // `query` needs the `duckdb` feature (tests/README.md)
    if cfg!(feature = "duckdb") {
        let q = cli(&sp.0, &["query", "select amount from Invoice order by amount"]);
        assert_eq!(q["rows"].as_array().map(|r| r.len()), Some(3), "{}", q);
    }
    let w = cli(&sp.0, &["where", "Invoice"]);
    assert_eq!(w["rows_of_kinds"].as_array().map(|r| r.len()), Some(2), "{}", w);
    assert!(w["hint"].as_str().unwrap().contains("ProviderInvoice in files.provider_invoices (key invoice_id)"), "{}", w);
    // a key one kind has: read as that kind, and its rules run
    let (v, rs, notes) = check(&sp.0, "chase_invoice", &["invoice=M-7"]);
    assert_eq!(v, "fail", "{:?} {:?}", rs, notes);
    assert!(outcome(&rs, "IN-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    assert!(notes.iter().any(|n| n.contains("`invoice` = M-7 is a ManualInvoice")), "{:?}", notes);
    let (v, rs, _) = check(&sp.0, "chase_invoice", &["invoice=in_1"]);
    assert_eq!(v, "fail");
    assert!(outcome(&rs, "IN-002").map(|o| !o.1).unwrap_or(false) && outcome(&rs, "IN-001").is_none(), "{:?}", rs);
    let (v, _, _) = check(&sp.0, "chase_invoice", &["invoice=in_2"]);
    assert_eq!(v, "pass");
}

#[test]
fn item7_a_link_resolved_elsewhere_is_never_read_as_not_linked() {
    let sp = connectors(None);
    // both keyed `id`, a guarded link, no field here naming the workspace: W135 until it says where
    assert_eq!(coded(&diags(&sp.0), "W135").len(), 1);
    sp.write("ontology.yaml", "name: connectors\nversion: 0.1.0\nformat: 5\n");
    sp.write("types/connector.yaml", "entity: Connector\ndescription: A data connector.\nproperties:\n  id: { type: string, key: true, description: The id. }\nrelationships:\n  for_workspace: { to: Workspace, cardinality: many-to-one, description: The workspace it belongs to; the app keeps the pairs., resolved: elsewhere }\n");
    let ds = diags(&sp.0);
    assert!(coded(&ds, "W135").is_empty() && errors(&ds).is_empty(), "{:?}", ds);
    let j = cli(&sp.0, &["check", "pause_connector", "workspace={\"id\":\"ws1\",\"locked\":true}", "connector={\"id\":\"c2\"}"]);
    let r = j["results"].as_array().unwrap().iter().find(|r| r["id"] == "CN-001").cloned().unwrap_or_else(|| panic!("{}", j));
    assert_eq!(r["passed"], false, "{}", j);
    assert_eq!(r["note"], "treated as linked; the link was not looked up", "{}", j);
    let d = cli(&sp.0, &["describe", "Connector.for_workspace"]);
    assert_eq!(d["resolved"], "elsewhere", "{}", d);
}

#[test]
fn item7_validate_says_what_a_binding_cant_do() {
    let sp = billing_export();
    sp.write("types/bad.yaml", "entity: Charge\ndescription: A charge.\nproperties:\n  charge_id: { type: string, key: true, description: The id. }\n  amount: { type: number, description: Dollars. }\nsource:\n  connection: files\n  table: subs\n  key: id\n  convert: { total: cents, amount: pennies }\ncopies:\n  - { connection: nowhere, table: charges, key: id }\n  - { connection: wh, table: charges, lag: soon, authority: record }\n  - { connection: wh, table: charges_raw }\n");
    sp.write("types/parent.yaml", "entity: Payment\ndescription: A payment.\nproperties:\n  amount: { type: number, description: Dollars. }\nrows: kinds\nsource: { connection: files, table: subs }\n");
    sp.write("types/odd.yaml", "entity: Refund\ndescription: A refund.\nproperties:\n  refund_id: { type: string, key: true, description: The id. }\nrows: everything\nrelationships:\n  of_charge: { to: Charge, cardinality: many-to-one, description: The charge it returns., resolved: maybe }\n");
    let ds = diags(&sp.0);
    let e = coded(&ds, "E035");
    assert!(e.iter().any(|m| m.contains("converts `total`, which is not one of its fields")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("by `pennies`")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("`nowhere`") && m.contains("names no source")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("Payment says `rows: kinds` and has rows of its own")), "{:?}", e);
    let w = coded(&ds, "W149");
    assert!(w.iter().any(|m| m.contains("`lag: soon`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`authority: record`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("copy 3") && m.contains("no `key`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`rows: everything`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`resolved: maybe`")), "{:?}", w);
}

// ---------------- item 3: other spaces and overrides; item 2: a rule that reads a metric ----------------

/// An agency's space beside one client's, on one server: the agency closes an engagement only once
/// the client's margin is accepted in the client's own space.
fn agency_beside_client() -> (Space, PathBuf, PathBuf) {
    let sp = Space::new(
        "xspace",
        &[
            ("agency/ontology.yaml", "name: agency\nversion: 0.1.0\nformat: 5\n"),
            ("agency/sources/crm.yaml", "connection: crm\nkind: mcp\nserver: crm\ndescription: The agency's CRM.\n"),
            ("agency/types/engagement.yaml", "entity: Engagement\ndescription: Work for one client.\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n  client_space: { type: string, description: The client's space on this server. }\n"),
            ("agency/logic/metrics.yaml", "metrics:\n  - metric: managed_starts\n    description: Managed engagements started this quarter.\n    owner: Sales lead\n    source: { connection: crm, tool: count_starts, measure: count }\n"),
            (
                "agency/constraints/eng.yaml",
                "constraints:\n  - { id: EN-001, name: The client's margin is accepted in its space, applies_to: Engagement, rule: 'accepted(engagement.client_space + \":metric:contribution_margin\")', severity: block, rationale: Profit is quoted only on a margin the client signed off. }\n  - { id: EN-002, name: The client space defines revenue, applies_to: close_engagement, rule: 'defined(\"acme:metric:revenue\")', severity: warn, rationale: A close-out report reads it. }\n  - { id: EN-003, name: Ten managed starts a quarter, applies_to: close_engagement, rule: 'metric(\"managed_starts\") >= 10', severity: warn, rationale: Below ten capacity planning changes. }\n",
            ),
            ("agency/actions/close.yaml", "action: close_engagement\ndescription: Close an engagement with its report.\ninputs: { engagement: Engagement }\n"),
            ("acme/ontology.yaml", "name: acme\nversion: 0.1.0\nformat: 5\n"),
            ("acme/sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The client's warehouse.\n"),
            ("acme/types/order.yaml", "entity: Order\ndescription: A store order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n"),
            ("acme/logic/metrics.yaml", "metrics:\n  - metric: revenue\n    description: Store revenue.\n    owner: Analytics team\n    source: { connection: wh, table: orders, measure: sum(total) }\n  - metric: contribution_margin\n    description: Revenue less the direct costs, as the client agreed.\n    owner: Finance lead\n    source: { connection: wh, table: margin, measure: avg(margin_pct) }\n"),
        ],
    );
    let (agency, acme) = (sp.0.join("agency"), sp.0.join("acme"));
    (sp, agency, acme)
}

#[test]
fn item3_a_rule_reads_another_spaces_definition_and_whether_it_is_accepted() {
    let (_sp, agency, acme) = agency_beside_client();
    let ds = diags(&agency);
    assert!(errors(&ds).is_empty() && coded(&ds, "W150").is_empty() && coded(&ds, "W104").is_empty(), "{:?}", ds);
    let e = "engagement={\"engagement_id\":\"E-1\",\"client_space\":\"acme\"}";
    // defined there, not accepted yet
    let (v, rs, _) = check(&agency, "close_engagement", &[e, "--metric", "managed_starts=12"]);
    assert_eq!(v, "fail", "{:?}", rs);
    assert!(outcome(&rs, "EN-001").map(|o| !o.1 && o.2.is_none()).unwrap_or(false), "{:?}", rs);
    assert!(outcome(&rs, "EN-002").map(|o| o.1).unwrap_or(false), "{:?}", rs);
    // a person accepts it in the client's space: the agency's check sees it
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["trust", "accept", "contribution_margin", "--by", "Finance lead", "--no-examples", "--dir"]).arg(&acme).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (v, rs, _) = check(&agency, "close_engagement", &[e, "--metric", "managed_starts=12"]);
    assert_eq!(v, "pass", "{:?}", rs);
    // a space not on this server: said, never a pass
    let (v, rs, _) = check(&agency, "close_engagement", &["engagement={\"engagement_id\":\"E-2\",\"client_space\":\"beta\"}", "--metric", "managed_starts=12"]);
    assert_eq!(v, "unknown", "{:?}", rs);
    assert!(outcome(&rs, "EN-001").and_then(|o| o.2.clone()).unwrap_or_default().contains("no space `beta`"), "{:?}", rs);
    // validate reads a literal reference
    fs::write(agency.join("constraints/more.yaml"), "constraints:\n  - { id: EN-010, name: A wrong reference, applies_to: close_engagement, rule: 'defined(\"acme:metric:nothing\") || defined(\"beta:Order\") || defined(\"acme-only\")', severity: info, rationale: For the test. }\n  - { id: EN-011, name: An unknown metric, applies_to: close_engagement, rule: 'metric(\"nothing\") > 0', severity: info, rationale: For the test. }\n").unwrap();
    let w = coded(&diags(&agency), "W150");
    assert!(w.iter().any(|m| m.contains("space `acme` has no metric `nothing`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("no space `beta`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`acme-only` is not a reference")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("no metric `nothing` here")), "{:?}", w);
}

#[test]
fn item2_a_rule_reads_a_metric_value_the_agent_passes() {
    let (_sp, agency, acme) = agency_beside_client();
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["trust", "accept", "contribution_margin", "--by", "Finance lead", "--no-examples", "--dir"]).arg(&acme).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let e = "engagement={\"engagement_id\":\"E-1\",\"client_space\":\"acme\"}";
    // without the value the rule can't be evaluated, and the answer says which value to pass
    let (v, rs, _) = check(&agency, "close_engagement", &[e]);
    assert_eq!(v, "unknown", "{:?}", rs);
    assert!(outcome(&rs, "EN-003").and_then(|o| o.2.clone()).unwrap_or_default().contains("needs the value of metric `managed_starts`"), "{:?}", rs);
    let (v, rs, _) = check(&agency, "close_engagement", &[e, "--metric", "managed_starts=7"]);
    assert_eq!(v, "warn", "{:?}", rs);
    assert!(outcome(&rs, "EN-003").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    // over MCP: `metrics` beside `inputs`
    let r = mcp(&agency, false, &[("validate", json!({"action": "close_engagement", "inputs": {"engagement": {"engagement_id": "E-1", "client_space": "acme"}}, "metrics": {"managed_starts": 11}}))]);
    let rep: Json = serde_json::from_str(&text(&r[0])).unwrap_or_else(|_| panic!("{}", text(&r[0])));
    assert_eq!(rep["verdict"], "pass", "{}", rep);
}

#[test]
fn item3_an_override_records_the_base_it_read_and_says_when_the_base_changes() {
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  dataset: acme_shop\n");
    fs::create_dir_all(acme.join("logic")).unwrap();
    fs::write(acme.join("logic/revenue.yaml"), "metrics:\n  - metric: revenue\n    description: Store revenue, as this client counts it.\n    owner: Analytics team\n    source: { connection: wh, table: acme_shop.orders, measure: sum(total) }\n").unwrap();
    let o = coded(&diags(&acme), "W147");
    let m = o.iter().find(|m| m.contains("metric revenue overrides")).cloned().unwrap_or_else(|| panic!("{:?}", o));
    let fp = m.rsplit("base: ").next().and_then(|r| r.split(' ').next()).unwrap_or_else(|| panic!("{}", m)).to_string();
    // recorded: said once, no warning
    fs::write(acme.join("ontology.yaml"), format!("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - {{ space: client-base }}\nparams:\n  dataset: acme_shop\noverrides:\n  - {{ kind: metric, name: revenue, base: {} }}\n", fp)).unwrap();
    let ds = diags(&acme);
    assert!(coded(&ds, "W147").iter().all(|m| !m.contains("metric revenue")) && coded(&ds, "W151").is_empty(), "{:?}", ds);
    // the base changes underneath
    let base = acme.parent().unwrap().join("client-base/logic/metrics.yaml");
    let text = fs::read_to_string(&base).unwrap().replace("description: Store revenue.", "description: Store revenue, net of refunds.");
    fs::write(&base, text).unwrap();
    let w = coded(&diags(&acme), "W151");
    assert!(w.iter().any(|m| m.contains("metric revenue from space client-base changed since this space overrode it") && m.contains(&fp)), "{:?}", w);
    // a record of an override the space no longer makes
    fs::remove_file(acme.join("logic/revenue.yaml")).unwrap();
    let w = coded(&diags(&acme), "W151");
    assert!(w.iter().any(|m| m.contains("no longer overrides")), "{:?}", w);
}

#[test]
fn item2_the_spaces_time_zone_survives_ossie_and_turtle() {
    let sp = Space::new("tz", &[("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 5\ntime_zone: America/New_York\n"), ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n")]);
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
        assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    };
    let dir = sp.0.to_str().unwrap().to_string();
    let (exp, ttl) = (sp.0.join("out-ossie"), sp.0.join("out.ttl"));
    run(&["export", "--ossie", "--no-examples", "--dir", &dir, "--out", exp.to_str().unwrap()]);
    let stem = fs::read_dir(&exp).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(".semantic_model.yaml")).unwrap().to_string_lossy().trim_end_matches(".semantic_model.yaml").to_string();
    let (a, b) = (std::env::temp_dir().join(format!("lorefile-f4-tz-a-{}", std::process::id())), std::env::temp_dir().join(format!("lorefile-f4-tz-b-{}", std::process::id())));
    let _ = (fs::remove_dir_all(&a), fs::remove_dir_all(&b));
    run(&["import", "--from-ossie", &format!("{}.semantic_model.yaml", stem), "--ontology", &format!("{}.ontology.yaml", stem), "--mapping", &format!("{}.mapping.yaml", stem), "--into", a.to_str().unwrap()]);
    let mut back = vec![&a];
    // Turtle needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        run(&["export", "--rdf", "--no-examples", "--dir", &dir, "--out", ttl.to_str().unwrap()]);
        run(&["import", "--from-rdf", ttl.to_str().unwrap(), "--into", b.to_str().unwrap()]);
        back.push(&b);
    }
    for d in back {
        let m = fs::read_to_string(d.join("ontology.yaml")).unwrap();
        assert!(m.contains("time_zone: America/New_York") && m.contains("format: 5"), "{}", m);
    }
    let _ = (fs::remove_dir_all(&a), fs::remove_dir_all(&b));
}

// ---------------- item 4: composite keys ----------------

#[test]
fn item4_a_composite_key_finds_a_row_by_every_key_field() {
    let sp = Space::new(
        "ckey",
        &[
            ("ontology.yaml", "name: model\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Model inputs.\n"),
            ("data/days.csv", "date,location,spend,orders\n2026-11-01,NYC,120,4\n2026-11-01,LA,0,3\n2026-11-02,NYC,90,0\n"),
            ("types/day.yaml", "entity: ModellingDay\ndescription: One day in one place, as a model reads it.\nproperties:\n  date: { type: date, key: true, description: The day. }\n  location: { type: string, key: true, description: The place. }\n  spend: { type: number, description: Spend that day. }\n  orders: { type: integer, description: Orders that day. }\nsource: { connection: files, table: days, key: [date, location] }\n"),
            ("constraints/day.yaml", "constraints:\n  - { id: MD-001, name: Orders without spend are said, applies_to: ModellingDay, rule: modelling_day.spend > 0 || modelling_day.orders == 0, severity: warn, rationale: A day with orders and no spend is organic or a gap. }\n"),
            ("actions/use.yaml", "action: use_day\ndescription: Put a day into the model.\ninputs: { day: ModellingDay }\n"),
        ],
    );
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W149").is_empty() && coded(&ds, "W118").is_empty(), "{:?}", ds);
    let (v, rs, _) = check(&sp.0, "use_day", &["day=2026-11-01|LA"]);
    assert_eq!(v, "warn", "{:?}", rs);
    let (v, _, _) = check(&sp.0, "use_day", &["day=2026-11-01|NYC"]);
    assert_eq!(v, "pass");
    let (v, _, notes) = check(&sp.0, "use_day", &["day=2026-11-01"]);
    assert_eq!(v, "unknown", "half a key finds no row: {:?}", notes);
    let d = cli(&sp.0, &["describe", "ModellingDay"]);
    assert_eq!(d["key_fields"], json!(["date", "location"]), "{}", d);
    let w = cli(&sp.0, &["where", "ModellingDay"]);
    assert!(w["recipe"].is_object() || w["readable_here"] == true, "{}", w);
    // a binding whose key names fewer columns than the key has fields
    sp.write("types/day.yaml", &sp.read("types/day.yaml").replace("key: [date, location]", "key: [date, location, channel]"));
    let w = coded(&diags(&sp.0), "W149");
    assert!(w.iter().any(|m| m.contains("names 3 columns") && m.contains("2 key fields")), "{:?}", w);
    // without `format: 4`
    sp.write("ontology.yaml", "name: model\nformat: 5\nversion: 0.1.0\n");
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
}

// ---------------- item 10: sensitivity honoured ----------------

#[test]
fn item10_personal_values_are_masked_where_rows_are_listed_and_read_by_checks() {
    let sp = Space::new(
        "mask",
        &[
            ("ontology.yaml", "name: crm\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: A CRM export.\n"),
            ("data/contacts.csv", "contact_id,email,plan\nc1,ana@example.com,pro\nc2,,free\n"),
            ("types/contact.yaml", "entity: Contact\ndescription: A person we may email.\nproperties:\n  contact_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\n  plan: { type: string, description: Their plan. }\nsource: { connection: files, table: contacts, key: contact_id }\n"),
            ("constraints/c.yaml", "constraints:\n  - { id: CT-001, name: Only our own test domain, applies_to: Contact, rule: 'contact.email != null && contact.email.endsWith(\"@example.com\")', severity: block, rationale: For the test. }\n"),
            ("actions/send.yaml", "action: email_contact\ndescription: Write to a contact.\ninputs: { contact: Contact }\n"),
        ],
    );
    assert!(errors(&diags(&sp.0)).is_empty());
    // the check reads the value itself
    let (v, rs, _) = check(&sp.0, "email_contact", &["contact=c1"]);
    assert_eq!(v, "pass", "{:?}", rs);
    let (v, _, _) = check(&sp.0, "email_contact", &["contact=c2"]);
    assert_eq!(v, "fail");
    // what lists rows masks it, null kept null
    let rows = cli(&sp.0, &["instances", "Contact"]);
    let rows = rows["rows"].as_array().cloned().unwrap();
    assert_eq!(rows.iter().find(|r| r["contact_id"] == "c1").unwrap()["email"], "•••", "{:?}", rows);
    assert!(rows.iter().find(|r| r["contact_id"] == "c2").unwrap()["email"].is_null(), "{:?}", rows);
    // `query` needs the `duckdb` feature (tests/README.md)
    if cfg!(feature = "duckdb") {
        let q = cli(&sp.0, &["query", "select contact_id, email from Contact order by contact_id"]);
        assert_eq!(q["rows"][0]["email"], "•••", "{}", q);
        assert!(q["rows"][1]["email"].is_null(), "{}", q);
        assert!(!q.to_string().contains("ana@example.com"), "{}", q);
    }
    let r = mcp(&sp.0, false, &[("instances", json!({"type": "Contact"})), ("instances", json!({"type": "Contact", "key": "c1"}))]);
    assert!(!text(&r[0]).contains("ana@example.com") && text(&r[0]).contains("•••"), "{}", text(&r[0]));
    assert!(!text(&r[1]).contains("ana@example.com"), "{}", text(&r[1]));
    // inline rows with a personal value: warned, and exports leave the value out
    sp.write("types/owner.yaml", "entity: AccountOwner\ndescription: Who owns an account.\nproperties:\n  owner_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Their email. }\ninstances:\n  - { owner_id: o1, email: lee@example.com }\n");
    let w = coded(&diags(&sp.0), "W152");
    assert!(w.iter().any(|m| m.contains("AccountOwner") && m.contains("`email`")), "{:?}", w);
    let out = sp.0.join("exp");
    let ttl = sp.0.join("s.ttl");
    let mut exports = vec![vec!["export", "--ossie", "--no-examples", "--dir", sp.0.to_str().unwrap(), "--out", out.to_str().unwrap()]];
    // Turtle needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        exports.push(vec!["export", "--rdf", "--no-examples", "--dir", sp.0.to_str().unwrap(), "--out", ttl.to_str().unwrap()]);
    }
    for args in exports {
        let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let mut all = if cfg!(feature = "rdf") { fs::read_to_string(&ttl).unwrap() } else { String::new() };
    for e in fs::read_dir(&out).unwrap() {
        all.push_str(&fs::read_to_string(e.unwrap().path()).unwrap());
    }
    assert!(!all.contains("lee@example.com") && all.contains("o1"), "the export carries the row, not the email");
}

// ---------------- item 10: rules on a field set ----------------

#[test]
fn item10_a_rule_on_a_field_set_runs_on_every_entity_that_includes_it() {
    let sp = Space::new(
        "fset",
        &[
            ("ontology.yaml", "name: context\nversion: 0.1.0\nformat: 5\n"),
            ("fields/pointer.yaml", "field_set: pointer\ndescription: Where a saved thing lives, and who saved it.\nproperties:\n  source_ref: { type: string, description: The id in the system it lives in. }\n  saved_by: { type: string, description: Who saved it. }\n"),
            ("fields/planned.yaml", "field_set: planned_actual\ndescription: A planned time and what happened.\nproperties:\n  scheduled_at: { type: datetime, description: Planned. }\n  actual_at: { type: datetime, description: What happened. }\n"),
            ("types/email.yaml", "entity: EmailPointer\ndescription: A pointer to an email thread.\nincludes: [pointer]\nproperties:\n  pointer_id: { type: string, key: true, description: The id. }\n"),
            ("types/chat.yaml", "entity: ChatPointer\ndescription: A pointer to a chat thread.\nincludes: [pointer]\nproperties:\n  pointer_id: { type: string, key: true, description: The id. }\n"),
            ("types/turn.yaml", "entity: Turnaround\ndescription: An aircraft on the ground.\nincludes: [{ set: planned_actual, prefix: off_block }, { set: planned_actual, prefix: on_block }]\nproperties:\n  turn_id: { type: string, key: true, description: The id. }\n"),
            ("constraints/sets.yaml", "constraints:\n  - { id: PT-001, name: A pointer says who saved it, applies_to: pointer, rule: saved_by != null, severity: block, rationale: Every saved pointer has an owner. }\n  - { id: PA-001, name: Nothing happens before it is planned, applies_to: planned_actual, rule: actual_at == null || scheduled_at != null, severity: warn, rationale: An actual time without a plan is a data gap. }\n"),
            ("actions/a.yaml", "action: save_email\ndescription: Save an email pointer.\ninputs: { pointer: EmailPointer }\n"),
            ("actions/b.yaml", "action: save_chat\ndescription: Save a chat pointer.\ninputs: { pointer: ChatPointer }\n"),
            ("actions/c.yaml", "action: close_turn\ndescription: Close a turnaround.\ninputs: { turn: Turnaround }\n"),
        ],
    );
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W104").is_empty() && coded(&ds, "W127").is_empty() && coded(&ds, "W118").is_empty(), "{:?}", ds);
    // one rule, both pointer types
    let (v, rs, _) = check(&sp.0, "save_email", &["pointer={\"pointer_id\":\"P1\",\"source_ref\":\"t-1\"}"]);
    assert_eq!(v, "fail", "{:?}", rs);
    assert!(outcome(&rs, "PT-001").map(|o| !o.1).unwrap_or(false), "{:?}", rs);
    let (v, _, _) = check(&sp.0, "save_chat", &["pointer={\"pointer_id\":\"P2\",\"source_ref\":\"c-1\",\"saved_by\":\"Ana\"}"]);
    assert_eq!(v, "pass");
    // a set included twice: checked once per prefix
    let j = cli(&sp.0, &["check", "close_turn", "turn={\"turn_id\":\"T1\",\"off_block_scheduled_at\":\"2026-12-01T09:00:00Z\",\"off_block_actual_at\":\"2026-12-01T09:05:00Z\",\"on_block_actual_at\":\"2026-12-01T08:55:00Z\"}"]);
    let pa: Vec<&Json> = j["results"].as_array().unwrap().iter().filter(|r| r["id"] == "PA-001").collect();
    assert_eq!(pa.len(), 2, "{}", j);
    assert_eq!(pa.iter().filter(|r| r["passed"] == false).count(), 1, "{}", j);
    assert_eq!(j["verdict"], "warn", "{}", j);
    // the plan says why it runs, and a rule reading a field the set hasn't is W104
    let d = cli(&sp.0, &["describe", "save_email"]);
    assert!(d.to_string().contains("which includes the fields of `pointer`"), "{}", d);
    sp.write("constraints/bad.yaml", "constraints:\n  - { id: PT-009, name: A wrong field, applies_to: pointer, rule: saved_on != null, severity: info, rationale: For the test. }\n");
    let w = coded(&diags(&sp.0), "W104");
    assert!(w.iter().any(|m| m.contains("PT-009") && m.contains("saved_on")), "{:?}", w);
}

// ---------------- B3: validate narrowed to an area or a path ----------------

#[test]
fn b3_validate_narrows_to_an_area_or_a_path() {
    let sp = Space::new(
        "narrow",
        &[
            ("ontology.yaml", "name: firm\nformat: 5\nversion: 0.1.0\n"),
            ("types/billing/invoice.yaml", "entity: Invoice\ndescription: An invoice.\narea: Billing\nproperties:\n  invoice_id: { type: string, key: true, description: The id. }\n"),
            ("types/billing/refund.yaml", "entity: Refund\ndescription: A refund.\narea: Billing / Refunds\nproperties:\n  refund_id: { type: string, key: true, description: The id. }\n"),
            ("types/sales/deal.yaml", "entity: Deal\ndescription: A deal.\narea: Sales\nproperties:\n  deal_id: { type: string, key: true, description: The id. }\n"),
            ("constraints/billing.yaml", "constraints:\n  - { id: BI-001, name: Invoices have an id, applies_to: Invoice, rule: invoice_id != null, severity: block }\n  - { id: RF-001, name: Refunds have an id, applies_to: Refund, rule: refund_id != null, severity: block }\n"),
            ("constraints/sales.yaml", "constraints:\n  - { id: SA-001, name: Deals have an id, applies_to: Deal, rule: deal_id != null, severity: block }\n"),
        ],
    );
    let ids = |args: &[&str]| -> Vec<String> {
        let mut a = vec!["validate"];
        a.extend_from_slice(args);
        let mut v: Vec<String> = cli(&sp.0, &a)["diagnostics"].as_array().cloned().unwrap_or_default().into_iter().filter(|d| d["code"] == "W102").map(|d| d["message"].as_str().unwrap_or("").split_whitespace().nth(2).unwrap_or("").to_string()).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&[]), vec!["BI-001", "RF-001", "SA-001"]);
    // an area takes its sub-areas; a path takes the files under it
    assert_eq!(ids(&["--area", "Billing"]), vec!["BI-001", "RF-001"]);
    assert_eq!(ids(&["--area", "billing / refunds"]), vec!["RF-001"]);
    assert_eq!(ids(&["--path", "constraints/sales"]), vec!["SA-001"]);
    assert_eq!(ids(&["--area", "Sales", "--path", "constraints/billing"]), Vec::<String>::new());
}

// ---------------- the format freeze, N2: the rule language marks a space format 4 ----------------

/// A format 3 space (it has a field set), with an order, its refunds, a span, a field named `rows`
/// and a metric: what each family of format 4's rule spellings names.
fn format3_shop() -> Space {
    Space::new(
        "f3shop",
        &[
            ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 5\n"),
            ("fields/span.yaml", "field_set: span\ndescription: When it runs.\nproperties:\n  starts_on: { type: date, description: First day. }\n  ends_on: { type: date, description: Last day. }\n"),
            ("types/order.yaml", "entity: Order\ndescription: One order.\nincludes: [span]\nproperties:\n  id: { type: string, key: true, description: The id. }\n  total: { type: number, description: What it cost. }\n  placed_at: { type: datetime, description: When it was placed. }\n  rows: { type: integer, description: How many lines it has. }\n"),
            ("types/refund.yaml", "entity: Refund\ndescription: Money sent back.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  order_id: { type: string, description: The order. }\n  amount: { type: number, description: How much. }\nrelationships:\n  for_order: { to: Order, cardinality: many-to-one, description: The order it refunds. }\n"),
            ("logic/metrics.yaml", "metrics:\n  - metric: refund_rate\n    description: Refunds over orders.\n    owner: Finance\n    sql: select 1\n"),
            ("actions/refund.yaml", "action: refund_order\ndescription: Send money back.\ninputs: { order: Order }\n"),
        ],
    )
}

/// Each rule (format 4's rule language, which once marked a space format 4), added by `propose_patch`
/// `add_constraint`, saves into a format 5 space and leaves it format 5; written by hand, nothing asks
/// for a number (W118 is retired in 0.4.x). `names` were W118's words in 0.x.
fn marks_format_4(applies_to: &str, cases: &[(&str, &[&str])]) {
    for (i, (rule, _names)) in cases.iter().enumerate() {
        let sp = format3_shop();
        let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "add_constraint", "applies_to": applies_to, "name": format!("Rule {}", i + 1), "rule": rule, "severity": "warn", "rationale": "For the test.", "reason": "test" }))]);
        let manifest = sp.read("ontology.yaml");
        assert_eq!(manifest.matches("format:").count(), 1, "{}: the save left {:?}: {}", rule, manifest, text(&r[0]));
        assert!(manifest.contains("format: 5"), "{}: {:?}", rule, manifest);
        assert!(errors(&diags(&sp.0)).is_empty() && coded(&diags(&sp.0), "W118").is_empty(), "{}: {:?}", rule, diags(&sp.0));

        let sp = format3_shop();
        sp.write("constraints/hand.yaml", &format!("constraints:\n  - {{ id: HD-001, name: By hand, applies_to: {}, rule: '{}', severity: warn, rationale: For the test. }}\n", applies_to, rule.replace('\'', "''")));
        assert!(coded(&diags(&sp.0), "W118").is_empty(), "{}: {:?}", rule, diags(&sp.0));
    }
}

/// Each rule stays format 3: the save leaves `format: 3`, and by hand there is no W118.
fn stays_format_3(applies_to: &str, rules: &[&str]) {
    for (i, rule) in rules.iter().enumerate() {
        let sp = format3_shop();
        let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "add_constraint", "applies_to": applies_to, "name": format!("Rule {}", i + 1), "rule": rule, "severity": "warn", "rationale": "For the test.", "reason": "r" }))]);
        assert!(sp.read("constraints/order.yaml").contains("Rule"), "{}: not saved: {}", rule, text(&r[0]));
        assert!(sp.read("ontology.yaml").contains("format: 5"), "{}: {}", rule, sp.read("ontology.yaml"));
        let ds = diags(&sp.0);
        assert!(coded(&ds, "W118").is_empty() && errors(&ds).is_empty(), "{}: {:?}", rule, ds);
    }
}

#[test]
fn freeze_n2_the_clock_marks_format_4() {
    marks_format_4("Order", &[("placed_at <= now()", &["the rule function `now()`"]), ("ends_on == null || ends_on >= today()", &["the rule function `today()`"])]);
}

#[test]
fn freeze_n2_linked_rows_and_the_three_argument_shorthands_mark_format_4() {
    marks_format_4(
        "refund_order",
        &[
            (r#"count(rows(order, "Refund.for_order"), r, r.amount > 0) < 3"#, &["the rule function `rows()`", "the shorthand `count(xs, x, P)`"]),
            (r#"!exists(rows(order, "Refund.for_order"), r, r.amount > 100)"#, &["`exists(xs, x, P)`"]),
            (r#"all(rows(order, "Refund.for_order"), r, r.amount > 0)"#, &["`all(xs, x, P)`"]),
        ],
    );
}

#[test]
fn freeze_n2_dates_mark_format_4() {
    marks_format_4(
        "Order",
        &[
            ("ends_on == null || days(ends_on - starts_on) <= 30", &["the rule function `days()`"]),
            (r#"!overlaps(starts_on, ends_on, "2026-12-24", "2026-12-26")"#, &["the rule function `overlaps()`"]),
            (r#"ends_on == null || ends_on - starts_on <= duration("7d")"#, &[r#"the shorthand `duration("7d")`"#]),
        ],
    );
}

#[test]
fn freeze_n2_other_spaces_and_metrics_mark_format_4() {
    marks_format_4(
        "refund_order",
        &[
            (r#"metric("refund_rate") < 0.1"#, &["the rule function `metric()`"]),
            (r#"defined("shop:metric:refund_rate")"#, &["the rule function `defined()`"]),
            (r#"accepted("shop:metric:refund_rate")"#, &["the rule function `accepted()`"]),
        ],
    );
}

/// A guardrail with this `sql:`, as a whole constraints file (`add_constraint` takes no `sql:`).
fn sql_rule(sql: &str) -> String {
    format!("constraints:\n  - id: OR-001\n    name: No second refund\n    applies_to: refund_order\n    rule: \"true\"\n    sql: \"{}\"\n    severity: warn\n    rationale: For the test.\n", sql)
}

#[test]
fn freeze_n2_a_sql_template_marks_format_4_and_plain_sql_does_not() {
    let templated = sql_rule("select count(*) = 0 from refunds where order_id = '{{order.id}}'");
    let sp = format3_shop();
    let r = mcp(&sp.0, true, &[("propose_change", json!({ "file": "constraints/refunds.yaml", "content": templated, "reason": "r" }))]);
    assert!(sp.read("ontology.yaml").contains("format: 5"), "{}: {}", sp.read("ontology.yaml"), text(&r[0]));
    let sp = format3_shop();
    sp.write("constraints/refunds.yaml", &templated);
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);

    let plain = sql_rule("select count(*) = 0 from refunds where amount < 0");
    let sp = format3_shop();
    let r = mcp(&sp.0, true, &[("propose_change", json!({ "file": "constraints/refunds.yaml", "content": plain, "reason": "r" }))]);
    assert!(sp.read("constraints/refunds.yaml").contains("amount < 0"), "{}", text(&r[0]));
    assert!(sp.read("ontology.yaml").contains("format: 5"), "{}", sp.read("ontology.yaml"));
    assert!(coded(&diags(&sp.0), "W118").is_empty(), "{:?}", diags(&sp.0));
}

#[test]
fn freeze_n2_cel_s_own_spellings_and_a_field_named_rows_stay_format_3() {
    stays_format_3("Order", &["[total].exists(x, x >= 0.0)", r#"duration("168h") > duration("0s")"#, "self.rows >= 0"]);
}

/// #75: two bases that define one name. The first listed in `uses:` wins (today's order, kept: a
/// reversal would be a verdict change), and W147 names both bases instead of calling it this space's
/// override; `describe` says where the winner comes from.
#[test]
fn item3_two_bases_define_one_name_and_the_first_listed_wins() {
    let sp = Space::new(
        "two-bases",
        &[
            ("acme-org/ontology.yaml", "name: acme-org\nversion: 0.1.0\nformat: 5\n"),
            ("acme-org/types/lead.yaml", "entity: Lead\ndescription: Anyone who wrote to us.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n"),
            ("acme-sales/ontology.yaml", "name: acme-sales\nversion: 0.1.0\nformat: 5\n"),
            ("acme-sales/types/lead.yaml", "entity: Lead\ndescription: Someone sales spoke to.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n"),
            ("sam/ontology.yaml", "name: sam\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: acme-sales }\n  - { space: acme-org }\n"),
        ],
    );
    let sam = sp.0.join("sam");
    let ds = diags(&sam);
    let w = coded(&ds, "W147");
    assert_eq!(w.len(), 1, "{:?}", ds);
    assert!(w[0].starts_with("entity Lead is in two bases: space acme-sales's is used and space acme-org's is shadowed, because space acme-sales is listed before space acme-org in `uses:`."), "{:?}", w);
    assert!(!w[0].contains("this space's is the one that counts") && !w[0].contains("nearest"), "{:?}", w);
    let d = cli(&sam, &["describe", "Lead"]);
    assert_eq!(d["description"], "Someone sales spoke to.", "{}", d);
    assert_eq!(d["comes_from"], "space acme-sales (shadows space acme-org)", "{}", d);
    // recorded with an old fingerprint: W151 says the shadowed one changed, never "this space overrode it"
    let fp = w[0].rsplit("base: ").next().and_then(|r| r.split(' ').next()).unwrap().to_string();
    assert!(!fp.is_empty());
    sp.write("sam/ontology.yaml", "name: sam\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: acme-sales }\n  - { space: acme-org }\noverrides:\n  - { kind: entity, name: Lead, base: 000000000000 }\n");
    let w151 = coded(&diags(&sam), "W151");
    assert!(w151.iter().any(|m| m.starts_with("entity Lead from space acme-org (shadowed by space acme-sales's) changed since this space recorded it (it recorded base 000000000000")), "{:?}", w151);
    // listed the other way round, the other base wins: the order is the rule
    sp.write("sam/ontology.yaml", "name: sam\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: acme-org }\n  - { space: acme-sales }\n");
    assert_eq!(cli(&sam, &["describe", "Lead"])["description"], "Anyone who wrote to us.");
    // this space's own copy is still an override, said as before
    sp.write("sam/types/lead.yaml", "entity: Lead\ndescription: Mine.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n");
    let w = coded(&diags(&sam), "W147");
    assert!(w.iter().any(|m| m.starts_with("entity Lead overrides the one from space acme-org: this space's is the one that counts")), "{:?}", w);
}

/// The 0.4.4 review, ontology 2: a base brings its own bases with it, so everything under the first
/// listed base wins over the second, however deep; the words name the listed base that brought it.
#[test]
fn item3_a_base_reached_through_another_wins_and_the_words_name_the_path() {
    let lead = |d: &str| format!("entity: Lead\ndescription: {}\nproperties:\n  lead_id: {{ type: string, key: true, description: The id. }}\n", d);
    let sp = Space::new(
        "deep-bases",
        &[
            ("deep/ontology.yaml", "name: deep\nversion: 0.1.0\nformat: 5\n"),
            ("deep/types/lead.yaml", &lead("Deep's lead.")),
            ("mid/ontology.yaml", "name: mid\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: deep }\n"),
            ("acme-org/ontology.yaml", "name: acme-org\nversion: 0.1.0\nformat: 5\n"),
            ("acme-org/types/lead.yaml", &lead("The org's lead.")),
            ("top/ontology.yaml", "name: top\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: mid }\n  - { space: acme-org }\n"),
        ],
    );
    let top = sp.0.join("top");
    let w = coded(&diags(&top), "W147");
    assert!(w.iter().any(|m| m.starts_with("entity Lead is in two bases: space deep's (through space mid) is used and space acme-org's is shadowed, because space mid is listed before space acme-org in `uses:`, and a base brings its own bases with it.")), "{:?}", w);
    let d = cli(&top, &["describe", "Lead"]);
    assert_eq!(d["description"], "Deep's lead.", "{}", d);
    assert_eq!(d["comes_from"], "space deep (through space mid; shadows space acme-org)", "{}", d);
}
