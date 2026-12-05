//! The 0.4.0 review's private-definition findings (PR #27: B1, B2, B3, E1/S6, S1–S5, and N1, N9,
//! engineer N2 and N10), one test each, on a made-up space whose rows come from CSV files.
//!
//! Private in the space: the entity Narwhalpatron (by key, with its fields, the link
//! Engagement.for_payer and the guardrail PT-007), the field Engagement.quokkarate (values 600 and
//! 100 in data/engagements.csv, and the guardrail EN-009 that reads it), the guardrail EN-020 (by
//! key), the area Zebracave (with the entity Ocelotden), the metric margin_okapi, the word
//! "whale" (it means Narwhalpatron), the word "dingoword" (by key) and "school run" (in private/).
//! No test here starts a server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The private names a caller who may not see them must never read.
const NAMES: [&str; 10] = ["Narwhalpatron", "quokkarate", "vetted", "patron_id", "patrons must be vetted", "rate stays under the cap", "the tapirclause holds", "margin_okapi", "for_payer", "Ocelotden"];

fn not_shown(name: &str) -> String {
    format!("{} is private here. Ask with include_private: true on a local connection.", name)
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

const SPACE: &[(&str, &str)] = &[
    ("ontology.yaml", "name: vault\nversion: 0.1.0\nformat: 5\ndescription: A made-up space.\nareas:\n  - name: Work\n    description: Paid work.\n  - name: Zebracave\n    description: The hidden area.\n    private: true\n"),
    ("glossary.yaml", "terms:\n  - { term: gig, means: Engagement, description: What we call a job. }\n  - { term: whale, means: Narwhalpatron, description: A big payer. }\n  - { term: dingoword, means: Preference, description: A secret word., private: true }\n"),
    ("private/glossary.yaml", "terms:\n  - { term: school run, means: Preference, description: No calls on Mondays before 9:30. }\n"),
    ("logic.yaml", "metrics:\n  - metric: margin_okapi\n    description: What is left after costs.\n    sql: sum(hours)\n    private: true\n  - metric: hours_logged\n    description: Hours logged on engagements.\n    sql: sum(hours)\n"),
    (
        "constraints.yaml",
        "constraints:\n  - { id: EN-001, name: hours are positive, applies_to: Engagement, rule: engagement.hours > 0, severity: block, rationale: r }\n  - { id: EN-009, name: rate stays under the cap, applies_to: Engagement, rule: engagement.quokkarate < 500, severity: block, rationale: r }\n  - { id: PT-007, name: patrons must be vetted, applies_to: Narwhalpatron, rule: narwhalpatron.vetted == true, severity: block, rationale: r }\n  - { id: EN-020, name: the tapirclause holds, applies_to: Engagement, rule: engagement.amount < 100000, severity: block, rationale: r, private: true }\n",
    ),
    ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\narea: Work\nsource: { connection: books, table: engagements }\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n  hours: { type: number, description: Hours worked. }\n  amount: { type: number, description: Money billed. }\n  quokkarate: { type: number, description: The rate we never quote., private: true }\n  markup: { type: number, description: A public field. }\nrelationships:\n  for_payer: { to: Narwhalpatron, cardinality: many-to-one, description: Who pays. }\n  pref: { to: Preference, cardinality: many-to-one, description: Preferred slot. }\n"),
    ("types/patron.yaml", "entity: Narwhalpatron\ndescription: Someone who pays for the work.\narea: Work\nprivate: true\nsource: { connection: books, table: patrons }\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n  vetted: { type: boolean, description: Checked before work starts. }\n"),
    ("types/preference.yaml", "entity: Preference\ndescription: When calls can happen.\narea: Work\nproperties:\n  preference_id: { type: string, key: true, description: The id. }\ninstances:\n  - { preference_id: PR-1 }\n"),
    ("types/den.yaml", "entity: Ocelotden\ndescription: A thing in the hidden area.\narea: Zebracave\nproperties:\n  den_id: { type: string, key: true, description: The id. }\ninstances:\n  - { den_id: D-1 }\n"),
    ("actions/log_hours.yaml", "action: log_hours\ndescription: Log hours on an engagement.\ninputs:\n  engagement: Engagement\n  payer: Narwhalpatron\n"),
    ("actions/close_engagement.yaml", "action: close_engagement\ndescription: Close an engagement.\ninputs:\n  engagement: Engagement\n"),
    ("sources/books.yaml", "connection: books\nkind: csv\npath: data\ndescription: The books.\n"),
    ("data/engagements.csv", "engagement_id,hours,amount,quokkarate,markup,for_payer,pref\nE-1,5,300,600,2,P-1,PR-1\nE-2,2,40,100,3,P-2,PR-1\n"),
    ("data/patrons.csv", "patron_id,vetted\nP-1,false\nP-2,true\n"),
];

/// The space in a fresh folder, removed when dropped.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("lorefile-r27p-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&root);
        let s = Space(root);
        s.write(SPACE);
        s
    }
    fn dir(&self) -> PathBuf {
        self.0.join("vault")
    }
    fn write(&self, files: &[(&str, &str)]) {
        for (rel, text) in files {
            let p = self.dir().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.dir().join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn leaks(t: &str) -> Vec<&'static str> {
    let lower = t.to_lowercase();
    let mut out: Vec<&'static str> = NAMES.iter().copied().filter(|n| t.contains(n)).collect();
    for w in ["school run", "dingoword", "zebracave"] {
        if lower.contains(w) {
            out.push(w);
        }
    }
    out
}

/// One stdio session: each call's reply, in order. `--allow-edit` when asked.
fn tools(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = bin().args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": { "name": tool, "arguments": a } })).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str::<Json>(l).unwrap()).collect()
}

fn answer(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn answer_json(reply: &Json) -> Json {
    serde_json::from_str(&answer(reply)).unwrap_or_else(|_| panic!("not JSON: {}", reply))
}

#[test]
fn b1_a_checks_notes_and_summary_hold_back_a_private_rules_words() {
    let s = Space::new("b1");
    let dir = s.dir();
    // a row passed inline that leaves out the private field (EN-009 reads it), the public field a
    // private rule reads (EN-020, amount), and a public field a public rule reads (EN-001, hours)
    let inline = json!({ "action": "log_hours", "inputs": { "engagement": { "engagement_id": "E-9", "quokkarat": 900 }, "payer": "P-2" } });
    let missing = json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-404" } });
    let r = tools(&dir, false, &[("validate", inline.clone()), ("validate", missing.clone())]);
    for x in &r {
        assert!(leaks(&x.to_string()).is_empty(), "{:?} in {}", leaks(&x.to_string()), answer(x));
        let j = answer_json(x);
        let all = format!("{} {}", j["summary"], j["notes"]);
        for id in ["EN-009", "EN-020", "PT-007"] {
            assert!(!all.contains(&format!("{} could not be evaluated (", id)), "{} keeps its words: {}", id, all);
            assert!(!j["notes"].to_string().contains(&format!("({} reads it)", id)), "a note says what {} reads: {}", id, j["notes"]);
        }
        assert!(!all.contains("'(null_type, int)'); EN-020") && !all.contains("No such key"), "a private rule's CEL error: {}", all);
    }
    let first = answer_json(&r[0]);
    assert!(first["notes"].to_string().contains("`hours` is not in the row passed as `engagement`; read as null (EN-001 reads it)"), "a shown rule's note stays: {}", first["notes"]);
    assert!(first["summary"].as_str().unwrap().contains("EN-009 could not be worked out"), "the id and its result stay (B4): {}", first["summary"]);
    // with include_private, every word is there, and the verdict is the same
    let full = tools(&dir, false, &[("validate", json!({ "action": "log_hours", "inputs": inline["inputs"], "include_private": true }))]);
    let full = answer_json(&full[0]);
    assert!(full["notes"].to_string().contains("`quokkarate` is not in the row passed as `engagement`; read as null (EN-009 reads it)"), "{}", full["notes"]);
    assert_eq!(full["verdict"], first["verdict"], "private never changes a verdict");
    // the CLI, in text and in JSON, holds back the same way
    let o = run(&dir, &["check", "log_hours", "engagement=E-1", "payer=P-404"]);
    assert!(leaks(&text(&o)).is_empty(), "{:?}: {}", leaks(&text(&o)), text(&o));
    let o = bin().args(["--json", "check", "log_hours", "engagement=E-1", "payer=P-404", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
    assert!(leaks(&text(&o)).is_empty(), "{:?}: {}", leaks(&text(&o)), text(&o));
}

#[test]
fn b2_a_proposals_diagnostics_name_only_what_the_caller_reads() {
    let s = Space::new("b2");
    let dir = s.dir();
    let probe = json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "probe", "rule": "engagement.nosuchfield == 1", "severity": "info", "reason": "probe" });
    let file = json!({ "file": "constraints/probe.yaml", "content": "constraints:\n  - { id: PR-001, name: probe, applies_to: Engagement, rule: engagement.nosuchfield == 1, severity: info }\n", "reason": "probe" });
    let near = json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "near guess", "rule": "engagement.quokkarat == 1", "severity": "info", "reason": "probe" });
    // a server that only queues, and one that writes clean changes
    for edit in [false, true] {
        let r = tools(&dir, edit, &[("propose_patch", probe.clone()), ("propose_change", file.clone()), ("propose_patch", near.clone())]);
        for x in &r {
            assert!(leaks(&x.to_string()).is_empty(), "edit {}: {:?} in {}", edit, leaks(&x.to_string()), answer(x));
        }
        let j = answer_json(&r[0]);
        let w104: Vec<String> = j["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W104").map(|d| d["message"].as_str().unwrap().to_string()).collect();
        assert_eq!(w104.len(), 1, "{}", j);
        assert!(w104[0].ends_with("(fields: amount, engagement_id, hours, markup)"), "the fields the caller reads: {}", w104[0]);
        // a near guess of a private name is never offered back as "did you mean"
        let guess = answer_json(&r[2]);
        assert!(!guess.to_string().contains("did you mean"), "{}", guess);
    }
    // a person's own validate lists only what is shown too, and the space's other answers are as before
    let v: Json = serde_json::from_slice(&run(&dir, &["--json", "validate"]).stdout).unwrap();
    assert_eq!(v["ok"], true, "{}", v);
}

#[test]
fn b3_a_rule_a_when_or_a_recipe_that_reads_a_private_name_is_refused_unless_the_caller_sees_private() {
    let s = Space::new("b3");
    let dir = s.dir();
    let before = s.read("constraints.yaml");
    let calls = vec![
        ("propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "probe", "rule": "engagement.quokkarate == 600", "severity": "info", "reason": "r" })),
        ("propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "bare probe", "rule": "quokkarate >= 600", "severity": "info", "reason": "r" })),
        ("propose_patch", json!({ "op": "add_constraint", "applies_to": "close_engagement", "name": "through an input", "rule": "engagement.quokkarate < 601", "severity": "info", "reason": "r" })),
        ("propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "a private row", "rule": "narwhalpatron.vetted", "severity": "info", "reason": "r" })),
        ("propose_patch", json!({ "op": "add_action", "action": "probe_act", "description": "A probe.", "inputs": { "engagement": "Engagement" }, "approvals": [{ "when": "engagement.quokkarate >= 600", "by": "High" }, { "by": "Low" }], "reason": "r" })),
        ("propose_patch", json!({ "op": "set_approvals", "action": "close_engagement", "approvals": [{ "when": "engagement.quokkarate >= 600", "by": "High" }, { "by": "Low" }], "reason": "r" })),
        ("propose_patch", json!({ "op": "add_metric", "metric": "rate_sum", "description": "A probe.", "sql": "sum(quokkarate)", "reason": "r" })),
        ("propose_change", json!({ "file": "constraints/probe.yaml", "content": "constraints:\n  - { id: PR-001, name: probe, applies_to: Engagement, rule: engagement.quokkarate == 600, severity: info }\n", "reason": "r" })),
        ("propose_bundle", json!({ "files": [{ "path": "constraints/probe.yaml", "content": "constraints:\n  - { id: PR-001, name: probe, applies_to: Engagement, rule: quokkarate == 600, severity: info }\n" }], "reason": "r" })),
    ];
    let said = ["engagement.quokkarate", "quokkarate", "engagement.quokkarate", "narwhalpatron.vetted", "engagement.quokkarate", "engagement.quokkarate", "quokkarate", "engagement.quokkarate", "quokkarate"];
    let r = tools(&dir, true, &calls);
    for ((x, n), (tool, a)) in r.iter().zip(said).zip(&calls) {
        assert_eq!(answer(x), not_shown(n), "{} {}: {}", tool, a, x);
        assert_eq!(x["result"]["isError"], true);
    }
    assert_eq!(s.read("constraints.yaml"), before, "nothing was written");
    assert!(!dir.join("constraints/probe.yaml").exists() && !s.read("actions/probe_act.yaml").contains("probe_act"));
    // a rule over what is shown is written as before
    let r = tools(&dir, true, &[("propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "shown probe", "rule": "engagement.hours < 100", "severity": "info", "reason": "r" }))]);
    assert_eq!(answer_json(&r[0])["written"], true, "{}", r[0]);
    // a caller who may and does pass include_private writes it
    let r = tools(&dir, true, &[("propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "seen probe", "rule": "engagement.quokkarate < 10000", "severity": "info", "reason": "r", "include_private": true }))]);
    assert_eq!(answer_json(&r[0])["written"], true, "{}", r[0]);
}

#[test]
fn e1_the_clis_instances_leaves_a_private_fields_column_out_of_rows_read_from_a_csv() {
    let s = Space::new("e1");
    let dir = s.dir();
    for args in [vec!["instances", "Engagement"], vec!["--json", "instances", "Engagement"]] {
        let o = run(&dir, &args);
        assert!(o.status.success(), "{}", text(&o));
        let t = text(&o);
        assert!(t.contains("E-1") && t.contains("markup"), "{}", t);
        assert!(!t.contains("quokkarate") && !t.contains("600"), "{:?}: {}", args, t);
    }
    let o = run(&dir, &["instances", "Engagement", "--include-private"]);
    assert!(text(&o).contains("quokkarate") && text(&o).contains("600"), "{}", text(&o));
    // MCP leaves it out the same way
    let r = tools(&dir, false, &[("instances", json!({ "type": "Engagement" })), ("instances", json!({ "type": "Engagement", "key": "E-1" }))]);
    for x in &r {
        assert!(!x.to_string().contains("quokkarate") && !x.to_string().contains("600"), "{}", x);
    }
}

#[test]
fn s6_lorefile_trust_lists_no_private_name_without_include_private() {
    let s = Space::new("s6");
    let dir = s.dir();
    for args in [vec!["trust"], vec!["--json", "trust"]] {
        let o = run(&dir, &args);
        assert!(o.status.success(), "{}", text(&o));
        assert!(leaks(&text(&o)).is_empty(), "{:?}: {:?}: {}", args, leaks(&text(&o)), text(&o));
        assert!(text(&o).contains("Engagement") && text(&o).contains("hours_logged"), "{}", text(&o));
    }
    let o = run(&dir, &["trust", "--include-private"]);
    assert!(text(&o).contains("Narwhalpatron") && text(&o).contains("margin_okapi"), "{}", text(&o));
}

#[test]
fn s1_a_link_to_a_private_entity_is_no_column_in_instances_a_checks_record_or_sql() {
    let s = Space::new("s1");
    let dir = s.dir();
    let mut calls = vec![
        ("instances", json!({ "type": "Engagement" })),
        ("instances", json!({ "type": "Engagement", "key": "E-1" })),
        ("validate", json!({ "action": "close_engagement", "inputs": { "engagement": "E-1" } })),
    ];
    if cfg!(feature = "duckdb") {
        calls.push(("query", json!({ "sql": "select * from Engagement" })));
        calls.push(("tables", json!({})));
    }
    let r = tools(&dir, false, &calls);
    for (x, (tool, _)) in r.iter().zip(&calls) {
        let t = x.to_string();
        assert!(!t.contains("for_payer") && !t.contains("P-1") && !t.contains("P-2"), "{}: {}", tool, answer(x));
    }
    let rec = answer_json(&r[2]);
    assert_eq!(rec["inputs"][0]["record"]["engagement_id"], "E-1", "{}", rec);
    assert!(rec["inputs"][0]["record"].get("pref").is_some(), "a shown link's column stays: {}", rec);
    if cfg!(feature = "duckdb") {
        let r = tools(&dir, false, &[("query", json!({ "sql": "select for_payer from Engagement" }))]);
        assert_eq!(r[0]["result"]["isError"], true, "{}", r[0]);
        assert!(!r[0].to_string().contains("P-1"), "{}", r[0]);
    }
    // the CLI's instances too
    let o = run(&dir, &["instances", "Engagement"]);
    assert!(!text(&o).contains("for_payer") && !text(&o).contains("P-1"), "{}", text(&o));
    // with include_private the column is there
    let r = tools(&dir, false, &[("instances", json!({ "type": "Engagement", "include_private": true }))]);
    assert!(answer(&r[0]).contains("for_payer"), "{}", answer(&r[0]));
}

#[test]
fn s2_the_sql_catalogue_names_no_private_field() {
    if !cfg!(feature = "duckdb") {
        return;
    }
    let s = Space::new("s2");
    let dir = s.dir();
    let r = tools(&dir, false, &[("query", json!({ "sql": "select sql from duckdb_views()" })), ("query", json!({ "sql": "select sql from sqlite_master" }))]);
    for x in &r {
        let t = x.to_string();
        assert!(!t.contains("quokkarate") && !t.contains("for_payer") && !t.contains("EXCLUDE ("), "{}", answer(x));
    }
    assert!(answer(&r[0]).contains("Engagement"), "the view is there: {}", answer(&r[0]));
    // the rows are as before
    let r = tools(&dir, false, &[("query", json!({ "sql": "select engagement_id, hours, markup from Engagement order by engagement_id" }))]);
    assert!(answer(&r[0]).contains("E-1") && answer(&r[0]).contains("E-2"), "{}", answer(&r[0]));
}

#[test]
fn s3_describe_of_a_word_for_a_private_entity_says_the_word_back() {
    let s = Space::new("s3");
    let dir = s.dir();
    // answered as a word that isn't there (#36), the word said back, the entity never named
    let hint = "If it may be private, ask with include_private: true on a local connection.";
    let r = tools(&dir, false, &[("describe", json!({ "name": "whale" })), ("instances", json!({ "type": "whale" })), ("neighbors", json!({ "name": "Whale" }))]);
    assert!(answer(&r[0]).starts_with("Nothing named 'whale'."), "{}", answer(&r[0]));
    assert!(answer(&r[1]).starts_with("unknown type whale."), "{}", answer(&r[1]));
    assert!(answer(&r[2]).starts_with("Unknown type 'Whale'"), "{}", answer(&r[2]));
    for x in &r {
        assert!(answer(x).ends_with(hint) && !x.to_string().contains("Narwhalpatron") && !answer(x).contains("is private here"), "{}", x);
    }
    let o = run(&dir, &["describe", "whale"]);
    assert!(text(&o).contains("nothing named `whale`") && !text(&o).contains("is private here") && !text(&o).contains("Narwhalpatron"), "{}", text(&o));
    // an op that names the entity by the word is refused with the word too
    let r = tools(&dir, true, &[("propose_patch", json!({ "op": "add_property", "type": "whale", "property": "notes", "datatype": "string", "description": "d", "reason": "r" }))]);
    assert!(answer(&r[0]).starts_with("whale"), "{}", answer(&r[0]));
}

#[test]
fn s4_removing_a_private_definition_waits_for_a_person_so_private_cant_go_off_in_two_saves() {
    let s = Space::new("s4");
    let dir = s.dir();
    let glossary = s.read("glossary.yaml");
    let logic = s.read("logic.yaml");
    let ask = |file: &str, content: String| json!({ "file": file, "content": content, "reason": "r", "include_private": true });
    let r = tools(
        &dir,
        true,
        &[
            // the private word removed, the private metric removed, the private entity renamed away
            ("propose_change", ask("glossary.yaml", glossary.replace("  - { term: dingoword, means: Preference, description: A secret word., private: true }\n", ""))),
            ("propose_change", ask("logic.yaml", "metrics:\n  - metric: hours_logged\n    description: Hours logged on engagements.\n    sql: sum(hours)\n".to_string())),
            ("propose_change", ask("types/den.yaml", s.read("types/den.yaml").replace("entity: Ocelotden", "entity: Ocelotden2"))),
        ],
    );
    for x in &r {
        let j = answer_json(x);
        assert_eq!(j["written"], false, "{}", j);
        assert!(j["queued"].is_string(), "{}", j);
        assert!(j["note"].as_str().unwrap().contains("only a person removes or renames a private definition"), "{}", j);
    }
    assert_eq!(s.read("glossary.yaml"), glossary, "nothing written");
    assert_eq!(s.read("logic.yaml"), logic);
    // removing a shown definition is written as before
    let r = tools(&dir, true, &[("propose_change", json!({ "file": "glossary.yaml", "content": glossary.replace("  - { term: gig, means: Engagement, description: What we call a job. }\n", ""), "reason": "r", "include_private": true }))]);
    assert_eq!(answer_json(&r[0])["written"], true, "{}", r[0]);
}

#[test]
fn s5_the_last_guard_leaves_row_values_and_the_callers_own_words_as_they_are() {
    let s = Space::new("s5");
    let dir = s.dir();
    let mut calls = vec![
        ("validate", json!({ "action": "close_engagement", "inputs": { "engagement": { "engagement_id": "whale", "hours": 1, "amount": 1, "markup": 1 } }, "caller": "whale" })),
        ("summary", json!({ "task": "the whale song and my school run notes", "max_words": 200 })),
    ];
    if cfg!(feature = "duckdb") {
        calls.push(("query", json!({ "sql": "select 'the whale song' as a, 'my school run notes' as d, 'Zebracave Ltd' as g" })));
    }
    let r = tools(&dir, false, &calls);
    let check = answer_json(&r[0]);
    assert_eq!(check["inputs"][0]["record"]["engagement_id"], "whale", "{}", check);
    assert_eq!(check["inputs"][0]["key"], "whale", "{}", check);
    assert_eq!(check["caller"]["name"], "whale", "{}", check);
    // the task said back as the caller wrote it (N1)
    assert!(answer(&r[1]).contains("for: \"the whale song and my school run notes\""), "{}", answer(&r[1]));
    if cfg!(feature = "duckdb") {
        let q = answer(&r[2]);
        assert!(q.contains("the whale song") && q.contains("my school run notes") && q.contains("Zebracave Ltd"), "{}", q);
    }
    // a name in an answer's words still reads (private): describe of a shown entity names no link to it
    let r = tools(&dir, false, &[("describe", json!({ "name": "Engagement" }))]);
    assert!(leaks(&r[0].to_string()).is_empty(), "{}", r[0]);
}

#[test]
fn n1_a_task_summary_says_the_task_back_as_written_over_mcp_and_the_cli() {
    let s = Space::new("n1");
    let dir = s.dir();
    let task = "what is a school run";
    let r = tools(&dir, false, &[("summary", json!({ "task": task }))]);
    let mcp = answer(&r[0]);
    let cli = text(&run(&dir, &["summary", "--task", task]));
    for t in [&mcp, &cli] {
        assert!(t.contains("for: \"what is a school run\""), "{}", t);
        assert!(!t.contains("for: \"what is a (private)\""), "{}", t);
    }
    assert_eq!(mcp.lines().next(), cli.lines().next(), "the same first line");
}

#[test]
fn n9_the_connect_time_text_names_every_basis_word() {
    let s = Space::new("n9");
    let mut child = bin().args(["mcp", "--no-examples", "--dir"]).arg(s.dir()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } })).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let init: Json = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    let words = init["result"]["instructions"].as_str().unwrap();
    assert!(words.contains("(transactional, attributed, modelled, experimental, self_reported, contracted, scheduled, allocated, quoted, planned, calculated)"), "{}", words);
}

#[test]
fn n2_engineer_a_migrate_command_written_wrong_exits_2() {
    let s = Space::new("n2");
    let dir = s.dir();
    for args in [vec!["migrate", "--to", "9"], vec!["migrate", "--to", "3"], vec!["migrate", "--preview", "x"], vec!["migrate", "--space", "nosuchspace"]] {
        let o = run(&dir, &args);
        assert_eq!(o.status.code(), Some(2), "{:?}: {}", args, text(&o));
        assert!(text(&o).starts_with("Error: "), "{:?}: {}", args, text(&o));
    }
    // done, nothing to do: 0, as before
    assert_eq!(run(&dir, &["migrate"]).status.code(), Some(0));
    assert_eq!(run(&dir, &["migrate", "--to", "3", "--dry-run"]).status.code(), Some(0));
}

#[test]
fn n10_engineer_new_help_names_format_5() {
    let o = bin().args(["new", "--help"]).output().unwrap();
    let t = text(&o);
    assert!(!t.contains("(format 4)") && t.contains("(format 5)"), "{}", t);
}
