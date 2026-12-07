//! The ontology fixes from the 0.3.0 release review, end to end with the real binary:
//!
//! - O1: in the shipped examples a condition for one step sits on that action, so moving a part
//!   away from a suspended supplier, an account away from a rep who left or a parcel off a
//!   suspended carrier is no longer blocked, and qualifying a supplier on probation no longer warns
//!   that it is not approved;
//! - O2: a rule for several steps sits on its entity, a read-only action skips it with its reason,
//!   and `validate` warns when an action borrows another action's rule through `checks` and the
//!   rule reads an input name it has not (W134);
//! - O3: a link's rule on two inputs no effect links runs only when their rows are linked, and
//!   says "treated as linked; the link was not looked up" when nothing here can tell; SP-002 and
//!   SP-003 are back on `on_plan`;
//! - O4: a word with two meanings is one row per meaning on the Words list and in MCP `list`,
//!   each flagged as W117 says it;
//! - O5: `describe` and `constraints_for` of an entity point at the rules on the actions that take it.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-ontreview-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn text_cli(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn example(name: &str) -> PathBuf {
    root().join(name)
}

/// `check` as (verdict, the failing rule ids, the answer).
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (String, Vec<String>, Json) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    let j = cli(dir, &args);
    let failed: Vec<String> = j["results"].as_array().unwrap().iter().filter(|r| r["passed"] == false).map(|r| r["id"].as_str().unwrap().to_string()).collect();
    (j["verdict"].as_str().unwrap().to_string(), failed, j)
}

fn result<'a>(j: &'a Json, id: &str) -> Vec<&'a Json> {
    j["results"].as_array().unwrap().iter().filter(|r| r["id"] == id).collect()
}

fn coded(dir: &Path, code: &str) -> Vec<String> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

// ---------------------------------------------------------------------------
// O1: a condition for one step sits on that action
// ---------------------------------------------------------------------------

#[test]
fn moving_a_part_away_from_a_suspended_supplier_is_not_blocked() {
    // the parquet twin's rows need the `duckdb` feature (tests/README.md)
    let examples: &[&str] = if cfg!(feature = "duckdb") { &["examples/supply-chain", "examples/supply-chain-parquet"] } else { &["examples/supply-chain"] };
    for &ex in examples {
        let d = example(ex);
        // FST-901 comes from V-10501 (Theta Fasteners, suspended) and V-10701: moving it off is the point
        let (v, failed, j) = check(&d, "switch_supplier", &["part=FST-901", "from=V-10501", "to=V-10701"]);
        assert!(!failed.contains(&"SC-043".to_string()) && !failed.contains(&"SC-062".to_string()) && v != "fail", "{}: {}", ex, j);
        let sc043 = result(&j, "SC-043");
        assert_eq!(sc043.len(), 1, "SC-043 reads `to` only: {}", j);
        assert_eq!(sc043[0]["bound_to"], json!(["part", "from", "to"]), "an action's rule sees every input: {}", j);
        // moving a part onto the suspended supplier still blocks, on SC-043
        let (v, failed, j) = check(&d, "switch_supplier", &["part=FST-901", "from=V-10701", "to=V-10501"]);
        assert!(v == "fail" && failed.contains(&"SC-043".to_string()), "{}: {}", ex, j);
        // qualifying a supplier on probation is how it becomes approved: no "Approved status required"
        let (v, failed, j) = check(&d, "qualify_supplier", &["supplier=V-10388"]);
        assert!(result(&j, "SC-062").is_empty(), "{}: {}", ex, j);
        assert_eq!((v.as_str(), failed), ("warn", vec!["SC-044".to_string()]), "{}: the probation supplier's poor delivery still warns: {}", ex, j);
        // a suspended supplier gets no contract and is not qualified, each action's own rule
        let (v, failed, j) = check(&d, "approve_contract", &["contract=CT-5008", "supplier=V-10501"]);
        assert!(v == "fail" && failed.contains(&"CT-005".to_string()) && result(&j, "SC-043").is_empty(), "{}: {}", ex, j);
        let (v, failed, j) = check(&d, "qualify_supplier", &["supplier=V-10501"]);
        assert!(v == "fail" && failed.contains(&"QS-002".to_string()), "{}: {}", ex, j);
    }
}

#[test]
fn reassigning_away_from_a_rep_who_left_and_rerouting_off_a_suspended_carrier_are_not_blocked() {
    let b2b = example("examples/b2b-sales");
    // ACC-2006 is owned by REP-15, who is on leave; REP-20 has left
    let (v, failed, j) = check(&b2b, "reassign_account", &["account=ACC-2006", "from=REP-15", "to=REP-16"]);
    assert!(v != "fail" && !failed.contains(&"RP-002".to_string()), "{}", j);
    let (v, _, j) = check(&b2b, "reassign_account", &["account=ACC-2011", "from=REP-20", "to=REP-21"]);
    assert_eq!(v, "pass", "{}", j);
    let (v, failed, j) = check(&b2b, "reassign_account", &["account=ACC-2011", "from=REP-21", "to=REP-20"]);
    assert!(v == "fail" && failed.contains(&"RP-002".to_string()), "onto a rep who left still blocks: {}", j);
    // CAR-OLD (Metro Courier) is suspended: rerouting off it is often why a parcel is rerouted
    let eco = example("examples/ecommerce");
    let (_, failed, j) = check(&eco, "reroute_shipment", &["shipment=SHP-3013", "from=CAR-OLD", "to=CAR-RGL"]);
    assert!(failed.is_empty(), "{}", j);
    let (v, failed, j) = check(&eco, "reroute_shipment", &["shipment=SHP-3013", "from=CAR-SWF", "to=CAR-OLD"]);
    assert!(v == "fail" && failed.contains(&"SH-006".to_string()), "{}", j);
}

#[test]
fn the_shipped_examples_one_step_rules_sit_on_their_actions() {
    // each rule the placement test found, now on the action it is a condition for
    for (ex, id, on) in [
        ("examples/b2b-sales", "QT-005", "submit_quote"),
        ("examples/b2b-sales", "CW-002", "close_won"),
        ("examples/b2b-sales", "PD-001", "register_partner_deal"),
        ("examples/b2b-sales", "RP-002", "reassign_account"),
        ("examples/ecommerce", "SH-006", "reroute_shipment"),
        ("examples/ecommerce", "SH-007", "reroute_shipment"),
        ("examples/ecommerce", "RT-001", "refund_order"),
        ("examples/ecommerce", "RT-002", "refund_order"),
        ("examples/ecommerce", "RT-003", "refund_order"),
        ("examples/ecommerce", "PM-002", "refund_order"),
        ("examples/ecommerce", "PR-002", "apply_promotion"),
        ("examples/ecommerce", "PR-007", "apply_promotion"),
        ("examples/ecommerce", "WH-001", "restock"),
        ("examples/saas-pricing", "IN-002", "issue_credit"),
        ("examples/saas-pricing", "IN-003", "issue_credit"),
        ("examples/saas-pricing", "IN-005", "issue_credit"),
        ("examples/saas-pricing", "DS-004", "apply_discount"),
        ("examples/supply-chain", "CT-001", "approve_contract"),
        ("examples/supply-chain", "PO-001", "expedite_order"),
        ("examples/supply-chain", "SC-043", "switch_supplier"),
        ("examples/supply-chain", "SC-062", "switch_supplier"),
    ] {
        let d = cli(&example(ex), &["describe", id]);
        assert_eq!(d["applies_to"], on, "{} {}: {}", ex, id, d);
        let by = d["checked_by"].as_array().unwrap();
        assert!(by.len() == 1 && by[0]["action"] == on, "{} {} is checked by its action alone: {}", ex, id, d);
    }
}

// ---------------------------------------------------------------------------
// O2: a rule for several steps sits on its entity; a read-only action skips it
// ---------------------------------------------------------------------------

#[test]
fn a_rule_for_several_steps_is_on_its_entity_and_a_read_skips_it_with_its_reason() {
    for (pack, id) in [("packs/google-ads", "GA-012"), ("packs/meta-ads", "MA-010")] {
        let d = cli(&example(pack), &["describe", id]);
        assert_eq!(d["applies_to"], "Campaign", "{}: {}", pack, d);
        let by = d["checked_by"].as_array().unwrap();
        let runs: Vec<&str> = by.iter().filter(|b| b["skipped"].is_null()).map(|b| b["action"].as_str().unwrap()).collect();
        assert!(runs.contains(&"pause_campaign") && runs.contains(&"change_budget"), "every change runs it: {}", d);
        for b in by.iter().filter(|b| b["skipped"].is_null()) {
            assert_eq!(b["because"], "`campaign` is a Campaign", "found through the input, not borrowed through `checks`: {}", d);
        }
        let skip = by.iter().find(|b| b["action"] == "read_performance").unwrap_or_else(|| panic!("{}: {}", pack, d));
        assert!(skip["skipped"].as_str().unwrap_or("").contains("changes nothing"), "the reason is said: {}", d);
        // the read says so in its answer, and a new change action inherits the rule unlisted
        let a = cli(&example(pack), &["describe", "read_performance"]);
        assert_eq!(a["skips"][0]["id"], id, "{}", a);
    }
    // ecommerce's fraud review is on Order: refund_order runs it because `order` is an Order
    let d = cli(&example("examples/ecommerce"), &["describe", "EC-003"]);
    assert_eq!(d["applies_to"], "Order", "{}", d);
    let runs: Vec<&str> = d["checked_by"].as_array().unwrap().iter().map(|b| b["action"].as_str().unwrap()).collect();
    assert_eq!(runs, vec!["apply_promotion", "cancel_order", "refund_order"], "{}", d);
}

/// Two actions: `pause` owns a rule that reads its input `campaign`; `resize` names it `cmp`.
const BORROW: &[(&str, &str)] = &[
    ("ontology.yaml", "name: ads\nformat: 5\nversion: 0.1.0\n"),
    ("types/campaign.yaml", "entity: Campaign\ndescription: A campaign.\nproperties:\n  campaign_id: { type: string, key: true, description: The id. }\n  frozen: { type: boolean, description: In an experiment. }\n"),
    ("constraints/rules.yaml", "constraints:\n  - { id: AD-001, name: Not while frozen, applies_to: pause, rule: campaign.frozen == false, severity: block, rationale: Experiments. }\n"),
    ("actions/pause.yaml", "action: pause\ndescription: Pause a campaign.\ninputs: { campaign: Campaign }\n"),
    ("actions/resize.yaml", "action: resize\ndescription: Change a campaign's budget.\ninputs: { cmp: Campaign }\nchecks: [AD-001]\n"),
    ("actions/retarget.yaml", "action: retarget\ndescription: Change who a campaign reaches.\ninputs: { campaign: Campaign }\nchecks: [AD-001]\n"),
];

#[test]
fn borrowing_another_actions_rule_that_reads_a_name_this_action_has_not_is_warned_about() {
    let sp = Space::new("borrow", BORROW);
    let w = coded(&sp.0, "W134");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("`resize` borrows AD-001") && w[0].contains("`pause`") && w[0].contains("`campaign`") && w[0].contains("on the entity"), "{}", w[0]);
    // retarget names its input `campaign` too, so the borrowed rule reads: no warning for it
    assert!(!w.iter().any(|m| m.contains("retarget")), "{:?}", w);
    // on the entity, every action that takes a Campaign runs it, whatever it calls the input
    sp.write("constraints/rules.yaml", "constraints:\n  - { id: AD-001, name: Not while frozen, applies_to: Campaign, rule: frozen == false, severity: block, rationale: Experiments. }\n");
    sp.write("actions/resize.yaml", "action: resize\ndescription: Change a campaign's budget.\ninputs: { cmp: Campaign }\n");
    sp.write("actions/retarget.yaml", "action: retarget\ndescription: Change who a campaign reaches.\ninputs: { campaign: Campaign }\n");
    assert!(coded(&sp.0, "W134").is_empty());
    let d = cli(&sp.0, &["describe", "AD-001"]);
    assert_eq!(d["checked_by"].as_array().unwrap().len(), 3, "{}", d);
}

// ---------------------------------------------------------------------------
// O3: a link's rule on two inputs runs only when their rows are linked
// ---------------------------------------------------------------------------

#[test]
fn a_links_rule_on_two_inputs_runs_only_when_their_rows_are_linked() {
    let saas = example("examples/saas-pricing");
    // SUB-3001 is on PLAN-STARTER: given PLAN-ENT, the on_plan rules are about another pair
    let (_, failed, j) = check(&saas, "add_seats", &["subscription=SUB-3001", "plan=PLAN-ENT", "account=ACC-1001"]);
    for id in ["SP-001", "SP-002", "SP-003"] {
        assert!(result(&j, id).is_empty(), "{} does not apply: {}", id, j);
        let note = j["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap_or("")).find(|n| n.starts_with(id)).unwrap_or_else(|| panic!("{}: {}", id, j)).to_string();
        assert!(note.contains("are not linked (SUB-3001's plan_id is PLAN-STARTER)") && note.contains("does not apply here"), "{}", note);
    }
    assert!(!failed.contains(&"SP-003".to_string()), "6 seats are under Enterprise's 25, but that is not SUB-3001's plan: {}", j);
    // its own plan: they run, and nothing says "not looked up"
    let (v, _, j) = check(&saas, "add_seats", &["subscription=SUB-3001", "plan=PLAN-STARTER", "account=ACC-1001"]);
    assert_eq!(v, "pass", "{}", j);
    for id in ["SP-001", "SP-002", "SP-003"] {
        let r = result(&j, id);
        assert!(r.len() == 1 && r[0]["note"].is_null(), "{}: {}", id, j);
    }
    // a row passed inline that does not say its plan: the rule runs, treated as linked, and says so
    let (_, _, j) = check(&saas, "add_seats", &[r#"subscription={"subscription_id":"SUB-9","seats":5,"status":"active","billing_period":"monthly"}"#, "plan=PLAN-ENT", "account=ACC-1001"]);
    let r = result(&j, "SP-003");
    assert!(r.len() == 1 && r[0]["passed"] == false, "{}", j);
    assert_eq!(r[0]["note"], "treated as linked; the link was not looked up", "{}", j);
    let out = text_cli(&saas, &["check", "add_seats", r#"subscription={"subscription_id":"SUB-9","seats":5,"status":"active","billing_period":"monthly"}"#, "plan=PLAN-ENT", "account=ACC-1001"]);
    assert!(out.contains("note: treated as linked; the link was not looked up"), "{}", out);
}

#[test]
fn sp_002_and_sp_003_are_back_on_the_link_and_still_guard_a_plan_change() {
    let saas = example("examples/saas-pricing");
    for id in ["SP-002", "SP-003"] {
        assert_eq!(cli(&saas, &["describe", id])["applies_to"], "on_plan");
    }
    // SUB-3001 has 6 seats; Free caps at 3: the link upgrade_plan makes is checked with `to`
    let (v, failed, j) = check(&saas, "upgrade_plan", &["subscription=SUB-3001", "from=PLAN-STARTER", "to=PLAN-FREE"]);
    assert!(v == "fail" && failed.contains(&"SP-002".to_string()), "{}", j);
    assert_eq!(result(&j, "SP-002")[0]["bound_to"], json!(["subscription", "to"]), "{}", j);
    // and Enterprise's 25-seat minimum
    let (_, failed, j) = check(&saas, "upgrade_plan", &["subscription=SUB-3001", "from=PLAN-STARTER", "to=PLAN-ENT"]);
    assert!(failed.contains(&"SP-003".to_string()), "{}", j);
}

/// A link with its own table: Supplier supplies Part, read from supplier_parts.csv; an action that
/// takes both ends and makes no link.
const SOURCED: &[(&str, &str)] = &[
    ("ontology.yaml", "name: sourcing\nformat: 5\nversion: 0.1.0\n"),
    ("sources/erp.yaml", "connection: erp\nkind: csv\npath: data\ndescription: ERP extracts.\n"),
    ("data/suppliers.csv", "supplier_id,tier\nV1,1\nV2,3\n"),
    ("data/parts.csv", "part_id,critical\nP1,true\nP2,false\n"),
    ("data/supplier_parts.csv", "supplier_id,part_id\nV1,P1\nV2,P2\n"),
    ("types/supplier.yaml", "entity: Supplier\ndescription: A supplier.\nproperties:\n  supplier_id: { type: string, key: true, description: The id. }\n  tier: { type: integer, description: 1 is strategic. }\nsource: { connection: erp, table: suppliers, key: supplier_id }\n"),
    ("types/part.yaml", "entity: Part\ndescription: A part.\nproperties:\n  part_id: { type: string, key: true, description: The id. }\n  critical: { type: boolean, description: Safety critical. }\nsource: { connection: erp, table: parts, key: part_id }\n"),
    ("relationships/supplies.yaml", "relationship: supplies\nfrom: Supplier\nto: Part\ncardinality: many-to-many\ndescription: The supplier is a source for the part.\nsource: { connection: erp, table: supplier_parts, from_key: supplier_id, to_key: part_id }\n"),
    ("constraints/rules.yaml", "constraints:\n  - { id: SP-1, name: Critical parts from tier 1, applies_to: supplies, rule: part.critical == false || supplier.tier == 1, severity: block, rationale: Safety. }\n"),
    ("actions/audit.yaml", "action: audit\ndescription: Audit a supplier for one part.\ninputs: { supplier: Supplier, part: Part }\n"),
];

#[test]
fn a_link_with_its_own_table_is_looked_up_in_it() {
    let sp = Space::new("sourced", SOURCED);
    // V2 does not supply P1: the rule is about the pair supplier_parts has, so it does not apply
    let (v, _, j) = check(&sp.0, "audit", &["supplier=V2", "part=P1"]);
    assert_eq!(v, "pass", "{}", j);
    assert!(result(&j, "SP-1").is_empty(), "{}", j);
    assert!(j["notes"].to_string().contains("no row of `supplier_parts` has V2 and P1"), "{}", j);
    // V1 supplies P1: it runs; V2 supplies P2: it runs
    for (s, p) in [("V1", "P1"), ("V2", "P2")] {
        let (v, _, j) = check(&sp.0, "audit", &[&format!("supplier={}", s), &format!("part={}", p)]);
        let r = result(&j, "SP-1");
        assert!(v == "pass" && r.len() == 1 && r[0]["note"].is_null(), "{}", j);
    }
    // the link's table is not read here: treated as linked, and said
    sp.write("sources/erp.yaml", "connection: erp\nkind: csv\npath: data\ndescription: ERP extracts.\n");
    sp.write("relationships/supplies.yaml", "relationship: supplies\nfrom: Supplier\nto: Part\ncardinality: many-to-many\ndescription: The supplier is a source for the part.\nsource: { connection: erp, table: no_such_table, from_key: supplier_id, to_key: part_id }\n");
    let (v, failed, j) = check(&sp.0, "audit", &["supplier=V2", "part=P1"]);
    assert!(v == "fail" && failed == vec!["SP-1".to_string()], "{}", j);
    assert_eq!(result(&j, "SP-1")[0]["note"], "treated as linked; the link was not looked up", "{}", j);
}

// ---------------------------------------------------------------------------
// O4: a word with two meanings is a row per meaning, flagged
// ---------------------------------------------------------------------------

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--no-examples", "--no-auth", "--host", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> Json {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept-Encoding: identity\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\nX-Lorefile: write\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
    let mut body = raw.get(at + 4..).unwrap_or(&[]).to_vec();
    if head.contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (Vec::new(), &body[..]);
        while let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < nl + 2 + n {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
            rest = &rest[(nl + 2 + n + 2).min(rest.len())..];
        }
        body = out;
    }
    serde_json::from_slice(&body).unwrap_or(Json::Null)
}

const WORDS: &[(&str, &str)] = &[
    ("ontology.yaml", "name: shop\nformat: 5\nversion: 0.1.0\n"),
    ("types/order.yaml", "entity: Order\ndescription: A checkout.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n"),
    ("types/cart.yaml", "entity: Cart\ndescription: What a shopper is still choosing.\nproperties:\n  cart_id: { type: string, key: true, description: The id. }\n"),
    ("glossary.yaml", "terms:\n  - { term: basket, means: Order, description: The storefront's word for an unpaid order. }\n  - { term: basket, means: Cart, description: The app's word for the cart. }\n  - { term: checkout, means: Order, description: An order. }\n"),
];

#[test]
fn a_word_with_two_meanings_is_a_row_per_meaning_and_flagged_on_the_page_and_over_mcp() {
    let sp = Space::new("words", WORDS);
    assert_eq!(coded(&sp.0, "W117").len(), 1, "the compiler says it once");
    // asked by the word, `describe` gives the first meaning and says there is another
    let d = cli(&sp.0, &["describe", "basket"]);
    assert_eq!((d["name"].as_str(), d["word"]["also_means"].clone()), (Some("Order"), json!(["Cart"])), "{}", d);
    assert!(d["word"]["two_meanings"].as_str().unwrap_or("").contains("means both Order and Cart"), "{}", d);
    let port = 7966;
    let _s = serve(&sp.0, port);
    let l = http(port, "GET", "/api/list?kind=word", None);
    let rows = l["rows"].as_array().unwrap_or_else(|| panic!("{}", l));
    assert_eq!(l["total"], 3, "{}", l);
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["basket=Order", "basket=Cart", "checkout"], "{}", l);
    let means: Vec<&str> = rows.iter().map(|r| r["means"].as_str().unwrap()).collect();
    assert_eq!(means, vec!["Order", "Cart", "Order"], "each meaning its own row, never the first twice: {}", l);
    assert_eq!(rows[0]["also_means"], json!(["Cart"]), "{}", l);
    assert_eq!(rows[1]["also_means"], json!(["Order"]), "{}", l);
    assert!(rows[0]["two_meanings"].as_str().unwrap_or("").contains("\"basket\" means both Order and Cart") && rows[0]["two_meanings"].as_str().unwrap().contains("W117"), "{}", l);
    assert!(rows[2]["two_meanings"].is_null() && rows[2]["also_means"].is_null(), "{}", l);
    // narrowed to the entity it means: one row, its own meaning
    let l = http(port, "GET", "/api/list?kind=word&about=Cart", None);
    assert_eq!(l["rows"].as_array().map(|r| r.iter().map(|x| x["means"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()), Some(vec!["Cart".to_string()]), "{}", l);
    // a search hit names the word: it finds the row
    let l = http(port, "GET", "/api/list?kind=word&count=1&at=basket", None);
    assert_eq!(l["at"], 0, "{}", l);
    // MCP `list` gives the same rows, each flagged
    let r = http(port, "POST", "/api/tool", Some(&json!({ "name": "list", "arguments": { "kind": "word" } })));
    let text = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(lines.len(), 3, "{}", text);
    assert!(lines[0].starts_with("- \"basket\" means Order") && lines[0].contains("TWO MEANINGS: also Cart (W117)"), "{}", text);
    assert!(lines[1].starts_with("- \"basket\" means Cart") && lines[1].contains("TWO MEANINGS: also Order (W117)"), "{}", text);
    assert!(!lines[2].contains("TWO MEANINGS"), "{}", text);
}

// ---------------------------------------------------------------------------
// O5: an entity points at the rules on the actions that take it
// ---------------------------------------------------------------------------

#[test]
fn describe_and_constraints_for_of_an_entity_point_at_the_rules_on_its_actions() {
    let eco = example("examples/ecommerce");
    let d = cli(&eco, &["describe", "Order"]);
    let on: Vec<(String, Vec<String>)> = d["on_actions"].as_array().unwrap_or_else(|| panic!("{}", d)).iter().map(|x| (x["action"].as_str().unwrap().to_string(), x["rules"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect())).collect();
    assert_eq!(
        on,
        vec![("apply_promotion".to_string(), vec!["PR-006".to_string()]), ("cancel_order".to_string(), vec!["EC-001".to_string()]), ("refund_order".to_string(), vec!["EC-004".to_string(), "PM-001".to_string(), "RT-004".to_string(), "RT-005".to_string()])],
        "{}",
        d
    );
    let words = d["on_actions_words"].as_str().unwrap();
    assert!(words.starts_with("6 more on actions that take an Order: apply_promotion (PR-006), cancel_order (EC-001), refund_order (EC-004, PM-001, RT-004, RT-005).") && words.contains("constraints_for(\"apply_promotion\")"), "{}", words);
    // a rule on an action that does not read the input is not pointed at: Return's are RT-001..RT-004
    // only (RT-005, 0.4.1, reads the order and the customer, not the return)
    let d = cli(&eco, &["describe", "Return"]);
    assert_eq!(d["on_actions"], json!([{ "action": "refund_order", "rules": ["RT-001", "RT-002", "RT-003", "RT-004"] }]), "{}", d);
    // the markdown and the CLI's rules say it too
    assert!(text_cli(&eco, &["describe", "Order"]).contains("6 more on actions that take an Order"));
    assert!(text_cli(&eco, &["rules", "Order"]).contains("6 more on actions that take an Order"));
    // MCP constraints_for of the entity carries it; of an action it does not
    let port = 7967;
    let _s = serve(&eco, port);
    let r = http(port, "POST", "/api/tool", Some(&json!({ "name": "constraints_for", "arguments": { "name": "Order" } })));
    let j: Json = serde_json::from_str(r["content"][0]["text"].as_str().unwrap_or("{}")).unwrap_or(Json::Null);
    assert!(j["on_actions"].as_str().unwrap_or("").starts_with("6 more on actions that take an Order"), "{}", r);
    let r = http(port, "POST", "/api/tool", Some(&json!({ "name": "constraints_for", "arguments": { "name": "cancel_order" } })));
    let j: Json = serde_json::from_str(r["content"][0]["text"].as_str().unwrap_or("{}")).unwrap_or(Json::Null);
    assert!(j["on_actions"].is_null() && j["count"].as_u64().unwrap_or(0) > 0, "{}", r);
    let r = http(port, "POST", "/api/tool", Some(&json!({ "name": "describe", "arguments": { "name": "Order" } })));
    assert!(r["content"][0]["text"].as_str().unwrap_or("").contains("\"on_actions_words\""), "{}", r);
}
