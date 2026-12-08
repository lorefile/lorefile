//! `extra:` (format freeze spec F3; format 5 spec, build step 7): plain values about a definition
//! that no check reads. Kept, shown by `describe`, written by `set_extra`, carried by both exports,
//! and never searched or summarised. E038 for what it can't hold, W155 for a key spelled like a
//! real one. Every space here is made up.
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
        let dir = std::env::temp_dir().join(format!("lorefile-extra-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn mcp(dir: &Path, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut child = bin().args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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

const MANIFEST: &str = "name: shop\nformat: 5\nextra: { colour: teal }\n";
const SOURCE: &str = "connection: wh\nkind: bigquery\ndescription: The warehouse.\nextra: { team: data }\n";
const ORDER: &str = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number, description: What was paid., extra: { erp_field: NETWR } }\nextra:\n  icon: cart\n  erp_table: VBAK\n";
const RULES: &str = "constraints:\n  - id: OR-001\n    name: An amount is never below zero\n    applies_to: Order\n    rule: amount >= 0\n    severity: block\n    owner: Finance\n    extra: { ticket: FIN-12 }\n";
const ACTIONS: &str = "actions:\n  - action: refund_order\n    description: Refund an order.\n    inputs: { order: Order }\n    extra: { button: Refund }\n";
const METRICS: &str = "metrics:\n  - metric: revenue\n    description: Money in.\n    owner: Finance\n    basis: transactional\n    source: { connection: wh, table: orders, measure: sum(amount) }\n    extra: { dashboard: finance-1 }\n    decided: [{ id: D-1, by: Finance, at: 2026-11-20, statement: Revenue counts paid orders., status: decided, source: { kind: meeting, ref: fin-weekly } }]\n";
const WORDS: &str = "terms:\n  - term: purchase\n    means: Order\n    extra: { spoken_by: support }\n";

fn shop(tag: &str) -> Space {
    Space::new(tag, &[("ontology.yaml", MANIFEST), ("sources/wh.yaml", SOURCE), ("types/order.yaml", ORDER), ("constraints/orders.yaml", RULES), ("actions/refunds.yaml", ACTIONS), ("logic/metrics.yaml", METRICS), ("glossary.yaml", WORDS)])
}

#[test]
fn extra_on_each_kind_loads_and_describe_returns_it() {
    let sp = shop("load");
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W155").is_empty(), "{:?}", ds);
    let order = cli(&sp.0, &["describe", "Order"]);
    assert_eq!(order["extra"], json!({ "icon": "cart", "erp_table": "VBAK" }), "{}", order);
    let amount = order["properties"].as_array().unwrap().iter().find(|p| p["name"] == "amount").unwrap();
    assert_eq!(amount["extra"], json!({ "erp_field": "NETWR" }));
    for (name, want) in [("OR-001", json!({ "ticket": "FIN-12" })), ("refund_order", json!({ "button": "Refund" })), ("revenue", json!({ "dashboard": "finance-1" })), ("wh", json!({ "team": "data" }))] {
        assert_eq!(cli(&sp.0, &["describe", name])["extra"], want, "{}", name);
    }
    // summary and search say nothing of it
    let r = mcp(&sp.0, &[("summary", json!({})), ("search", json!({ "query": "VBAK" })), ("search", json!({ "query": "cart" }))]);
    assert!(!text(&r[0]).contains("VBAK") && !text(&r[0]).contains("cart"), "{}", text(&r[0]));
    assert!(!text(&r[1]).contains("Order") && !text(&r[2]).contains("Order"), "{}\n{}", text(&r[1]), text(&r[2]));
}

#[test]
fn what_extra_cant_hold_is_e038_and_a_real_key_spelled_there_is_w155() {
    let long = "x".repeat(2100);
    let keys: String = (1..=21).map(|i| format!("k{}: {}\n  ", i, i)).collect();
    let cases = [
        ("extra:\n  layout: { rows: 2 }\n", "holds a map under `layout`"),
        (&*format!("extra:\n  {}", keys), "21"),
        (&*format!("extra:\n  note: {}\n", long), "2,000"),
    ];
    for (extra, says) in cases {
        let entity = format!("entity: Order\ndescription: One order.\nproperties:\n  order_id: {{ type: string, key: true }}\n{}", extra);
        let sp = Space::new("e038", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", &entity)]);
        let e = coded(&diags(&sp.0), "E038");
        assert_eq!(e.len(), 1, "{}: {:?}", says, e);
        assert!(e[0].contains("entity Order") && e[0].contains(says), "{}: {:?}", says, e);
    }
    let sp = Space::new(
        "w155",
        &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER.split("extra:\n  icon").next().unwrap()), ("constraints/orders.yaml", "constraints:\n  - id: OR-004\n    name: A note\n    applies_to: Order\n    rule: amount >= 0\n    extra: { severity: block }\n")],
    );
    let w = coded(&diags(&sp.0), "W155");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("`extra.severity` on guardrail OR-004 is not read by any check") && w[0].contains("write `severity:` beside `rule:`"), "{:?}", w);
}

#[test]
fn a_rule_cannot_reach_extra() {
    let rules = "constraints:\n  - id: OR-009\n    name: Reads extra\n    applies_to: Order\n    rule: order.extra.icon == \"cart\"\n    severity: block\n";
    let sp = Space::new("rule", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("constraints/orders.yaml", rules), ("actions/refunds.yaml", ACTIONS)]);
    let ds = diags(&sp.0);
    assert!(ds.iter().any(|d| d["message"].as_str().unwrap_or("").contains("extra") && d["code"] != "E038"), "the usual unknown-field warning: {:?}", ds);
    // the check never reads it: the rule can't pass on what extra says
    let j = cli(&sp.0, &["check", "refund_order", r#"order={"order_id":"o1","amount":3}"#]);
    assert_ne!(j["verdict"], "pass", "{}", j);
}

#[test]
fn every_op_on_a_definition_keeps_its_extra_byte_for_byte() {
    let sp = shop("keep");
    // each definition's `extra:` as describe returns it (keys, values and their order)...
    let names = ["Order", "OR-001", "refund_order", "revenue", "wh", "purchase"];
    let extras = |dir: &Path| -> Vec<Json> {
        let mut v: Vec<Json> = names.iter().map(|n| cli(dir, &["describe", n])["extra"].clone()).collect();
        v.push(cli(dir, &["describe", "Order"])["properties"].as_array().unwrap().iter().find(|p| p["name"] == "amount").unwrap()["extra"].clone());
        v
    };
    let was_extra = extras(&sp.0);
    // ...and every `extra:` line of the files, except the field whose one flow line an op rewrites
    let before = |rel: &str| sp.read(rel).lines().filter(|l| (l.contains("extra") || l.contains("icon:") || l.contains("erp_table:")) && !l.contains("amount:")).map(String::from).collect::<Vec<_>>();
    let files = ["types/order.yaml", "constraints/orders.yaml", "actions/refunds.yaml", "logic/metrics.yaml", "glossary.yaml", "sources/wh.yaml"];
    let was: Vec<Vec<String>> = files.iter().map(|f| before(f)).collect();
    let ops = [
        json!({ "op": "set_type_description", "type": "Order", "text": "One order from the shop." }),
        json!({ "op": "set_property_description", "type": "Order", "property": "amount", "text": "What the customer paid." }),
        json!({ "op": "add_property", "type": "Order", "property": "currency", "datatype": "string" }),
        json!({ "op": "set_owner", "kind": "entity", "name": "Order", "owner": "Sales ops" }),
        json!({ "op": "set_owner", "kind": "guardrail", "name": "OR-001", "owner": "Finance ops" }),
        json!({ "op": "set_owner", "kind": "metric", "name": "revenue", "owner": "Finance ops" }),
        json!({ "op": "set_approval", "action": "refund_order", "requires_approval_from": "Store manager" }),
        json!({ "op": "set_source_info", "connection": "wh", "owner": "Data team" }),
        json!({ "op": "add_decision", "kind": "word", "name": "purchase", "decided": { "by": "Support", "at": "2026-11-21", "statement": "Support says purchase for an order.", "status": "decided", "source": { "kind": "meeting", "ref": "sup-1" } } }),
        json!({ "op": "set_retired", "kind": "action", "name": "refund_order", "since": "2026-11-30" }),
    ];
    let calls: Vec<(&str, Json)> = ops.iter().map(|o| ("propose_patch", o.clone())).collect();
    let replies = mcp(&sp.0, &calls);
    for (o, r) in ops.iter().zip(&replies) {
        assert!(!r["result"]["isError"].as_bool().unwrap_or(false), "{}: {}", o, text(r));
    }
    for (f, w) in files.iter().zip(&was) {
        // the field rewritten from one flow line writes its extra in block style: two lines more
        let now: Vec<String> = before(f).into_iter().filter(|l| l.trim() != "extra:" || !w.is_empty() || f != &"types/order.yaml").collect();
        assert!(w.iter().all(|l| now.contains(l)), "{} lost or changed its extra:\n{}", f, sp.read(f));
    }
    assert_eq!(extras(&sp.0), was_extra, "every extra is kept exactly");
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
}

#[test]
fn set_extra_writes_and_takes_out_a_key_and_a_decisions_extra_is_our_words() {
    let sp = shop("set");
    let r = mcp(
        &sp.0,
        &[
            ("propose_patch", json!({ "op": "set_extra", "kind": "entity", "name": "Order", "key": "colour", "value": "blue" })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "entity", "name": "Order", "key": "icon", "value": "" })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "action", "name": "refund_order", "key": "shortcuts", "value": ["r", "R"] })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "space", "name": "shop", "key": "logo", "value": "shop.svg" })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "decision", "name": "D-1", "key": "minutes", "value": "fin-weekly 20 Nov" })),
        ],
    );
    for x in &r {
        assert!(!x["result"]["isError"].as_bool().unwrap_or(false), "{}", text(x));
    }
    let order = cli(&sp.0, &["describe", "Order"]);
    assert_eq!(order["extra"], json!({ "erp_table": "VBAK", "colour": "blue" }), "{}", order);
    assert_eq!(cli(&sp.0, &["describe", "refund_order"])["extra"], json!({ "button": "Refund", "shortcuts": ["r", "R"] }));
    assert!(sp.read("ontology.yaml").contains("logo: shop.svg"), "{}", sp.read("ontology.yaml"));
    assert!(sp.read("logic/metrics.yaml").contains("minutes: fin-weekly 20 Nov"), "{}", sp.read("logic/metrics.yaml"));
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
    // a pasted mail header, a nested map
    let r = mcp(
        &sp.0,
        &[
            ("propose_patch", json!({ "op": "set_extra", "kind": "decision", "name": "D-1", "key": "thread", "value": "From: Priya Subject: revenue" })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "entity", "name": "Order", "key": "layout", "value": { "rows": 2 } })),
        ],
    );
    assert!(text(&r[0]).contains("looks copied from a message"), "{}", text(&r[0]));
    assert!(text(&r[1]).contains("holds a map under `layout`"), "{}", text(&r[1]));
    assert!(!sp.read("logic/metrics.yaml").contains("thread:"));
}

#[test]
fn lorefiles_own_decision_facts_are_refused_to_an_agent_by_name_and_w155_stays_quiet() {
    // #67: `accepted_on`, `confirmed_in` and `reported_by` under a decision's `extra:` are Lorefile's,
    // and (0.4.4 review) `confirmed_by` and `approved_by`
    let sp = shop("owned");
    let r = mcp(
        &sp.0,
        &[
            ("propose_patch", json!({ "op": "set_extra", "kind": "decision", "name": "D-1", "key": "accepted_on", "value": "2026-12-07" })),
            ("propose_patch", json!({ "op": "add_decision", "kind": "metric", "name": "revenue", "decided": { "by": "Finance", "at": "2026-12-01", "statement": "Refunds come off revenue.", "extra": { "confirmed_in": "page" } } })),
            ("propose_patch", json!({ "ops": [{ "op": "set_type_description", "type": "Order", "text": "One order, paid.", "decided": [{ "by": "Finance", "at": "2026-12-01", "statement": "Orders are paid ones.", "extra": { "reported_by": "person" } }] }] })),
            ("propose_change", json!({ "file": "logic/metrics.yaml", "content": METRICS.replace("source: { kind: meeting, ref: fin-weekly } }]", "source: { kind: meeting, ref: fin-weekly }, extra: { confirmed_in: page } }]") })),
            // who said yes and who approved it (0.4.4 review, S2 and S5): Lorefile's too
            ("propose_patch", json!({ "op": "set_extra", "kind": "decision", "name": "D-1", "key": "confirmed_by", "value": "Sam" })),
            ("propose_patch", json!({ "op": "add_decision", "kind": "metric", "name": "revenue", "decided": { "by": "Finance", "at": "2026-12-01", "statement": "Refunds come off revenue.", "extra": { "approved_by": ["Sam", "Priya"] } } })),
            // a key of the agent's own on a decision, and one of these names on another kind, are fine
            ("propose_patch", json!({ "op": "set_extra", "kind": "decision", "name": "D-1", "key": "minutes", "value": "fin-weekly" })),
            ("propose_patch", json!({ "op": "set_extra", "kind": "entity", "name": "Order", "key": "reported_by", "value": "ops" })),
        ],
    );
    for (i, key) in [(0, "accepted_on"), (1, "confirmed_in"), (2, "reported_by"), (3, "confirmed_in"), (4, "confirmed_by"), (5, "approved_by")] {
        assert_eq!(r[i]["result"]["isError"], true, "{}: {}", key, text(&r[i]));
        assert!(text(&r[i]).contains(&format!("`extra.{}` on a decision is Lorefile's own", key)), "{}: {}", key, text(&r[i]));
    }
    assert!(!sp.read("logic/metrics.yaml").contains("accepted_on") && !sp.read("logic/metrics.yaml").contains("confirmed_in"), "{}", sp.read("logic/metrics.yaml"));
    for x in &r[6..] {
        assert!(!x["result"]["isError"].as_bool().unwrap_or(false), "{}", text(x));
    }
    // written by hand (or by Lorefile): no W155, no error, and describe and list say them in words
    let decided = "    decided: [{ id: D-1, by: Finance, at: 2026-11-20, statement: Revenue counts paid orders., status: decided, source: { kind: run, ref: \"month end#4\" }, extra: { accepted_on: 2026-11-21, approved_by: [Sam, Priya], confirmed_by: Sam, confirmed_in: chat, reported_by: agent } }]\n";
    let metrics = METRICS.lines().filter(|l| !l.trim_start().starts_with("decided:")).map(|l| format!("{}\n", l)).collect::<String>() + decided;
    let sp = Space::new("owned-quiet", &[("ontology.yaml", MANIFEST), ("sources/wh.yaml", SOURCE), ("types/order.yaml", ORDER), ("logic/metrics.yaml", &metrics)]);
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W155").is_empty(), "{:?}", ds);
    let rev = cli(&sp.0, &["describe", "revenue"]);
    assert_eq!(rev["decided"][0]["statement"], "Revenue counts paid orders.", "{}", rev);
    assert_eq!(rev["decided"][0]["words"], "Reported by an agent · confirmed in the chat by Sam, the agent says · run 20 Nov. Accepted by Finance, 21 Nov · approved by Sam and Priya.", "{}", rev);
    let r = mcp(&sp.0, &[("list", json!({ "kind": "decision" }))]);
    assert!(text(&r[0]).contains("- decided · metric revenue · Finance, 2026-11-20 (run month end#4 · reported by an agent · confirmed in the chat by Sam, the agent says · accepted 2026-11-21 · approved by Sam and Priya): Revenue counts paid orders."), "{}", text(&r[0]));
}

#[test]
fn ossie_and_turtle_round_trips_bring_extra_back() {
    let sp = shop("trip");
    let want = |dir: &Path| -> Vec<Json> { ["Order", "OR-001", "refund_order", "revenue", "wh"].iter().map(|n| cli(dir, &["describe", n])["extra"].clone()).collect() };
    let before = want(&sp.0);
    // Ossie
    let exp = sp.0.join("exp");
    assert!(bin().args(["export", "--ossie", "--no-examples", "--dir"]).arg(&sp.0).arg("--out").arg(&exp).status().unwrap().success());
    let found: Vec<PathBuf> = fs::read_dir(&exp).unwrap().map(|e| e.unwrap().path()).collect();
    let pick = |suffix: &str| found.iter().find(|p| p.to_string_lossy().ends_with(suffix)).cloned().unwrap();
    let imp = sp.0.join("from-ossie");
    let out = bin().arg("import").arg("--from-ossie").arg(pick(".semantic_model.yaml")).arg("--ontology").arg(pick(".ontology.yaml")).arg("--mapping").arg(pick(".mapping.yaml")).arg("--into").arg(&imp).arg("--no-examples").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(want(&imp), before);
    // Turtle, which needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        let ttl = sp.0.join("shop.ttl");
        let out = bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(&sp.0).arg("--out").arg(&ttl).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let imp = sp.0.join("from-ttl");
        let out = bin().arg("import").arg("--from-rdf").arg(&ttl).arg("--into").arg(&imp).arg("--no-examples").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(want(&imp), before);
        let amount = cli(&imp, &["describe", "Order"])["properties"].as_array().unwrap().iter().find(|p| p["name"] == "amount").cloned().unwrap();
        assert_eq!(amount["extra"], json!({ "erp_field": "NETWR" }));
    }
}

#[test]
fn every_pinned_verdict_is_the_same_with_extra_on_every_definition() {
    let src = root().join("tests/fixtures/verdicts/spaces/orders");
    let pins: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(root().join("tests/fixtures/verdicts/orders.yaml")).unwrap()).unwrap();
    let copy = std::env::temp_dir().join(format!("lorefile-extra-pins-{}", std::process::id()));
    let _ = fs::remove_dir_all(&copy);
    // every definition of the copy gets `extra: { note: … }`
    for e in walk(&src) {
        let rel = e.strip_prefix(&src).unwrap();
        let to = copy.join(rel);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        let text = fs::read_to_string(&e).unwrap_or_default();
        if e.extension().and_then(|x| x.to_str()) != Some("yaml") || rel.to_string_lossy() == "trust.yaml" {
            fs::copy(&e, &to).unwrap();
            continue;
        }
        let mut v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        add_extra(&mut v);
        fs::write(&to, serde_yaml::to_string(&v).unwrap()).unwrap();
    }
    let now = pins["now"].as_str().unwrap();
    for c in pins["checks"].as_sequence().unwrap() {
        let inputs: Vec<String> = c["inputs"].as_sequence().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
        let run = |dir: &Path| -> Json {
            let out = bin().env("LOREFILE_NOW", now).args(["--json", "check", c["action"].as_str().unwrap()]).args(&inputs).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
            serde_json::from_slice(&out.stdout).unwrap()
        };
        let (a, b) = (run(&src), run(&copy));
        assert_eq!(a["verdict"], b["verdict"], "{}", c["pin"].as_str().unwrap());
        assert_eq!(a["results"], b["results"], "{}", c["pin"].as_str().unwrap());
    }
    let _ = fs::remove_dir_all(&copy);
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if e.file_name() != ".lorefile" {
                out.extend(walk(&p));
            }
        } else {
            out.push(p);
        }
    }
    out
}

/// `extra: { note: test }` on the file's definitions: a single one at the top, or each item of a list.
fn add_extra(v: &mut serde_yaml::Value) {
    let note = || serde_yaml::from_str::<serde_yaml::Value>("{ note: test }").unwrap();
    let Some(m) = v.as_mapping_mut() else { return };
    let single = ["entity", "action", "metric", "function", "connection", "relationship"].iter().any(|k| m.contains_key(*k));
    if single {
        m.insert("extra".into(), note());
        return;
    }
    for list in ["entities", "constraints", "actions", "metrics", "functions", "sources", "terms", "relationships"] {
        if let Some(items) = m.get_mut(list).and_then(|x| x.as_sequence_mut()) {
            for it in items.iter_mut().filter_map(|i| i.as_mapping_mut()) {
                it.insert("extra".into(), note());
            }
        }
    }
}
