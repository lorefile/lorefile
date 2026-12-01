//! Lorefile 0.4.0, end to end with the real binary: what a check decides about links (B1), what a
//! row that leaves a field out reads (B2), and the format-4 additions. Every space here is a
//! made-up business written for the test.

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
    let conn = format!("type: Connector\ndescription: A data connector.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  workspace_id: {{ type: string, description: The workspace's id. }}\n{}", link);
    let format = if via.is_some() { "format: 4\n" } else { "" };
    let sp = Space::new(
        "b1",
        &[
            ("ontology.yaml", &format!("name: connectors\nversion: 0.1.0\n{}", format)),
            ("types/workspace.yaml", "type: Workspace\ndescription: A customer's workspace.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  locked: { type: boolean, description: Locked by support. }\n"),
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
    sp.write("ontology.yaml", "name: connectors\nversion: 0.1.0\n");
    let w = coded(&diags(&sp.0), "W118");
    assert!(w.iter().any(|m| m.contains("format: 4") && m.contains("via:")), "{:?}", w);
}

// ---------------- B2: a field a row leaves out reads as null ----------------

fn orders() -> Space {
    Space::new(
        "b2",
        &[
            ("ontology.yaml", "name: shop\nversion: 0.1.0\n"),
            (
                "types/order.yaml",
                "type: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  status: { type: string, description: Paid or not. }\n  manual_hold: { type: boolean, description: Added later by the fraud team. }\ninstances:\n  - { order_id: O-1, status: paid }\n  - { order_id: O-2, status: paid, manual_hold: true }\n",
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
            ("ontology.yaml", "name: rough\nversion: 0.1.0\n"),
            ("sources/shop.yaml", "connection: shop\nkind: bigquery\ndescription: The warehouse.\n"),
            ("sources/later.yaml", "connection: later\nkind: todo\ndescription: Not chosen yet.\n"),
            ("sources/odd.yaml", "connection: odd\nkind: carrier_pigeon\ndescription: An unusual system.\n"),
            ("types/plan.yaml", "type: Plan\ndescription: A price plan.\nproperties:\n  plan_id: { type: string, key: true, description: The id. }\n  package: { type: string, description: The bundle. }\nsource: { connection: shop, table: plans, key: plan_id }\n"),
            ("logic/metrics.yaml", "metrics:\n  - metric: revenue\n    description: Paid orders.\n    owner: Finance team\n    source: { connection: shop, table: orders, measure: sum(total) }\nfunctions:\n  - function: update_stage\n    description: Move a deal.\n    runs: { kind: mcp, server: shop, tool: TODO_update_stage }\n"),
            ("glossary/sales.yaml", "terms:\n  - { term: Order Form, means: Plan, description: What sales sends. }\n  - { term: takings, means: revenue, description: Money in. }\n"),
            ("glossary/billing.yaml", "terms:\n  - { term: Order Form, means: revenue, description: What billing reads. }\n"),
            ("constraints/plans.yaml", "constraints:\n  - { id: PL-001, name: Plan bundles are named, applies_to: Plan, rule: self.package != \"\", severity: warn }\n  - { id: PL-002, name: Not stale, applies_to: Plan, rule: now() > timestamp(\"2020-01-01T00:00:00Z\"), severity: warn }\n"),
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
    assert!(w.iter().any(|m| m.contains("PL-002") && m.contains("now()")), "{:?}", w);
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
