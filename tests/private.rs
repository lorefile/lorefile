//! Private definitions, wired (format 5 spec, part B and amendments M2, M7 and M9; build step 9).
//!
//! Private changes what is shown, never what a check answers. Without `include_private` no private
//! name reaches an MCP answer, a resource or an export; with it (on stdio, the CLI, the agent token,
//! or an OAuth connection a person allowed) everything is there, tagged. Every space here is made up.
//!
//! The space most tests read is `tests/fixtures/private`: Patron (private by key, with its fields,
//! the link Engagement.for_payer and the guardrail PT-007), the field Engagement.hourly_secret (with
//! the guardrail EN-009 that reads it), the action bill_quietly, the metric margin_secret, the
//! function secret_quote, and the word "school run" in private/glossary.yaml.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The private names a caller who may not see them must never read. "school run" is looked for in
/// any case.
const NAMES: [&str; 9] = ["Patron", "hourly_secret", "patrons must be vetted", "rate stays under the cap", "bill_quietly", "margin_secret", "secret_quote", "for_payer", "school run"];

/// What `describe` answers for a private name to a caller who may not see it (B5).
fn not_shown(name: &str) -> String {
    format!("{} is private here. Ask with include_private: true on a local connection.", name)
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            if e.file_name() == ".lorefile" || e.file_name() == ".git" {
                continue;
            }
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), &to).unwrap();
        }
    }
}

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-private-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    /// A copy of the private fixture at `<scratch>/<name>`.
    fn fixture(tag: &str) -> (Scratch, PathBuf) {
        let s = Scratch::new(tag);
        let dir = s.0.join("consultant");
        copy_dir(&root().join("tests/fixtures/private"), &dir);
        (s, dir)
    }
    fn write(&self, files: &[(&str, &str)]) -> PathBuf {
        for (rel, text) in files {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        self.0.clone()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap()
}

fn out_text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn cli_json(dir: &Path, args: &[&str]) -> Json {
    let o = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{:?}: {}", args, out_text(&o)))
}

/// The private names found in an answer's text.
fn leaks(text: &str) -> Vec<&'static str> {
    let lower = text.to_lowercase();
    NAMES.iter().copied().filter(|n| if *n == "school run" { lower.contains(n) } else { text.contains(n) }).collect()
}

/// One MCP session over stdio: each message's whole reply, in order. `--allow-edit` when asked.
fn mcp(dir: &Path, edit: bool, msgs: &[Json]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = bin().args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for m in msgs {
            writeln!(stdin, "{}", m).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str::<Json>(l).unwrap()).collect()
}

fn call(id: usize, tool: &str, args: Json) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": args } })
}

/// A tool's answer (its first text) and the whole reply as text.
fn answer(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// Each call's reply on one stdio session.
fn tools(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let msgs: Vec<Json> = calls.iter().enumerate().map(|(i, (t, a))| call(i + 1, t, a.clone())).collect();
    mcp(dir, edit, &msgs)
}

/// Every tool B5 lists, asked of the private fixture in the ways that could show a private name.
fn every_read(with: bool) -> Vec<(&'static str, Json)> {
    let mut calls: Vec<(&'static str, Json)> = vec![
        ("summary", json!({})),
        ("summary", json!({ "max_words": 200 })),
        ("summary", json!({ "task": "log hours for a payer and quote a secret rate", "max_words": 300 })),
        ("search", json!({ "query": "patron" })),
        ("search", json!({ "query": "school run" })),
        ("search", json!({ "query": "secret" })),
        ("search", json!({ "query": "vetted", "kind": "guardrail" })),
        ("describe", json!({ "name": "Engagement" })),
        ("describe", json!({ "name": "log_hours" })),
        ("describe", json!({ "name": "Preference" })),
        ("describe", json!({ "name": "EN-001" })),
        ("describe", json!({ "name": "Work" })),
        ("constraints_for", json!({ "name": "Engagement" })),
        ("constraints_for", json!({ "name": "log_hours" })),
        ("where_is", json!({ "type": "Engagement" })),
        ("neighbors", json!({ "name": "Engagement" })),
        ("path", json!({ "from": "Engagement", "to": "Preference" })),
        ("instances", json!({ "type": "Engagement" })),
        ("instances", json!({ "type": "Engagement", "key": "E-1" })),
        ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" } })),
        ("match_file", json!({ "file_name": "payers.csv", "columns": [{ "name": "patron_id", "examples": ["P-1"] }, { "name": "vetted", "examples": [true] }] })),
        ("query", json!({ "sql": "select * from nodes" })),
        ("query", json!({ "sql": "select * from properties" })),
        ("query", json!({ "sql": "select * from constraints" })),
        ("query", json!({ "sql": "select * from Engagement" })),
        ("tables", json!({})),
    ];
    for kind in ["entity", "link", "guardrail", "action", "metric", "function", "source", "word", "area", "decision"] {
        calls.push(("list", json!({ "kind": kind })));
    }
    if with {
        for (_, a) in calls.iter_mut() {
            a["include_private"] = json!(true);
        }
    }
    calls
}

#[test]
fn no_private_name_reaches_any_tool_answer_without_include_private_and_each_appears_with_it() {
    let dir = root().join("tests/fixtures/private");
    let calls = every_read(false);
    let replies = tools(&dir, false, &calls);
    assert_eq!(replies.len(), calls.len());
    for ((tool, args), r) in calls.iter().zip(&replies) {
        // the caller's own words are said back as sent (#36): only what the answer adds counts
        let whole = without_own_words(&r.to_string(), args);
        assert!(leaks(&whole).is_empty(), "{} {} shows {:?}:\n{}", tool, args, leaks(&whole), answer(r));
    }
    // the summary says what it left out, as numbers, and how to ask
    let summary = answer(&replies[0]);
    assert!(summary.contains("Not shown: 1 private entity (2 fields)") && summary.contains("1 private word") && summary.contains("Ask with include_private: true on a local connection."), "{}", summary);
    // an action that takes a private entity stays, its input read as (private)
    let action = answer(&replies[8]);
    assert!(action.contains("\"payer\": \"(private)\""), "{}", action);
    // instances leave the private field's values out
    let rows = answer(&replies[17]);
    assert!(rows.contains("\"hours\": 5") && !rows.contains("600"), "{}", rows);

    // a private definition asked for by its name: answered as a name that isn't there (#36), with
    // the hint, by describe, instances, constraints_for, where_is, neighbors, path and a check
    let asked = tools(
        &dir,
        false,
        &[
            ("describe", json!({ "name": "Patron" })),
            ("instances", json!({ "type": "Patron" })),
            ("constraints_for", json!({ "name": "Patron" })),
            ("where_is", json!({ "type": "Patron" })),
            ("neighbors", json!({ "name": "Patron" })),
            ("path", json!({ "from": "Engagement", "to": "Patron" })),
            ("describe", json!({ "name": "bill_quietly" })),
            ("validate", json!({ "action": "bill_quietly", "inputs": { "engagement": "E-1" } })),
        ],
    );
    for (r, n) in asked.iter().zip(["Patron", "Patron", "Patron", "Patron", "Patron", "Patron", "bill_quietly", "bill_quietly"]) {
        let t = answer(r);
        assert!(t.ends_with(MAYBE_PRIVATE) && !t.contains("is private here") && t.contains(n), "{}", r);
        assert!(leaks(&t.replace(n, "")).is_empty(), "{}: {:?}", t, leaks(&t));
        assert_eq!(r["result"]["isError"], true);
    }

    // with include_private: every name is somewhere, each private one tagged
    let calls = every_read(true);
    let replies = tools(&dir, false, &calls);
    let all: String = replies.iter().map(|r| r.to_string()).collect();
    for n in NAMES {
        assert!(leaks(&all).contains(&n), "{} is nowhere with include_private", n);
    }
    let summary = answer(&replies[0]);
    assert!(summary.contains("Private here (shown because you asked with include_private)") && summary.contains("Patron"), "{}", summary);
    let described = tools(&dir, false, &[("describe", json!({ "name": "Patron", "include_private": true })), ("list", json!({ "kind": "entity", "include_private": true }))]);
    assert_eq!(serde_json::from_str::<Json>(&answer(&described[0])).unwrap()["private"], "private", "{}", answer(&described[0]));
    assert!(answer(&described[1]).contains("Patron") && answer(&described[1]).contains("(private)"), "{}", answer(&described[1]));
}

#[test]
fn a_check_runs_every_private_guardrail_and_holds_back_only_its_name_and_words() {
    let dir = root().join("tests/fixtures/private");
    let inputs = json!({ "engagement": "E-1", "payer": "P-1" });
    let r = tools(&dir, false, &[("validate", json!({ "action": "log_hours", "inputs": inputs })), ("validate", json!({ "action": "log_hours", "inputs": inputs, "include_private": true }))]);
    let held: Json = serde_json::from_str(&answer(&r[0])).unwrap();
    let full: Json = serde_json::from_str(&answer(&r[1])).unwrap();
    assert_eq!(held["verdict"], "fail");
    assert_eq!(held["verdict"], full["verdict"], "private never changes a verdict");
    let ids = |j: &Json| -> Vec<(String, bool)> { j["results"].as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap().to_string(), x["passed"].as_bool().unwrap())).collect() };
    assert_eq!(ids(&held), ids(&full), "the same rules ran, with the same results");
    let line = held["results"].as_array().unwrap().iter().find(|x| x["id"] == "EN-009").unwrap();
    assert_eq!(line["private"], true);
    assert_eq!(line["name"], "");
    assert_eq!(line["message"], "(a private rule stops this; ask the owner)");
    assert!(line.get("rule").is_none());
    let public = held["results"].as_array().unwrap().iter().find(|x| x["id"] == "EN-001").unwrap();
    assert_eq!(public["name"], "hours are positive");
    assert!(public.get("private").is_none());
    // the CLI holds back the same way without --include-private, and its exit code is the verdict's
    let o = run(&dir, &["check", "log_hours", "engagement=E-1", "payer=P-1"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(leaks(&out_text(&o)).is_empty() && out_text(&o).contains("EN-009"), "{}", out_text(&o));
    let o = run(&dir, &["check", "log_hours", "engagement=E-1", "payer=P-1", "--include-private"]);
    assert!(out_text(&o).contains("rate stays under the cap"), "{}", out_text(&o));
}

#[test]
fn no_resource_holds_a_private_definition() {
    let dir = root().join("tests/fixtures/private");
    let list = mcp(&dir, false, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list", "params": {} })]);
    let resources = list[0]["result"]["resources"].as_array().unwrap().clone();
    assert!(!resources.is_empty());
    assert!(leaks(&list[0].to_string()).is_empty(), "{}", list[0]);
    let mut reads: Vec<Json> = resources.iter().enumerate().map(|(i, r)| json!({ "jsonrpc": "2.0", "id": i + 1, "method": "resources/read", "params": { "uri": r["uri"] } })).collect();
    // asked for by its address, a private entity or action is not there either
    for (i, uri) in ["ontology://types/Patron", "ontology://actions/bill_quietly", "ontology://glossary", "ontology://summary"].iter().enumerate() {
        reads.push(json!({ "jsonrpc": "2.0", "id": 100 + i, "method": "resources/read", "params": { "uri": uri } }));
    }
    for r in mcp(&dir, false, &reads) {
        // a resource asked for by a private name is not found: the error says the address back
        if let Some(e) = r.get("error") {
            assert!(e["message"].as_str().unwrap().starts_with("resource not found: ontology://"), "{}", r);
            continue;
        }
        assert!(leaks(&r.to_string()).is_empty(), "{}", r);
    }
}

/// A policy entry names what it guards (preview `origin-policy@1`, #76): one that names a private
/// entity, field or word leaves an export without `--include-private`, counted only (0.4.4 review,
/// security 2); one that names only shown definitions stays.
#[test]
fn an_export_leaves_out_a_policy_entry_that_names_a_private_definition() {
    let (s, dir) = Scratch::fixture("export-policy");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    let policy = "preview: [origin-policy]\npolicy:\n  - when: { entity: Patron, fields: [vetted] }\n    approvers: 2\n  - when: { kind: word, name: school run }\n    deny: true\n  - when: { entity: Engagement, fields: [hourly_secret] }\n    approvers: 2\n  - when: { entity: Engagement }\n    approvers: 3\n";
    fs::write(dir.join("ontology.yaml"), format!("{}{}", manifest, policy)).unwrap();
    let plain = s.0.join("plain.ossie.json");
    let o = run(&dir, &["export", "--ossie", "--out", plain.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let text = fs::read_to_string(&plain).unwrap();
    assert!(leaks(&text).is_empty() && !text.contains("vetted"), "the Ossie export shows {:?}", leaks(&text));
    assert!(text.contains("approvers") && text.contains("Engagement"), "the shown entry stays: {}", text);
    assert!(out_text(&o).contains("Left out with them, since each names a private definition: 3 policy entries."), "{}", out_text(&o));
    // with --include-private, every entry goes, as the space has it
    let marked = s.0.join("marked.ossie.json");
    assert!(run(&dir, &["export", "--ossie", "--include-private", "--out", marked.to_str().unwrap()]).status.success());
    let text = fs::read_to_string(&marked).unwrap();
    assert!(text.contains("vetted") && text.contains("school run") && text.contains("hourly_secret"), "{}", text);
}

/// A policy matches names in any case, so `Hourly_Secret` guards the private `hourly_secret`; an
/// export finds each name the way the policy does and leaves the entry out (re-check of 0.4.4
/// lane D, 1). A shown guardrail named in another case stays.
#[test]
fn an_export_leaves_out_a_policy_entry_that_names_a_private_definition_in_another_case() {
    let (s, dir) = Scratch::fixture("export-policy-case");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    let entries = [
        "{ entity: Engagement, fields: [Hourly_Secret] }",
        "{ kind: field, name: engagement.HOURLY_SECRET }",
        "{ kind: action, name: Bill_Quietly }",
        "{ kind: metric, name: Margin_Secret }",
        "{ kind: function, name: Secret_Quote }",
        "{ kind: guardrail, name: pt-007 }",
        "{ kind: link, name: engagement.For_Payer }",
        "{ kind: guardrail, name: en-001 }",
    ];
    let policy: String = entries.iter().map(|w| format!("  - when: {}\n    approvers: 2\n", w)).collect();
    fs::write(dir.join("ontology.yaml"), format!("{}preview: [origin-policy]\npolicy:\n{}", manifest, policy)).unwrap();
    let plain = s.0.join("plain.ossie.json");
    let o = run(&dir, &["export", "--ossie", "--out", plain.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let lower = fs::read_to_string(&plain).unwrap().to_lowercase();
    for n in ["hourly_secret", "bill_quietly", "margin_secret", "secret_quote", "pt-007", "for_payer"] {
        assert!(!lower.contains(n), "the Ossie export shows {} in another case: {}", n, lower);
    }
    assert!(lower.contains("en-001") && lower.contains("approvers"), "the entry naming a shown guardrail stays: {}", lower);
    assert!(out_text(&o).contains("Left out with them, since each names a private definition: 7 policy entries."), "{}", out_text(&o));
}

#[test]
fn exports_leave_private_out_with_a_count_and_include_private_writes_them_marked_to_come_back_private() {
    let (s, dir) = Scratch::fixture("export");
    // Ossie: the bundle in one file
    let plain = s.0.join("plain.ossie.json");
    let o = run(&dir, &["export", "--ossie", "--out", plain.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let text = fs::read_to_string(&plain).unwrap();
    assert!(leaks(&text).is_empty(), "the Ossie export shows {:?}", leaks(&text));
    let notes = out_text(&o);
    assert!(notes.contains("Left out, private: 1 private entity (2 fields)") && notes.contains("Left out with them, since each takes a private entity: action log_hours."), "{}", notes);
    assert_eq!(text.matches("log_hours").count(), 1, "an action that takes a private entity is left out of an export, and named in its notes only");
    let marked = s.0.join("marked.ossie.json");
    let o = run(&dir, &["export", "--ossie", "--include-private", "--out", marked.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let text = fs::read_to_string(&marked).unwrap();
    for n in ["Patron", "hourly_secret", "bill_quietly", "school run"] {
        assert!(text.contains(n), "{} is not in the export with --include-private", n);
    }
    // the three documents, imported again: what was private is private again
    let out = s.0.join("exp");
    assert!(run(&dir, &["export", "--ossie", "--include-private", "--out", out.to_str().unwrap()]).status.success());
    let found: Vec<PathBuf> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).collect();
    let pick = |suffix: &str| found.iter().find(|p| p.to_string_lossy().ends_with(suffix)).cloned().unwrap();
    let imp = s.0.join("imp");
    let o = bin().arg("import").arg("--from-ossie").arg(pick(".semantic_model.yaml")).arg("--ontology").arg(pick(".ontology.yaml")).arg("--mapping").arg(pick(".mapping.yaml")).arg("--into").arg(&imp).output().unwrap();
    assert!(o.status.success(), "{}", out_text(&o));
    let back = out_text(&run(&imp, &["summary"]));
    assert!(!back.contains("Patron") && back.contains("Not shown: "), "{}", back);
    assert!(out_text(&run(&imp, &["summary", "--include-private"])).contains("Patron"));
    let shown = cli_json(&imp, &["describe", "Patron", "--include-private"]);
    assert_eq!(shown["private"], "private", "{}", shown);

    // Turtle (with its SHACL shapes): the same
    if cfg!(feature = "rdf") {
        let ttl = s.0.join("plain.ttl");
        let o = run(&dir, &["export", "--rdf", "--out", ttl.to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
        let text = fs::read_to_string(&ttl).unwrap();
        assert!(leaks(&text).is_empty(), "the Turtle export shows {:?}", leaks(&text));
        assert!(out_text(&o).contains("Left out, private:"), "{}", out_text(&o));
        let ttl = s.0.join("marked.ttl");
        assert!(run(&dir, &["export", "--rdf", "--include-private", "--out", ttl.to_str().unwrap()]).status.success());
        assert!(fs::read_to_string(&ttl).unwrap().contains("Patron"));
        let imp = s.0.join("imp-ttl");
        let o = bin().arg("import").arg("--from-rdf").arg(&ttl).arg("--into").arg(&imp).output().unwrap();
        assert!(o.status.success(), "{}", out_text(&o));
        let back = out_text(&run(&imp, &["summary"]));
        assert!(!back.contains("Patron") && !back.to_lowercase().contains("school run"), "{}", back);
        assert!(out_text(&run(&imp, &["summary", "--include-private"])).contains("Patron"));
    }
}

#[test]
fn m7_the_task_summary_counts_private_and_retired_by_number_and_where_is_names_no_private_site() {
    let s = Scratch::new("m7");
    let dir = s.write(&[
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 5\n"),
        ("types/order.yaml", "entity: Order\ndescription: One order a customer places.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n"),
        ("types/ledger_note.yaml", "entity: LedgerNote\ndescription: A note in the hidden ledger about an order.\nprivate: true\nproperties:\n  note_id: { type: string, key: true, description: The id. }\nsource: { connection: vault_site, table: notes, key: note_id }\n"),
        ("types/post.yaml", "entity: Post\ndescription: A post on the shop's page.\nproperties:\n  post_id: { type: string, key: true, description: The id. }\nsource: { connection: shop_site, table: posts, key: post_id }\n"),
        ("sources/vault_site.yaml", "connection: vault_site\nkind: website\ndescription: The hidden ledger site.\nurl: https://vault.example\naccount: Sam Rivera\npages:\n  notes: /notes/*\nprivate: true\n"),
        ("sources/shop_site.yaml", "connection: shop_site\nkind: website\ndescription: The shop's own page.\nurl: https://shop.example\naccount: Shop\npages:\n  posts: /shop/posts/*\n"),
        ("actions/refund_order.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\n"),
        ("actions/void_order.yaml", "action: void_order\ndescription: Void an order (the old way).\ninputs: { order: Order }\nretired: { since: \"2026-11-03\", use: refund_order }\n"),
        ("glossary.yaml", "terms:\n  - { term: hush order, means: Order, description: An order refunded quietly., private: true }\n  - { term: purchase, means: Order, description: What customers say. }\n"),
    ]);
    let private_names = ["LedgerNote", "vault_site", "hush order", "hidden ledger"];
    let r = tools(
        &dir,
        false,
        &[
            ("summary", json!({ "task": "refund an order quietly from the ledger", "max_words": 300 })),
            ("summary", json!({ "max_words": 150 })),
            ("where_is", json!({ "url": "https://vault.example/notes/7" })),
            ("where_is", json!({ "url": "https://nowhere.example/" })),
            ("where_is", json!({ "url": "https://shop.example/shop/posts/1" })),
        ],
    );
    for x in &r {
        let t = x.to_string();
        for n in private_names {
            assert!(!t.to_lowercase().contains(&n.to_lowercase()), "{} in {}", n, answer(x));
        }
    }
    let task = answer(&r[0]);
    assert!(task.contains("Left out:") && task.contains("1 private entity") && task.contains("1 private source") && task.contains("1 private word") && task.contains("1 retired action"), "{}", task);
    assert!(!task.contains("void_order"), "a retired action is counted, not shown: {}", task);
    assert!(answer(&r[1]).contains("1 private entity"), "{}", answer(&r[1]));
    assert!(answer(&r[4]).contains("Post"), "a shown site still answers: {}", answer(&r[4]));
    // with include_private, the private site and its entity are named
    let r = tools(&dir, false, &[("where_is", json!({ "url": "https://vault.example/notes/7", "include_private": true }))]);
    assert!(answer(&r[0]).contains("vault_site") && answer(&r[0]).contains("LedgerNote"), "{}", answer(&r[0]));
}

#[test]
fn m9_learn_run_and_learn_file_refuse_a_private_definition_before_comparing_and_never_say_already_known() {
    let (_s, dir) = Scratch::fixture("m9");
    let steps = json!([{ "n": 1, "action": "read the payer list", "result": "two payers" }]);
    let claims = [
        json!({ "op": "set_type_description", "type": "Patron", "text": "Someone who pays for the work.", "evidence_step": 1 }),
        json!({ "op": "add_term", "term": "school run", "means": "Preference", "description": "No calls on Mondays before 9:30.", "evidence_step": 1 }),
        json!({ "op": "set_property_description", "type": "Engagement", "property": "hourly_secret", "text": "The rate we never quote.", "evidence_step": 1 }),
    ];
    let mut calls: Vec<(&str, Json)> = Vec::new();
    for c in &claims {
        calls.push(("learn_run", json!({ "run_name": "payers, 3 Dec", "run_at": "2026-12-03", "steps": steps, "claims": [c] })));
    }
    calls.push(("learn_file", json!({ "file_name": "payers.csv", "entity": "Patron", "columns": [{ "name": "patron_id", "examples": ["P-1"] }] })));
    let r = tools(&dir, true, &calls);
    for (x, n) in r.iter().zip(["Patron", "school run", "Engagement.hourly_secret", "Patron"]) {
        assert_eq!(answer(x), not_shown(n), "{}", x);
        assert!(!x.to_string().contains("already_known"), "{}", x);
    }
    // a file whose columns are a private entity's is matched against what is shown only
    let r = tools(&dir, false, &[("match_file", json!({ "file_name": "list.csv", "columns": [{ "name": "patron_id", "examples": ["P-1"] }, { "name": "vetted", "examples": [true] }] }))]);
    assert!(leaks(&r[0].to_string()).is_empty(), "{}", r[0]);
    // with include_private, the run works as before
    let r = tools(&dir, true, &[("learn_run", json!({ "run_name": "payers, 3 Dec", "run_at": "2026-12-03", "steps": steps, "claims": [claims[0]], "include_private": true }))]);
    assert!(answer(&r[0]).contains("description of Patron"), "{}", r[0]);
}

/// The 0.4.34 review's blocker: a save's `stops_more` never names a private guardrail (its id, its name or its rule), a
/// private action or a private field to a caller that doesn't see private definitions, through propose_patch,
/// propose_change, propose_bundle and learn_run. Where a private guardrail stops the action it says "a private rule",
/// as a check does (B4). Asked with include_private by a caller that may (stdio), everything is said.
#[test]
fn a_saves_stops_more_never_names_what_is_private_to_a_caller_who_does_not_see_it() {
    let new_action = "action: close_engagement\ndescription: Close an engagement.\ninputs:\n  engagement: Engagement\n";
    let gate = json!({ "op": "add_constraint", "id": "EN-011", "name": "a day at most", "applies_to": "Engagement", "rule": "engagement.hours <= 24", "severity": "block", "rationale": "Nobody works more." });
    let with_key = |mut j: Json, k: &str, v: Json| {
        j[k] = v;
        j
    };
    let calls = || -> Vec<(&'static str, Json)> {
        vec![
            ("propose_patch", json!({ "op": "add_action", "action": "close_engagement", "description": "Close an engagement.", "inputs": { "engagement": "Engagement" }, "reason": "r" })),
            ("propose_patch", with_key(gate.clone(), "reason", json!("r"))),
            ("propose_change", json!({ "file": "actions/close_engagement.yaml", "content": new_action, "reason": "r" })),
            ("propose_bundle", json!({ "files": [{ "path": "actions/close_engagement.yaml", "content": new_action }], "reason": "r" })),
            ("learn_run", json!({ "run_name": "closing, 22 Dec", "run_at": "2026-12-22", "steps": [{ "n": 1, "action": "log_hours", "result": "Refused: too many hours" }], "claims": [with_key(gate.clone(), "evidence_step", json!(1))], "answers": { "by": "Dana", "confirmed": [1] }, "reason": "r" })),
        ]
    };
    for asked in [false, true] {
        for (tool, mut args) in calls() {
            if asked {
                args["include_private"] = json!(true);
            }
            // each in a space of its own: stdio may write
            let (_s, dir) = Scratch::fixture("stops-more");
            let r = tools(&dir, true, &[(tool, args.clone())]);
            let j: Json = serde_json::from_str(&answer(&r[0])).unwrap_or_else(|_| panic!("{} {}", tool, r[0]));
            let said: Vec<String> = j["stops_more"].as_array().unwrap_or_else(|| panic!("{} gave no stops_more: {}", tool, j)).iter().map(|l| l.as_str().unwrap().to_string()).collect();
            let all = r[0].to_string();
            if asked {
                assert!(said.iter().any(|l| l.contains("EN-009 (engagement.hourly_secret < 500)") || l.contains("bill_quietly")), "{} with include_private: {:?}", tool, said);
                continue;
            }
            assert!(leaks(&all).is_empty(), "{} shows {:?}: {:?}", tool, leaks(&all), said);
            for hidden in ["EN-009", "PT-007", "hourly_secret < 500", "(private) now stops", "(private) stops", "Once accepted, (private)"] {
                assert!(!all.contains(hidden), "{} shows {}: {:?}", tool, hidden, said);
            }
            // what it may read is still said, the private rule as a check says it
            assert!(said.iter().any(|l| l.contains("EN-001 (engagement.hours > 0) and a private rule pass") || l.contains("log_hours") && l.contains("EN-011 (engagement.hours <= 24)")), "{}: {:?}", tool, said);
        }
    }
}

/// 0.4.35: what a save may contradict never names what is private to a caller who doesn't see it. A kind of the private
/// Patron (Sponsor) quotes no parent (`parent_says`); a new description of `Engagement.hours` lists the shown guardrail
/// EN-001, whose words name hours (then an action and a metric that do), but neither Patron's own `hours` field nor the
/// private guardrail EN-009 (`see_also`).
/// Asked with include_private by a caller that may (stdio), both are said, rules first, each private one tagged.
#[test]
fn what_a_save_may_contradict_never_names_what_is_private_to_a_caller_who_does_not_see_it() {
    for asked in [false, true] {
        let (_s, dir) = Scratch::fixture("clash");
        fs::write(dir.join("types/sponsor.yaml"), "entity: Sponsor\nextends: Patron\ndescription: Someone who pays upfront.\n").unwrap();
        let patron = fs::read_to_string(dir.join("types/patron.yaml")).unwrap().replace("  vetted:", "  hours: { type: number, description: Hours a patron may book each week. }\n  vetted:");
        fs::write(dir.join("types/patron.yaml"), patron).unwrap();
        let rules = fs::read_to_string(dir.join("constraints.yaml")).unwrap().replace("    rule: engagement.hours > 0\n", "    rule: engagement.hours > 0\n    rationale: Logged hours are never below zero.\n").replace("    rule: engagement.hourly_secret < 500\n", "    rule: engagement.hourly_secret < 500\n    rationale: Past the cap the hours need a partner's yes.\n");
        fs::write(dir.join("constraints.yaml"), rules).unwrap();
        let mut kind = json!({ "op": "set_type_description", "type": "Sponsor", "text": "Someone who pays before the work starts.", "reason": "r" });
        let mut field = json!({ "op": "set_property_description", "type": "Engagement", "property": "hours", "text": "Hours worked, as the timesheet says.", "reason": "r" });
        if asked {
            kind["include_private"] = json!(true);
            field["include_private"] = json!(true);
        }
        let r = tools(&dir, true, &[("propose_patch", kind), ("propose_patch", field)]);
        let (a, b): (Json, Json) = (serde_json::from_str(&answer(&r[0])).unwrap_or_else(|_| panic!("{}", r[0])), serde_json::from_str(&answer(&r[1])).unwrap_or_else(|_| panic!("{}", r[1])));
        let seen: Vec<&str> = b["see_also"].as_array().unwrap_or_else(|| panic!("no see_also: {}", b)).iter().map(|i| i["item"].as_str().unwrap()).collect();
        if asked {
            assert_eq!(a["parent_says"][0]["entity"], "Patron", "{}", a);
            assert!(a["parent_says"][0]["says"].as_str().unwrap().contains("Someone who pays for the work."), "{}", a);
            // rules first: the two guardrails' words, then the field of the same name; each private one tagged, as `search`
            // tags them (0.4.35 review)
            assert_eq!(seen, vec!["guardrail EN-001", "guardrail EN-009", "Patron.hours"], "{}", b);
            assert!(b["see_also"][0].get("private").is_none() && b["see_also"][1]["private"].is_string() && b["see_also"][2]["private"].is_string(), "{}", b);
            assert!(a["parent_says"][0]["private"].is_string(), "{}", a);
            continue;
        }
        let all = format!("{}{}", r[0], r[1]);
        assert!(leaks(&all).is_empty(), "shows {:?}: {}", leaks(&all), all);
        assert!(a.get("parent_says").is_none() && !a["note"].as_str().unwrap_or("").contains("parent_says"), "{}", a);
        for hidden in ["Someone who pays for the work", "Hours a patron may book", "EN-009", "partner's yes"] {
            assert!(!all.contains(hidden), "shows {}: {}", hidden, all);
        }
        // what it may read is still said: a shown guardrail's words, then other descriptions
        assert_eq!(seen, vec!["guardrail EN-001", "action log_hours", "metric hours_logged"], "{}", b);
        assert_eq!(b["see_also"][0]["says"], "Logged hours are never below zero.", "{}", b);
    }
}

/// A space whose private field set `perks` (`gym_pass`) is included by the public entities Perkful and Visitor, with a
/// public field set `contact` that has one private field (`home_address`), and a public Badge whose words name the gym
/// pass.
fn perks_space(tag: &str) -> (Scratch, PathBuf) {
    let s = Scratch::new(tag);
    let top = s.write(&[
        ("acme/ontology.yaml", "name: acme\nversion: 0.1.0\nformat: 5\ndescription: Acme's staff.\n"),
        (
            "acme/fields/sets.yaml",
            "field_sets:\n  - field_set: perks\n    description: What staff get on top of pay.\n    private: true\n    properties:\n      gym_pass: { type: boolean, description: GXPRIVGYM the gym pass a member carries. }\n  - field_set: contact\n    description: How to reach someone.\n    properties:\n      phone: { type: string, description: A phone number. }\n      home_address: { type: string, description: GXPRIVHOME where they live., private: true }\n",
        ),
        ("acme/types/perkful.yaml", "entity: Perkful\ndescription: A member of staff.\nproperties:\n  perkful_id: { type: string, key: true, description: The id. }\nincludes: [perks, contact]\n"),
        ("acme/types/visitor.yaml", "entity: Visitor\ndescription: Someone who visits.\nproperties:\n  visitor_id: { type: string, key: true, description: The id. }\nincludes: [perks]\n"),
        ("acme/types/badge.yaml", "entity: Badge\ndescription: What a member of staff wears. Every badge prints the gym pass on its back.\nproperties:\n  badge_id: { type: string, key: true, description: The id. }\n"),
    ]);
    (s, top.join("acme"))
}

/// 0.4.35: a private field set's fields are private on every entity that includes it, so they never show through
/// one. Before, `PrivateSet` marked such a copy private only when the field set's own field said so: a caller who may
/// not read private items saw `gym_pass` and its words in `describe Perkful`, `search` found Perkful by it, and a
/// save naming the gym pass in Perkful's words listed Badge as a rule about `gym_pass`. A caller who may read private
/// items sees all of it, each copy tagged; a public field set with one private field works as before.
#[test]
fn a_private_field_sets_fields_never_show_through_the_entities_that_include_it() {
    let props = |j: &Json| -> Vec<(String, Option<String>)> { j["properties"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["private"].as_str().map(str::to_string))).collect() };
    let save = |asked: bool| {
        let mut a = json!({ "op": "set_type_description", "type": "Perkful", "text": "A member of staff; the gym pass comes with the job.", "reason": "r" });
        if asked {
            a["include_private"] = json!(true);
        }
        a
    };

    // a caller who may not read private items
    let (_s, dir) = perks_space("perks-hidden");
    let r = tools(&dir, true, &[("describe", json!({ "name": "Perkful" })), ("describe", json!({ "name": "Visitor" })), ("search", json!({ "query": "gym_pass" })), ("can_answer", json!({ "question": "who has a gym pass?" })), ("propose_patch", save(false))]);
    let perkful: Json = serde_json::from_str(&answer(&r[0])).unwrap_or_else(|_| panic!("{}", r[0]));
    assert_eq!(props(&perkful), vec![("perkful_id".to_string(), None), ("phone".to_string(), None)], "{}", perkful);
    assert_eq!(perkful["includes"], json!(["contact"]), "{}", perkful);
    let visitor: Json = serde_json::from_str(&answer(&r[1])).unwrap_or_else(|_| panic!("{}", r[1]));
    assert_eq!(props(&visitor), vec![("visitor_id".to_string(), None)], "{}", visitor);
    assert!(answer(&r[2]).starts_with("No matches for 'gym_pass'"), "{}", r[2]);
    let saved: Json = serde_json::from_str(&answer(&r[4])).unwrap_or_else(|_| panic!("{}", r[4]));
    assert_eq!(saved["ok"], true, "{}", saved);
    assert!(saved.get("see_also").is_none() && !saved["note"].as_str().unwrap_or("").contains("see_also"), "{}", saved);
    // the search's answer says the caller's own word back; nothing else names the field, its set or their words
    let all = format!("{}{}{}{}", r[0], r[1], r[3], r[4]);
    for hidden in ["gym_pass", "GXPRIVGYM", "perks", "home_address", "GXPRIVHOME"] {
        assert!(!all.contains(hidden), "shows {}: {}", hidden, all);
    }

    // a caller who may read them (stdio, asking with include_private): all of it, each private copy tagged
    let (_s2, dir) = perks_space("perks-shown");
    let r = tools(&dir, true, &[("describe", json!({ "name": "Perkful", "include_private": true })), ("search", json!({ "query": "gym_pass", "include_private": true })), ("propose_patch", save(true))]);
    let perkful: Json = serde_json::from_str(&answer(&r[0])).unwrap_or_else(|_| panic!("{}", r[0]));
    assert_eq!(
        props(&perkful),
        vec![
            ("perkful_id".to_string(), None),
            ("gym_pass".to_string(), Some("private, because the field set perks is".to_string())),
            ("phone".to_string(), None),
            ("home_address".to_string(), Some("private, because contact.home_address is".to_string())),
        ],
        "{}",
        perkful
    );
    assert!(answer(&r[0]).contains("GXPRIVGYM") && answer(&r[0]).contains("GXPRIVHOME"), "{}", r[0]);
    let found: Json = serde_json::from_str(&answer(&r[1])).unwrap_or_else(|_| panic!("{}", r[1]));
    let names: Vec<&str> = found.as_array().unwrap_or_else(|| panic!("{}", found)).iter().map(|h| h["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Perkful") && names.contains(&"perks"), "{}", found);
    let saved: Json = serde_json::from_str(&answer(&r[2])).unwrap_or_else(|_| panic!("{}", r[2]));
    let seen: Vec<(&str, Option<&str>)> = saved["see_also"].as_array().unwrap_or_else(|| panic!("no see_also: {}", saved)).iter().map(|i| (i["item"].as_str().unwrap(), i["private"].as_str())).collect();
    assert_eq!(seen, vec![("perks.gym_pass", Some("private, because the field set perks is")), ("Badge", None)], "{}", saved);
}

#[test]
fn propose_patch_and_propose_change_refuse_a_private_definition_and_turning_private_off_waits_for_a_person() {
    let (_s, dir) = Scratch::fixture("held");
    let patron = fs::read_to_string(dir.join("types/patron.yaml")).unwrap();
    let r = tools(
        &dir,
        true,
        &[
            ("propose_patch", json!({ "op": "set_type_description", "type": "Patron", "text": "A payer.", "reason": "r" })),
            ("propose_patch", json!({ "op": "set_private", "kind": "entity", "name": "Patron", "on": false, "reason": "r" })),
            ("propose_change", json!({ "file": "types/patron.yaml", "content": patron.replace("private: true\n", ""), "reason": "r" })),
            ("propose_change", json!({ "file": "private/glossary.yaml", "content": "terms: []\n", "reason": "r" })),
            ("propose_change", json!({ "file": "types/new.yaml", "content": "entity: Invoice\ndescription: A bill.\nproperties:\n  invoice_id: { type: string, key: true, description: id }\n  payer: { type: string, description: Who pays. }\nrelationships:\n  billed_to: { to: Patron, cardinality: many-to-one, description: Who pays. }\n", "reason": "r" })),
        ],
    );
    assert_eq!(answer(&r[0]), not_shown("Patron"));
    assert_eq!(answer(&r[1]), not_shown("Patron"));
    for x in &r[2..4] {
        assert!(answer(x).contains("holds a private definition. Change it with propose_patch"), "{}", x);
    }
    assert_eq!(answer(&r[4]), not_shown("Patron"), "a new file that names a private entity is refused too");
    assert_eq!(fs::read_to_string(dir.join("types/patron.yaml")).unwrap(), patron, "nothing was written");

    // turning private on follows the server's mode (written here); off always waits for a person
    let r = tools(
        &dir,
        true,
        &[
            ("propose_patch", json!({ "op": "set_private", "kind": "entity", "name": "Preference", "on": true, "reason": "r" })),
            ("propose_patch", json!({ "op": "set_private", "kind": "entity", "name": "Patron", "on": false, "reason": "r", "include_private": true })),
            ("propose_change", json!({ "file": "types/patron.yaml", "content": patron.replace("private: true\n", ""), "reason": "r", "include_private": true })),
        ],
    );
    let on: Json = serde_json::from_str(&answer(&r[0])).unwrap();
    assert_eq!(on["written"], true, "{}", on);
    assert!(fs::read_to_string(dir.join("types/preference.yaml")).unwrap().contains("private: true"));
    for x in &r[1..] {
        let j: Json = serde_json::from_str(&answer(x)).unwrap_or_else(|_| panic!("{}", x));
        assert_eq!(j["written"], false, "{}", j);
        assert!(j["queued"].is_string(), "{}", j);
        assert!(j["note"].as_str().unwrap().contains("only a person turns private off"), "{}", j);
    }
    assert_eq!(fs::read_to_string(dir.join("types/patron.yaml")).unwrap(), patron, "still private until a person accepts");
}

#[test]
fn e041_a_shared_file_may_not_need_private_and_the_space_without_private_compiles() {
    let s = Scratch::new("e041");
    let dir = s.write(&[
        ("ontology.yaml", "name: c\nversion: 0.1.0\nformat: 5\n"),
        ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\nrelationships:\n  client: { to: Client, cardinality: many-to-one, description: Who pays. }\n"),
        ("private/types/client.yaml", "entity: Client\ndescription: Who pays.\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
    ]);
    let j = cli_json(&dir, &["validate"]);
    let e041: Vec<&Json> = j["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "E041").collect();
    assert_eq!(e041.len(), 1, "{}", j);
    assert_eq!(e041[0]["message"], "types/engagement.yaml links to Client, which lives in private/ and is not shared, so the shared copy would not compile. Move Engagement to private/ too, or move Client out and mark it `private: true`.");
    // the fixture: nothing shared needs private/, so the space without it compiles
    let (_t, fixture) = Scratch::fixture("e041b");
    assert!(cli_json(&fixture, &["validate"])["diagnostics"].as_array().unwrap().iter().all(|d| d["code"] != "E041"));
    fs::remove_dir_all(fixture.join("private")).unwrap();
    assert_eq!(cli_json(&fixture, &["validate"])["ok"], true);
}

/// A source in a shared file may name the files private definitions are written in, saved perhaps before there were
/// any: none of them is read as rows, for anybody. What is in `private/` and is no definition is read as before.
#[test]
fn a_source_never_reads_a_private_definitions_file_as_rows() {
    let s = Scratch::new("as-rows");
    let entity = |name: &str, connection: &str, table: &str| (format!("types/{}.yaml", name.to_lowercase()), format!("entity: {name}\ndescription: Rows of a file.\nproperties:\n  id: {{ type: string, key: true, description: id }}\nsource: {{ connection: {connection}, table: \"{table}\", key: id }}\n"));
    let made = [
        entity("ByName", "kept", "glossary.yaml"),
        entity("ByPattern", "kept", "*.yaml"),
        entity("ByAll", "kept", "*"),
        entity("ByTwoStars", "whole", "**/*"),
        entity("ByLink", "linked", "words.csv"),
        entity("ByNote", "notes", "*"),
        entity("Fee", "rows", "fees"),
    ];
    let mut files: Vec<(&str, &str)> = vec![
        ("ontology.yaml", "name: c\nversion: 0.1.0\nformat: 5\n"),
        // (its first line makes it a note with front matter, were it read as one)
        ("private/glossary.yaml", "---\nterms:\n  - term: school run\n    means: Mondays are NIGHTFALL.\n---\n"),
        ("types/patron.yaml", "entity: Patron\nprivate: true\ndescription: MOONLIGHT pays.\nproperties:\n  patron_id: { type: string, key: true, description: id }\n"),
        ("private/data/fees.csv", "id\nfee-1\n"),
        ("sources/kept.yaml", "connection: kept\nkind: csv\npath: private\n"),
        ("sources/whole.yaml", "connection: whole\nkind: csv\npath: .\n"),
        ("sources/linked.yaml", "connection: linked\nkind: csv\npath: data\n"),
        ("sources/notes.yaml", "connection: notes\nkind: markdown\npath: private\nkey_from: filename\n"),
        ("sources/rows.yaml", "connection: rows\nkind: csv\npath: private/data\n"),
        ("data/other.csv", "id\n"),
    ];
    files.extend(made.iter().map(|(p, t)| (p.as_str(), t.as_str())));
    let dir = s.write(&files);
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("private/glossary.yaml"), dir.join("data/words.csv")).unwrap();
    let names = ["ByName", "ByPattern", "ByAll", "ByTwoStars", "ByLink", "ByNote"];
    let mut calls: Vec<(&str, Json)> = Vec::new();
    for n in names {
        calls.push(("instances", json!({ "type": n })));
        calls.push(("where_is", json!({ "type": n })));
        #[cfg(feature = "duckdb")]
        calls.push(("query", json!({ "sql": format!("SELECT * FROM \"{}\"", n) })));
    }
    calls.push(("instances", json!({ "type": "Fee" })));
    #[cfg(feature = "duckdb")]
    calls.push(("query", json!({ "sql": "SELECT * FROM \"Fee\"" })));
    let replies = tools(&dir, false, &calls);
    for ((tool, args), r) in calls.iter().zip(&replies) {
        let t = r.to_string();
        assert!(!["school run", "NIGHTFALL", "MOONLIGHT"].iter().any(|w| t.contains(w)), "{} {}: {}", tool, args, t);
        // (the one that names the file itself says so; where a link leads is nobody's to read)
        assert!(args.to_string().contains("ByName") || !t.contains("glossary"), "{} {}: {}", tool, args, t);
        if args.to_string().contains("Fee") {
            assert!(t.contains("fee-1"), "rows in private/ are rows: {}", t);
        }
    }
    let said = cli_json(&dir, &["validate"]);
    let w132: Vec<&str> = said["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W132").filter_map(|d| d["message"].as_str()).collect();
    assert!(w132.iter().any(|m| m.contains("source `linked` names a .yaml file, which is not read here: it holds definitions, maybe private ones")) || cfg!(not(unix)), "{:?}", w132);
    assert!(w132.iter().any(|m| m.contains("source `kept` names a .yaml file")), "{:?}", w132);
}

#[test]
fn a_private_definitions_grade_is_in_private_trust_yaml_and_nowhere_in_trust_yaml() {
    let (_s, dir) = Scratch::fixture("trust");
    for (name, kind) in [("Patron", "entity"), ("Engagement", "entity"), ("bill_quietly", "action"), ("log_hours", "action")] {
        let o = run(&dir, &["trust", "accept", name, "--kind", kind, "--by", "Sam"]);
        assert!(o.status.success(), "{}: {}", name, out_text(&o));
    }
    let shared = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    let private = fs::read_to_string(dir.join("private/trust.yaml")).unwrap();
    assert!(shared.contains("Engagement") && shared.contains("log_hours"), "{}", shared);
    assert!(!shared.contains("Patron") && !shared.contains("bill_quietly"), "{}", shared);
    assert!(private.contains("Patron") && private.contains("bill_quietly") && !private.contains("Engagement"), "{}", private);
    // both are read back: the grades hold, and the space still validates; the list names a
    // private definition only with --include-private (0.4.0 review, S6)
    let list = cli_json(&dir, &["trust", "--include-private"]);
    let accepted = |n: &str| list["items"].as_array().unwrap().iter().any(|i| i["name"] == n && i["grade"] == "accepted");
    assert!(accepted("Patron") && accepted("Engagement"), "{}", list);
    let shown = cli_json(&dir, &["trust"]);
    assert!(shown["items"].as_array().unwrap().iter().any(|i| i["name"] == "Engagement") && !shown.to_string().contains("Patron") && !shown.to_string().contains("bill_quietly"), "{}", shown);
    assert_eq!(cli_json(&dir, &["validate"])["ok"], true);
}

/// An answer's text without the strings the caller sent: what is left is what the answer adds.
fn without_own_words(text: &str, args: &Json) -> String {
    let mut own: Vec<String> = Vec::new();
    for (k, v) in args.as_object().into_iter().flatten() {
        own.extend(v.as_str().map(str::to_string));
        if matches!(k.as_str(), "inputs" | "kinds" | "metrics") {
            own.extend(v.as_object().into_iter().flat_map(|m| m.values()).filter_map(|x| x.as_str().map(str::to_string)));
        }
    }
    own.sort_by_key(|w| std::cmp::Reverse(w.len()));
    own.iter().filter(|w| !w.trim().is_empty()).fold(text.to_string(), |t, w| t.replace(w.as_str(), ""))
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").current_dir(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn a_new_history_ignores_private_and_a_push_carries_none_of_its_files() {
    if !has_git() {
        return;
    }
    let (s, dir) = Scratch::fixture("git");
    // a server that takes writes starts the space's history by itself
    let mut child = bin().args(["mcp", "--allow-edit", "--no-examples", "--dir"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(dir.join(".git").exists(), "history started");
    let ignore = fs::read_to_string(dir.join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l.trim() == "/private/"), "{}", ignore);
    let files = git(&dir, &["ls-files"]);
    assert!(!files.lines().any(|f| f.starts_with("private/")) && files.contains("types/patron.yaml"), "{}", files);
    // a grade of a private definition, written later, stays out of the history too
    assert!(run(&dir, &["trust", "accept", "Patron", "--kind", "entity", "--by", "Sam"]).status.success());
    assert!(dir.join("private/trust.yaml").exists());
    let bare = s.0.join("remote.git");
    Command::new("git").args(["init", "-q", "--bare"]).arg(&bare).output().unwrap();
    git(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
    Command::new("git").current_dir(&dir).args(["push", "-q", "origin", "HEAD:main"]).output().unwrap();
    let pushed = git(&bare, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(pushed.contains("types/patron.yaml"), "{}", pushed);
    assert!(!pushed.lines().any(|f| f.starts_with("private/")), "{}", pushed);
    // with a remote, W161 names each `private: true` definition a push carries
    let w161 = cli_json(&dir, &["validate"])["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W161").count();
    assert!(w161 >= 1);
    // and none about private/ itself: a history Lorefile started ignores it (#34)
    assert!(private_w161(&dir).is_empty(), "{:?}", private_w161(&dir));
}

// ---------------- W161 asks git about private/ (#34) ----------------

/// Sam's space: an engagement shared, a client and a word kept in `private/`. Nothing in it says
/// `private: true`, so the only W161 it can get is about the folder.
fn sam_space(dir: &Path, format: u32) {
    let files: [(&str, String); 4] = [
        ("ontology.yaml", format!("name: sam\nversion: 0.1.0\nformat: {}\ndescription: A consultant's space.\n", format)),
        ("types/engagement.yaml", "entity: Engagement\ndescription: A piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: The engagement. }\n".to_string()),
        ("private/types/client.yaml", "entity: Client\ndescription: Who pays.\nproperties:\n  client_id: { type: string, key: true, description: The client. }\n".to_string()),
        ("private/glossary.yaml", "terms:\n  - { term: school run, means: Engagement, description: The afternoon pick-up. }\n".to_string()),
    ];
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

/// A repository made by hand at `top` (no `.gitignore`), with a bare repository as `origin`
/// when `remote` says so.
fn hand_repo(s: &Scratch, top: &Path, remote: bool) {
    fs::create_dir_all(top).unwrap();
    git(top, &["init", "-q"]);
    if remote {
        let bare = s.0.join("origin.git");
        Command::new("git").args(["init", "-q", "--bare"]).arg(&bare).output().unwrap();
        git(top, &["remote", "add", "origin", bare.to_str().unwrap()]);
    }
}

/// `git add` these paths and commit them, as Sam.
fn commit(top: &Path, paths: &[&str]) {
    let mut add = vec!["add", "--"];
    add.extend(paths);
    git(top, &add);
    git(top, &["-c", "user.name=Sam", "-c", "user.email=sam@example.invalid", "commit", "-q", "-m", "files"]);
}

/// The W161 lines about files under `private/` that `validate` gives, as (message, file).
fn private_w161(dir: &Path) -> Vec<(String, String)> {
    cli_json(dir, &["validate"])["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "W161" && d["message"].as_str().is_some_and(|m| m.starts_with("private/")))
        .map(|d| (d["message"].as_str().unwrap().to_string(), d["file"].as_str().unwrap_or("").to_string()))
        .collect()
}

#[test]
fn w161_names_private_files_git_tracks() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-tracked");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "one warning for the space: {:?}", w);
    assert_eq!(w[0].0, "private/ is meant to stay on this computer, but git tracks 2 files in it (private/glossary.yaml, private/types/client.yaml), so a push carries them. In this space's folder: add the line /private/ to .gitignore, run `git rm -r --cached private`, and commit. What was pushed before stays in the remote's history.");
    assert_eq!(w[0].1, "private/glossary.yaml");
    let all: Vec<Json> = cli_json(&dir, &["validate"])["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W161").cloned().collect();
    assert_eq!(all.len(), 1, "nothing in the space says private: true: {:?}", all);
    assert_eq!(all[0]["level"], "warning");
}

#[test]
fn w161_names_private_files_git_does_not_ignore() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-untracked");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    commit(&dir, &["ontology.yaml", "types"]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "{:?}", w);
    assert_eq!(w[0].0, "private/ is meant to stay on this computer, but git does not ignore 2 files in it (private/glossary.yaml, private/types/client.yaml), so the next commit and push carry them. Add the line /private/ to the .gitignore in this space's folder.");
    assert_eq!(w[0].1, "private/glossary.yaml");
}

#[test]
fn w161_is_silent_when_private_is_ignored() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-ignored");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    fs::write(dir.join(".gitignore"), "/private/\n").unwrap();
    commit(&dir, &["."]);
    assert!(!git(&dir, &["ls-files"]).contains("private/"), "ignored, so never committed");
    assert!(private_w161(&dir).is_empty(), "{:?}", private_w161(&dir));
    let o = run(&dir, &["validate"]);
    assert!(o.status.success() && !out_text(&o).contains("W161"), "{}", out_text(&o));
}

#[test]
fn w161_still_fires_for_a_file_tracked_before_the_ignore_line() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-late-ignore");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    // the line added after the files were committed: they are still tracked, and pushed
    fs::write(dir.join(".gitignore"), "/private/\n").unwrap();
    commit(&dir, &[".gitignore"]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].0.starts_with("private/ is meant to stay on this computer, but git tracks 2 files in it ("), "{}", w[0].0);
    assert!(w[0].0.contains("`git rm -r --cached private`"), "{}", w[0].0);
}

#[test]
fn w161_counts_tracked_and_untracked_together() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-both");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    fs::write(dir.join("private/notes.txt"), "call back on Tuesday\n").unwrap();
    hand_repo(&s, &dir, true);
    commit(&dir, &["ontology.yaml", "types", "private/glossary.yaml"]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].0.starts_with("private/ is meant to stay on this computer, but git tracks 1 file in it (private/glossary.yaml), and the next commit would add 2 more, so a push carries it."), "{}", w[0].0);
    assert_eq!(w[0].1, "private/glossary.yaml");
}

#[test]
fn w161_names_three_files_and_counts_the_rest() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-five");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    fs::write(dir.join("private/a b.txt"), "x\n").unwrap();
    fs::write(dir.join("private/ändern.txt"), "x\n").unwrap();
    fs::write(dir.join("private/zz.txt"), "x\n").unwrap();
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "{:?}", w);
    // sorted as git's bytes sort: names with a space or a non-ASCII letter come back whole
    assert!(w[0].0.starts_with("private/ is meant to stay on this computer, but git tracks 5 files in it (private/a b.txt, private/glossary.yaml, private/types/client.yaml, and 2 more), so a push carries them."), "{}", w[0].0);
    assert_eq!(w[0].1, "private/a b.txt");
    // the fifth, past the three named, comes back whole on the Share screen's list
    let tracked = git(&dir, &["-c", "core.quotepath=false", "ls-files", "private"]);
    assert!(tracked.contains("private/ändern.txt"), "{}", tracked);
}

#[test]
fn w161_private_folder_is_silent_without_a_remote() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-noremote");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, false);
    commit(&dir, &["."]);
    assert!(git(&dir, &["ls-files"]).contains("private/glossary.yaml"));
    assert!(private_w161(&dir).is_empty(), "{:?}", private_w161(&dir));
}

#[test]
fn w161_private_folder_is_silent_deep_inside_another_repository() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-deep");
    let top = s.0.join("project");
    let dir = top.join("a/b/space");
    sam_space(&dir, 5);
    hand_repo(&s, &top, true);
    commit(&top, &["."]);
    assert!(git(&top, &["ls-files"]).contains("a/b/space/private/glossary.yaml"));
    // that project's own git shares it, not Share: today's rule for W161 (decision 4)
    assert!(private_w161(&dir).is_empty(), "{:?}", private_w161(&dir));
}

#[test]
fn w161_private_folder_in_a_folder_of_spaces() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-spaces");
    let top = s.0.join("spaces");
    let dir = top.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &top, true);
    commit(&top, &["."]);
    let w = private_w161(&dir);
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].0.contains("(private/glossary.yaml, private/types/client.yaml)"), "paths read from the space: {}", w[0].0);
    assert_eq!(w[0].1, "private/glossary.yaml");
}

#[test]
fn w161_private_folder_is_silent_for_format_4() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-format4");
    let dir = s.0.join("sam");
    sam_space(&dir, 4);
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    assert!(private_w161(&dir).is_empty(), "{:?}", private_w161(&dir));
}

/// A folder someone sent can carry a `.git/config` whose `core.fsmonitor` names a program, and
/// `git ls-files` runs it. Here the program only writes a line to a marker file in the scratch
/// folder. `validate` and `summary` must never run it, and each validate asks git about
/// `private/` once (sec B1).
#[cfg(unix)]
#[test]
fn w161_runs_no_program_the_folders_git_config_names_and_asks_git_once() {
    use std::os::unix::fs::PermissionsExt;
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-fsmonitor");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    let marker = s.0.join("MARK");
    let hook = s.0.join("mark.sh");
    fs::write(&hook, format!("#!/bin/sh\necho \"ran $1\" >> '{}'\n", marker.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    git(&dir, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
    // the folder is set up as the review found it: plain git runs the program
    git(&dir, &["ls-files", "--cached", "--others", "--exclude-standard", "--", "private"]);
    assert!(marker.exists(), "plain git runs the folder's core.fsmonitor");
    fs::remove_file(&marker).unwrap();

    // a git in front of the real one that writes down each question, then asks the real git
    let real = Command::new("sh").args(["-c", "command -v git"]).output().unwrap();
    let real = String::from_utf8_lossy(&real.stdout).trim().to_string();
    let shim = s.0.join("bin");
    fs::create_dir_all(&shim).unwrap();
    let log = s.0.join("asked.log");
    fs::write(shim.join("git"), format!("#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n", log.display(), real)).unwrap();
    fs::set_permissions(shim.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", shim.display(), std::env::var("PATH").unwrap_or_default());
    let ls_files = || fs::read_to_string(&log).unwrap_or_default().lines().filter(|l| l.contains("ls-files")).map(str::to_string).collect::<Vec<_>>();

    let o = bin().args(["validate", "--json", "--no-examples", "--dir"]).arg(&dir).env("PATH", &path).output().unwrap();
    let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", out_text(&o)));
    let w: Vec<&Json> = j["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W161").collect();
    assert_eq!(w.len(), 1, "W161 still names the files: {:?}", w);
    assert!(w[0]["message"].as_str().unwrap().contains("(private/glossary.yaml, private/types/client.yaml)"), "{}", w[0]);
    assert!(!marker.exists(), "validate ran the folder's program: {}", fs::read_to_string(&marker).unwrap_or_default());
    let asked = ls_files();
    if builtin_history() {
        // the built-in reads the index itself: no git program is asked anything (#54)
        assert!(fs::read_to_string(&log).unwrap_or_default().is_empty(), "the built-in ran git: {}", fs::read_to_string(&log).unwrap_or_default());
    } else {
        assert_eq!(asked.len(), 1, "one question about private/ per validate: {:?}", asked);
        assert!(asked[0].contains("-c core.fsmonitor=false -c core.untrackedCache=false"), "{}", asked[0]);
    }

    let o = bin().args(["summary", "--no-examples", "--dir"]).arg(&dir).env("PATH", &path).output().unwrap();
    assert!(o.status.success(), "{}", out_text(&o));
    assert!(!marker.exists(), "summary ran the folder's program: {}", fs::read_to_string(&marker).unwrap_or_default());
    assert!(ls_files().iter().all(|l| l.contains("-c core.fsmonitor=false")), "{:?}", ls_files());
}

/// Which history backend the library runs in this test build (#54): the built-in with the
/// `git-builtin` feature, unless the test-only `test-history` build was told `LOREFILE_HISTORY=shell`.
fn builtin_history() -> bool {
    let shell = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell");
    cfg!(feature = "git-builtin") && !shell
}

#[test]
fn a_caller_who_does_not_see_private_gets_no_file_name() {
    if !has_git() {
        return;
    }
    let s = Scratch::new("w161-library");
    let dir = s.0.join("sam");
    sam_space(&dir, 5);
    hand_repo(&s, &dir, true);
    commit(&dir, &["."]);
    let space = lorefile::Space::load(&dir).unwrap();
    // without include_private(): the code and level, never the files' names
    let held = space.validate();
    let w161: Vec<&lorefile::Diagnostic> = held.diagnostics().iter().filter(|d| d.code == "W161").collect();
    assert_eq!(w161.len(), 1, "{:?}", held.diagnostics());
    assert_eq!(w161[0].message, "A private definition has a warning; ask the owner.");
    assert_eq!(w161[0].level, lorefile::Level::Warning);
    let text = serde_json::to_string(held.diagnostics()).unwrap();
    assert!(!text.contains("glossary.yaml") && !text.contains("client.yaml"), "{}", text);
    // with it: the whole sentence
    let shown = space.include_private().validate();
    let w161: Vec<&lorefile::Diagnostic> = shown.diagnostics().iter().filter(|d| d.code == "W161").collect();
    assert_eq!(w161.len(), 1);
    assert!(w161[0].message.starts_with("private/ is meant to stay on this computer, but git tracks 2 files in it (private/glossary.yaml, private/types/client.yaml)"), "{}", w161[0].message);
    assert_eq!(w161[0].file, "private/glossary.yaml");
}

// ---------------- the verdict test ----------------

#[derive(serde::Deserialize)]
struct PinFile {
    space: String,
    now: String,
    checks: Vec<Pin>,
}

#[derive(serde::Deserialize)]
struct Pin {
    pin: String,
    action: String,
    inputs: Vec<String>,
}

/// A check's verdict and what it ran, failed and could not work out, by id.
fn outcome(dir: &Path, now: &str, p: &Pin, include_private: bool) -> (String, Vec<String>, Vec<String>, Vec<String>) {
    let mut cmd = bin();
    cmd.env("LOREFILE_NOW", now).args(["--json", "check", &p.action]).args(&p.inputs).args(["--no-examples", "--dir"]).arg(dir);
    if include_private {
        cmd.arg("--include-private");
    }
    let o = cmd.output().unwrap();
    let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}: {}", p.pin, out_text(&o)));
    let ids = |keep: &dyn Fn(&Json) -> bool| -> Vec<String> {
        let mut v: Vec<String> = j["results"].as_array().into_iter().flatten().filter(|r| keep(r)).filter_map(|r| r["id"].as_str().map(String::from)).collect();
        v.sort();
        v.dedup();
        v
    };
    (j["verdict"].as_str().unwrap_or("?").to_string(), ids(&|_| true), ids(&|r| r["passed"] == false && r["error"].is_null()), ids(&|r| !r["error"].is_null()))
}

/// The file in `dir` that defines `entity: <name>` (alone or in a list), and the line to write
/// `private: true` after, with its indent.
fn entity_file(dir: &Path, name: &str) -> Option<(PathBuf, usize, String)> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if !p.file_name().is_some_and(|n| n == ".lorefile" || n == "private" || n == "uses") {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "yaml" || x == "yml") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    for f in files {
        let text = fs::read_to_string(&f).unwrap_or_default();
        for (i, l) in text.lines().enumerate() {
            let t = l.trim_start_matches([' ', '-']).trim_start();
            if t.strip_prefix("entity:").map(|v| v.trim().trim_matches(['"', '\'']) == name).unwrap_or(false) {
                let indent = l.len() - t.len();
                return Some((f, i, " ".repeat(indent)));
            }
        }
    }
    None
}

/// The first entity a pinned action takes that the space defines itself.
fn entity_of(dir: &Path, now: &str, action: &str) -> Option<String> {
    let o = bin().env("LOREFILE_NOW", now).args(["--json", "describe", action, "--include-private", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&o.stdout).ok()?;
    let inputs = j["input_kinds"].as_object()?;
    inputs.values().flat_map(|v| v["entities"].as_array().cloned().unwrap_or_default()).filter_map(|e| e.as_str().map(String::from)).find(|e| entity_file(dir, e).is_some())
}

#[test]
fn every_pinned_verdict_is_the_same_with_a_definition_public_private_by_key_and_private_by_folder() {
    let mut pins: Vec<PathBuf> = fs::read_dir(root().join("tests/fixtures/verdicts")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "yaml")).collect();
    pins.sort();
    let mut checked = 0;
    let mut differ: Vec<String> = Vec::new();
    for path in pins {
        let f: PinFile = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let space = root().join(&f.space);
        // the space's folder and the folders beside it (a base it uses), copied twice
        let s = Scratch::new("verdict");
        let parent = space.parent().unwrap();
        let name = space.file_name().unwrap();
        for variant in ["key", "folder"] {
            copy_dir(&space, &s.0.join(variant).join(name));
            for e in fs::read_dir(parent).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() && p != space && p.join("ontology.yaml").exists() && !s.0.join(variant).join(e.file_name()).exists() {
                    copy_dir(&p, &s.0.join(variant).join(e.file_name()));
                }
            }
        }
        let (by_key, by_folder) = (s.0.join("key").join(name), s.0.join("folder").join(name));
        for p in &f.checks {
            let Some(entity) = entity_of(&space, &f.now, &p.action) else { continue };
            // private by key: `private: true` on the entity, in its own file
            if let Some((file, line, indent)) = entity_file(&by_key, &entity) {
                let text = fs::read_to_string(&file).unwrap();
                if !text.contains("private: true") {
                    let mut lines: Vec<String> = text.lines().map(String::from).collect();
                    lines.insert(line + 1, format!("{}private: true", indent));
                    fs::write(&file, lines.join("\n") + "\n").unwrap();
                }
            }
            // private by folder: the entity's file moved under private/
            if let Some((file, _, _)) = entity_file(&by_folder, &entity) {
                let rel = file.strip_prefix(&by_folder).unwrap().to_path_buf();
                let to = by_folder.join("private").join(&rel);
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::rename(&file, &to).unwrap();
            }
            let public = outcome(&space, &f.now, p, false);
            for (variant, dir) in [("by key", &by_key), ("by folder", &by_folder)] {
                for include in [false, true] {
                    let got = outcome(dir, &f.now, p, include);
                    if got != public {
                        differ.push(format!("{} ({} private {}{}): {:?} became {:?}", p.pin, entity, variant, if include { ", include_private" } else { "" }, public, got));
                    }
                }
            }
            checked += 1;
        }
    }
    assert!(checked >= 20, "only {} pinned checks were tried", checked);
    assert!(differ.is_empty(), "private changed a verdict:\n{}", differ.join("\n"));
}

// ---------------- M2: who may pass include_private, over HTTP ----------------

const TOKEN: &str = "private-test-login-token-0123456789abcdefghij";
const AGENT: &str = "private-test-agent-token-0123456789abcdefghij";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const LOOPBACK: &str = "http://127.0.0.1:33418/callback";
const OTTER: &str = "quiet-otter.example";
const PORT: u16 = 7741;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let mut child = bin()
        .args(["serve", "--no-examples", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--token", TOKEN])
        .env_remove("LOREFILE_TOKEN")
        .env_remove("LOREFILE_PUBLIC_URL")
        .env("LOREFILE_AGENT_TOKEN", AGENT)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || for _ in std::io::BufReader::new(err).lines().map_while(Result::ok) {});
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}
impl Resp {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({}): {} {}", e, self.status, self.body))
    }
}

fn dechunk(body: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), body);
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    out
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: 127.0.0.1:{}\r\n", port));
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).trim_end().to_string();
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&bytes[at..]) } else { bytes[at..].to_vec() };
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    Resp { status, head, body: String::from_utf8_lossy(&body).into_owned() }
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn tunnel() -> Vec<(&'static str, &'static str)> {
    vec![("Host", OTTER), ("X-Forwarded-Proto", "https")]
}

fn page_cookie(port: u16) -> String {
    let r = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    assert_eq!(r.status, 200, "sign-in: {}", r.body);
    r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string()
}

/// Register, approve from the page, exchange: a working access token for `resource`.
fn connection_token(port: u16, resource: &str) -> String {
    let mut h = tunnel();
    h.push(("Content-Type", "application/json"));
    let body = json!({ "client_name": "Test client", "redirect_uris": [LOOPBACK], "grant_types": ["authorization_code", "refresh_token"], "token_endpoint_auth_method": "none" }).to_string();
    let client = http(port, "POST", "/oauth/register", &h, &body).json()["client_id"].as_str().unwrap().to_string();
    let q = format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state=st&scope={}&resource={}", client, enc(LOOPBACK), CHALLENGE, enc("lorefile:read lorefile:propose"), enc(resource));
    let page = http(port, "GET", &q, &tunnel(), "");
    let id = page.body.split("name=\"request\" value=\"").nth(1).map(|s| s.split('"').next().unwrap().to_string()).unwrap();
    let cookie = page_cookie(port);
    let origin = format!("https://{}", OTTER);
    let mut h = tunnel();
    h.extend([("Content-Type", "application/x-www-form-urlencoded"), ("Origin", origin.as_str()), ("Cookie", cookie.as_str())]);
    let r = http(port, "POST", "/oauth/authorize", &h, &format!("request={}&decision=allow&propose=on", id));
    assert_eq!(r.status, 302, "{}", r.body);
    let loc = r.header("Location").unwrap();
    let code = loc.split_once('?').unwrap().1.split('&').find_map(|p| p.strip_prefix("code=")).unwrap().to_string();
    let mut h = tunnel();
    h.push(("Content-Type", "application/x-www-form-urlencoded"));
    let t = http(port, "POST", "/oauth/token", &h, &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}", code, enc(LOOPBACK), client, VERIFIER, enc(resource)));
    assert_eq!(t.status, 200, "{}", t.body);
    t.json()["access_token"].as_str().unwrap().to_string()
}

/// `tools/call` over HTTP with a bearer token: the reply's content items.
fn http_tool(port: u16, bearer: &str, tunnelled: bool, tool: &str, args: Json) -> Vec<String> {
    let auth = format!("Bearer {}", bearer);
    let mut h: Vec<(&str, &str)> = if tunnelled { tunnel() } else { vec![] };
    h.extend([("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")]);
    let r = http(port, "POST", "/mcp", &h, &call(1, tool, args).to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["result"]["content"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect()
}

#[test]
fn an_oauth_connection_gets_the_public_answer_and_a_note_until_a_person_switches_it_on() {
    let (_s, dir) = Scratch::fixture("oauth");
    let _srv = serve(&dir, PORT);
    let resource = format!("https://{}/mcp", OTTER);
    let access = connection_token(PORT, &resource);
    let ask = json!({ "include_private": true });
    // the switch is off: the public answer, and the note
    let got = http_tool(PORT, &access, true, "summary", ask.clone());
    assert!(!got[0].contains("Patron") && got[0].contains("Not shown: "), "{:?}", got);
    assert_eq!(got.len(), 2, "{:?}", got);
    assert!(got[1].starts_with("include_private is not allowed on this connection"), "{:?}", got);
    let got = http_tool(PORT, &access, true, "describe", json!({ "name": "Patron", "include_private": true }));
    // the unknown answer and its hint (#36), then the note
    assert!(got[0].starts_with("Nothing named 'Patron'.") && got[0].ends_with(MAYBE_PRIVATE), "{:?}", got);
    assert!(got.len() == 2 && got[1].starts_with("include_private is not allowed on this connection"), "{:?}", got);
    // without the argument: the public answer and no note
    let got = http_tool(PORT, &access, true, "summary", json!({}));
    assert_eq!(got.len(), 1, "{:?}", got);
    // the agent token may pass it (M2)
    let got = http_tool(PORT, AGENT, false, "summary", ask.clone());
    assert!(got[0].contains("Patron") && got.len() == 1, "{:?}", got);
    // Settings › Connections: a person switches on "May read private definitions"
    let login = format!("Bearer {}", TOKEN);
    let list = http(PORT, "GET", "/api/oauth/connections", &[("Authorization", login.as_str())], "").json();
    let conn = list["connections"][0].clone();
    assert_eq!(conn["private"], false, "{}", list);
    let cid = conn["id"].as_str().unwrap().to_string();
    // an agent's token can't switch it
    let agent = format!("Bearer {}", AGENT);
    let r = http(PORT, "POST", &format!("/api/oauth/connections/{}/private", cid), &[("Authorization", agent.as_str()), ("Content-Type", "application/json")], &json!({ "private": true }).to_string());
    assert!(r.status == 401 || r.status == 403, "{} {}", r.status, r.body);
    let cookie = page_cookie(PORT);
    let r = http(PORT, "POST", &format!("/api/oauth/connections/{}/private", cid), &[("Cookie", cookie.as_str()), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &json!({ "private": true }).to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["connections"][0]["private"], true);
    let got = http_tool(PORT, &access, true, "summary", ask);
    assert!(got[0].contains("Patron") && got.len() == 1, "{:?}", got);
}

#[test]
fn the_cli_leaves_private_out_unless_asked_and_validate_names_it_for_the_owner() {
    let dir = root().join("tests/fixtures/private");
    for args in [vec!["summary"], vec!["search", "patron"], vec!["describe", "Engagement"], vec!["rules", "log_hours"], vec!["instances", "Engagement"]] {
        let o = run(&dir, &args);
        assert!(leaks(&out_text(&o)).is_empty(), "{:?}: {}", args, out_text(&o));
    }
    let o = run(&dir, &["describe", "Patron"]);
    let said = out_text(&o);
    assert!(!o.status.success() && said.contains("nothing named `Patron`") && said.trim_end().ends_with(MAYBE_PRIVATE_CLI) && !said.contains("is private here"), "{}", said);
    assert!(out_text(&run(&dir, &["summary", "--include-private"])).contains("Patron"));
    // the space's own errors and warnings name private things: their reader is the owner
    let v = cli_json(&dir, &["validate"]);
    let w162: Vec<&Json> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W162").collect();
    assert_eq!(w162.len(), 1, "{}", v);
    assert!(w162[0]["message"].as_str().unwrap().contains("input `payer` takes Patron"), "{}", v);
    assert_eq!(v["ok"], true);
}

// ---------------- R1 (re-check of #27): a connection that may not read private definitions ----------------

const PORT_HELD: u16 = 7748;

/// The review's space: Engagement in a CSV file with a private `quokkarate`, and a private Patron.
fn books_space(s: &Scratch) -> PathBuf {
    s.write(&[
        ("books/ontology.yaml", "name: books\nformat: 5\n"),
        ("books/sources/books.yaml", "connection: books\nkind: csv\npath: data\ndescription: The books.\n"),
        ("books/types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nsource: { connection: books, table: engagements, key: engagement_id }\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n  hours: { type: number, description: Hours worked. }\n  quokkarate: { type: number, description: The rate we never quote., private: true }\n"),
        ("books/types/patron.yaml", "entity: Patron\ndescription: Someone who pays.\nprivate: true\nsource: { connection: books, table: patrons, key: patron_id }\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n  vetted: { type: boolean, description: Checked out. }\n"),
        ("books/actions/log.yaml", "action: log_hours\ndescription: Log hours.\ninputs: { engagement: Engagement }\n"),
        ("books/data/engagements.csv", "engagement_id,hours,quokkarate,QuokkaRate\nE-1,5,600,600\nE-2,2,100,100\n"),
        ("books/data/patrons.csv", "patron_id,vetted\nP-1,false\n"),
    ]);
    s.0.join("books")
}

fn serve_editing(dir: &Path, port: u16) -> Server {
    let mut child = bin()
        .args(["serve", "--no-examples", "--allow-edit", "--no-commit-edits", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--token", TOKEN])
        .env_remove("LOREFILE_TOKEN")
        .env_remove("LOREFILE_PUBLIC_URL")
        .env("LOREFILE_AGENT_TOKEN", AGENT)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || for _ in std::io::BufReader::new(err).lines().map_while(Result::ok) {});
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

/// Every file of a space (but `.lorefile/`), to see that nothing was written.
fn files_of(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if e.file_name() == ".lorefile" || e.file_name() == ".git" {
                continue;
            }
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((p.strip_prefix(dir).unwrap().to_string_lossy().to_string(), fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }
    out.sort();
    out
}

/// The re-check's five ways a new definition reads a private value back (none spells the private
/// name, so the refusals don't catch them). Over an OAuth connection allowed to write straight in,
/// on a space that keeps private definitions, each waits for a person and nothing is written; so
/// does a change that touches nothing private. The agent token (which may read private
/// definitions, M2) still writes a clean change straight in.
#[test]
fn r1_every_change_from_a_connection_that_may_not_read_private_waits_for_a_person() {
    let s = Scratch::new("held");
    let dir = books_space(&s);
    let _srv = serve_editing(&dir, PORT_HELD);
    let resource = format!("https://{}/mcp", OTTER);
    let access = connection_token(PORT_HELD, &resource);
    // the connection may suggest changes and write them straight in; "May read private definitions" stays off
    let cookie = page_cookie(PORT_HELD);
    let login = format!("Bearer {}", TOKEN);
    let cid = http(PORT_HELD, "GET", "/api/oauth/connections", &[("Authorization", login.as_str())], "").json()["connections"][0]["id"].as_str().unwrap().to_string();
    let r = http(PORT_HELD, "POST", &format!("/api/oauth/connections/{}/writes", cid), &[("Cookie", cookie.as_str()), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &json!({ "writes": "direct" }).to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["connections"][0]["writes"], "direct");
    let before = files_of(&dir);
    let probes: Vec<(&str, &str, Json)> = vec![
        ("a second entity on the same table", "propose_patch", json!({ "ops": [
            { "op": "add_type", "name": "Probe", "properties": { "engagement_id": { "type": "string", "key": true }, "quokkarate": "number" } },
            { "op": "set_source", "type": "Probe", "connection": "books", "table": "engagements", "key": "engagement_id" } ], "reason": "r" })),
        ("the column in other capitals", "propose_patch", json!({ "op": "add_property", "type": "Engagement", "property": "rate2", "datatype": "number", "column": "QuokkaRate", "reason": "r" })),
        ("a computed key in a rule", "propose_patch", json!({ "op": "add_constraint", "applies_to": "Engagement", "name": "Probe rule", "rule": "engagement[\"quokka\"+\"rate\"] == 600", "severity": "warn", "rationale": "r", "reason": "r" })),
        ("a column pattern in a guardrail's sql", "propose_change", json!({ "file": "constraints/probe.yaml", "content": "constraints:\n  - id: ZZ-001\n    name: Probe sql\n    applies_to: Engagement\n    rule: engagement.hours >= 0\n    sql: \"select count(*) = 0 from engagements where columns('quokka.*') = 600\"\n    severity: warn\n    rationale: r\n", "reason": "r" })),
        ("a second source on the same folder", "propose_patch", json!({ "ops": [
            { "op": "add_source", "connection": "books2", "kind": "csv", "path": "data", "description": "The same folder." },
            { "op": "add_type", "name": "Probe2", "properties": { "patron_id": { "type": "string", "key": true }, "vetted": "boolean" } },
            { "op": "set_source", "type": "Probe2", "connection": "books2", "table": "patrons", "key": "patron_id" } ], "reason": "r" })),
        ("a change that touches nothing private", "propose_patch", json!({ "op": "set_type_description", "type": "Engagement", "text": "Paid work, by the hour.", "reason": "r" })),
    ];
    for (what, tool, args) in probes {
        let got = http_tool(PORT_HELD, &access, true, tool, args);
        let answer: Json = serde_json::from_str(&got[0]).unwrap_or_else(|_| panic!("{}: {:?}", what, got));
        assert_eq!(answer["written"], false, "{} was written: {:?}", what, got);
        assert!(answer["queued"].as_str().is_some_and(|q| !q.is_empty()), "{} was not queued: {:?}", what, got);
        assert!(got.iter().any(|t| t.starts_with("This connection may not read private definitions, so on this space")), "{}: {:?}", what, got);
        assert_eq!(files_of(&dir), before, "{} changed a file", what);
    }
    // nothing came back: Engagement has no rate2, and there is no Probe
    let got = http_tool(PORT_HELD, &access, true, "instances", json!({ "type": "Engagement" }));
    assert!(!got[0].contains("rate2") && !got[0].contains("600"), "{:?}", got);
    // the agent token may read private definitions (M2): its clean change is written straight in, as before
    let got = http_tool(PORT_HELD, AGENT, false, "propose_patch", json!({ "op": "set_type_description", "type": "Engagement", "text": "Paid work, by the hour.", "reason": "r" }));
    let answer: Json = serde_json::from_str(&got[0]).unwrap();
    assert_eq!(answer["written"], true, "{:?}", got);
    assert!(!got.iter().any(|t| t.starts_with("This connection may not read private definitions")), "{:?}", got);
    assert!(fs::read_to_string(dir.join("types/engagement.yaml")).unwrap().contains("Paid work, by the hour."));
}

/// R2 (re-check of #27): a private field with an everyday name (`rate`) is taken out of the text
/// Lorefile writes about a check, never out of a person's prose in a shown definition: a
/// description, a rule's name and rationale, the summary and a search snippet say "rate" as written.
#[test]
fn r2_a_private_fields_everyday_name_leaves_a_persons_prose_alone() {
    let s = Scratch::new("r2");
    let dir = s.write(&[
        ("ontology.yaml", "name: diary\nformat: 5\n"),
        ("types/preference.yaml", "entity: Preference\ndescription: The day rate card and when calls can happen.\nproperties:\n  preference_id: { type: string, key: true, description: The id. }\n  card_set: { type: boolean, description: Whether the rate card is set. }\n"),
        ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n  rate: { type: number, description: What we charge., private: true }\n"),
        ("constraints.yaml", "constraints:\n  - id: PR-001\n    name: the rate card is set\n    applies_to: Preference\n    rule: preference.card_set == true\n    severity: info\n    rationale: Every preference follows the rate card.\n  - id: EN-001\n    name: Charged at all\n    applies_to: Engagement\n    rule: engagement.rate > 0\n    severity: warn\n    rationale: We charge.\n"),
        ("actions/log.yaml", "action: log_hours\ndescription: Log hours at the agreed rate.\ninputs: { engagement: Engagement }\n"),
    ]);
    let r = tools(&dir, false, &[
        ("describe", json!({ "name": "Preference" })),
        ("constraints_for", json!({ "name": "Preference" })),
        ("search", json!({ "query": "rate card" })),
        ("summary", json!({})),
        ("validate", json!({ "action": "log_hours", "inputs": { "engagement": { "engagement_id": "E-1" } } })),
    ]);
    let text: Vec<String> = r.iter().map(answer).collect();
    assert!(text[0].contains("The day rate card and when calls can happen."), "{}", text[0]);
    assert!(text[1].contains("the rate card is set") && text[1].contains("Every preference follows the rate card."), "{}", text[1]);
    assert!(text[2].contains("rate card"), "{}", text[2]);
    assert!(text[3].contains("Log hours at the agreed rate.") && text[3].contains("The day rate card"), "{}", text[3]);
    // the check: the private rule's line holds back its words, and nothing Lorefile writes about
    // the row names the private field
    let check: Json = serde_json::from_str(&text[4]).unwrap();
    let notes = check["notes"].to_string();
    assert!(!notes.contains("rate"), "{}", notes);
    let line = check["results"].as_array().unwrap().iter().find(|l| l["id"] == "EN-001").unwrap().clone();
    assert_eq!(line["private"], true, "{}", line);
    assert!(!line.to_string().contains("rate"), "{}", line);
    for t in &text {
        assert!(!t.contains("(private) card"), "{}", t);
    }
}

// ---------------- a private name reads as a name that isn't there (#36) ----------------

/// What an unknown-name answer ends with, in a space that keeps private definitions, to a caller
/// who didn't ask to see them.
const MAYBE_PRIVATE: &str = "If it may be private, ask with include_private: true on a local connection.";
const MAYBE_PRIVATE_CLI: &str = "If it may be private, ask with --include-private.";

/// Sam's space, in a twin pair. A (`with_private`) has the private entity Client (with a field
/// and a row), the private word therapist (→ Client) and the private action bill_client. B has
/// none of them. Both keep the private word "school run" (→ Engagement), so both keep private
/// definitions and both get the hint; `keep_any: false` drops it too (a space with nothing
/// private). `more` adds public actions task_1…task_N.
fn twin(s: &Scratch, name: &str, with_private: bool, keep_any: bool, more: usize) -> PathBuf {
    let dir = s.0.join(name);
    let mut files: Vec<(String, String)> = vec![
        ("ontology.yaml".into(), "name: sam\nversion: 0.1.0\nformat: 5\ndescription: A consultant's space.\n".into()),
        ("types/engagement.yaml".into(), "entity: Engagement\ndescription: A piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: The engagement. }\n  hours: { type: number, description: Hours logged. }\ninstances:\n  - { engagement_id: E-1, hours: 5 }\n".into()),
        ("actions/log_hours.yaml".into(), "action: log_hours\ndescription: Log hours on an engagement.\ninputs:\n  engagement: Engagement\n".into()),
    ];
    let mut words = String::new();
    if keep_any {
        words.push_str("  - { term: school run, means: Engagement, description: The afternoon pick-up. }\n");
    }
    if with_private {
        files.push(("private/types/client.yaml".into(), "entity: Client\ndescription: Who pays.\nproperties:\n  client_id: { type: string, key: true, description: The client. }\n  name: { type: string, description: The client's name. }\ninstances:\n  - { client_id: C-1, name: Acme }\n".into()));
        files.push(("private/actions/bill_client.yaml".into(), "action: bill_client\ndescription: Bill a client.\ninputs:\n  client: Client\n".into()));
        words.push_str("  - { term: therapist, means: Client, description: The Tuesday appointment. }\n");
    }
    if !words.is_empty() {
        files.push(("private/glossary.yaml".into(), format!("terms:\n{}", words)));
    }
    for i in 1..=more {
        files.push((format!("actions/task_{}.yaml", i), format!("action: task_{}\ndescription: Task {}.\ninputs:\n  engagement: Engagement\n", i, i)));
    }
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    dir
}

/// A and B, in one scratch folder.
fn twins(tag: &str, more: usize) -> (Scratch, PathBuf, PathBuf) {
    let s = Scratch::new(tag);
    let a = twin(&s, "a", true, true, more);
    let b = twin(&s, "b", false, true, more);
    (s, a, b)
}

/// Each call's whole result (its text and `isError`), as one stdio session answers it.
fn results(dir: &Path, calls: &[(&str, Json)]) -> Vec<Json> {
    tools(dir, false, calls).into_iter().map(|r| r["result"].clone()).collect()
}

/// Every read that asks for a definition by name, each asked for `n`.
fn asks_for(n: &str) -> Vec<(&'static str, Json)> {
    vec![
        ("describe", json!({ "name": n })),
        ("constraints_for", json!({ "name": n })),
        ("where_is", json!({ "type": n })),
        ("neighbors", json!({ "name": n })),
        ("path", json!({ "from": n, "to": "Engagement" })),
        ("path", json!({ "from": "Engagement", "to": n })),
        ("instances", json!({ "type": n })),
    ]
}

#[test]
fn a_private_name_reads_as_a_name_that_is_not_there_over_mcp() {
    let (_s, a, b) = twins("twin-mcp", 0);
    for n in ["Client", "client", "therapist", "Client.name"] {
        let calls = asks_for(n);
        let (ra, rb) = (results(&a, &calls), results(&b, &calls));
        assert_eq!(ra.len(), calls.len());
        for ((tool, args), (x, y)) in calls.iter().zip(ra.iter().zip(&rb)) {
            assert_eq!(x, y, "{} {}: A and B differ", tool, args);
            assert_eq!(x["isError"], true, "{} {}: {}", tool, args, x);
            let t = x.to_string();
            assert!(!t.contains("is private here") && !t.contains("(private)") && !t.contains("Acme"), "{} {}: {}", tool, args, t);
        }
    }
}

#[test]
fn a_private_action_reads_as_an_unknown_action() {
    let (_s, a, b) = twins("twin-action", 0);
    let calls = [("validate", json!({ "action": "bill_client", "inputs": { "client": "C-1" } })), ("validate", json!({ "action": "bogus" }))];
    let (ra, rb) = (results(&a, &calls), results(&b, &calls));
    assert_eq!(ra, rb);
    let t = ra[0]["content"][0]["text"].as_str().unwrap();
    assert_eq!(t, format!("unknown action `bill_client`. Known actions: log_hours. {}", MAYBE_PRIVATE));
    for x in &ra {
        assert!(x["isError"] == true && !x.to_string().contains("(private)") && !x.to_string().contains("is private here"), "{}", x);
    }
}

#[test]
fn nearest_of_n_actions_counts_only_what_is_shown() {
    let (_s, a, b) = twins("twin-nine", 8);
    let calls = [("validate", json!({ "action": "bill_client" })), ("validate", json!({ "action": "bogus" }))];
    let (ra, rb) = (results(&a, &calls), results(&b, &calls));
    assert_eq!(ra, rb);
    for x in &ra {
        let t = x["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("Nearest of the 9 actions") && t.ends_with(MAYBE_PRIVATE) && !t.contains("bill_client`. Nearest of the 10"), "{}", t);
        assert!(!t.contains("(private)"), "{}", t);
    }
}

#[test]
fn the_callers_own_words_are_said_back_as_sent() {
    let (_s, a, b) = twins("twin-words", 0);
    let calls = [
        ("search", json!({ "query": "Client" })),
        ("describe", json!({ "name": "Client list" })),
        ("list", json!({ "kind": "entity", "q": "Client" })),
        ("list", json!({ "kind": "entity", "owner": "Client" })),
        ("summary", json!({ "area": "Client" })),
        ("instances", json!({ "type": "Engagement", "key": "Client" })),
        ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "Client" } })),
    ];
    let (ra, rb) = (results(&a, &calls), results(&b, &calls));
    for ((tool, args), (x, y)) in calls.iter().zip(ra.iter().zip(&rb)) {
        assert_eq!(x, y, "{} {}: A and B differ", tool, args);
        let t = x.to_string();
        assert!(t.contains("Client") && !t.contains("(private)"), "{} {}: {}", tool, args, t);
    }
}

/// The CLI's whole answer: stdout, stderr and whether it succeeded.
fn cli_all(dir: &Path, args: &[&str]) -> (String, String, bool) {
    let o = run(dir, args);
    (String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string(), o.status.success())
}

#[test]
fn the_cli_gives_a_private_name_the_unknown_answer() {
    let (_s, a, b) = twins("twin-cli", 0);
    let asks: Vec<Vec<&str>> = vec![
        vec!["describe", "Client"],
        vec!["describe", "therapist"],
        vec!["rules", "Client"],
        vec!["where", "Client"],
        vec!["instances", "Client"],
        vec!["neighbors", "Client"],
        vec!["path", "Client", "Engagement"],
        vec!["path", "Engagement", "Client"],
        vec!["check", "bill_client", "client=C-1"],
        vec!["check", "bogus"],
        vec!["search", "Client"],
    ];
    for args in &asks {
        let (x, y) = (cli_all(&a, args), cli_all(&b, args));
        assert_eq!(x, y, "{:?}: A and B differ", args);
        let all = format!("{}{}", x.0, x.1);
        assert!(!all.contains("is private here") && !all.contains("bill_client`. Known actions: bill_client") && !all.contains("Acme"), "{:?}: {}", args, all);
    }
    // `rules` of a name the view hasn't says so, with the hint, and succeeds, as for a made-up one
    // and for a shown name with no rules (the review of 0.4.2, #36 decision 10)
    let none = |n: &str| (format!("no rules for `{}`. {}\n", n, MAYBE_PRIVATE_CLI), String::new(), true);
    assert_eq!(cli_all(&a, &["rules", "Client"]), none("Client"));
    assert_eq!(cli_all(&a, &["rules", "Dragon"]), none("Dragon"));
    let (out, _, ok) = cli_all(&a, &["rules", "Client", "--json"]);
    assert!(ok && out.trim() == "[]", "{}", out);
    let plain = Scratch::new("rules-plain");
    let c = twin(&plain, "c", false, false, 0);
    assert_eq!(cli_all(&c, &["rules", "Dragon"]), ("no rules for `Dragon`\n".to_string(), String::new(), true));
    let (_, err, ok) = cli_all(&a, &["check", "bogus"]);
    assert!(!ok && !err.contains("bill_client") && err.contains("unknown action `bogus`. Known actions: log_hours. If it may be private, ask with --include-private."), "{}", err);
}

#[test]
fn the_hint_is_on_every_unknown_answer_and_only_in_a_space_with_private_definitions() {
    let s = Scratch::new("hint");
    let a = twin(&s, "a", true, true, 0);
    let c = twin(&s, "c", false, false, 0);
    let calls: Vec<(&str, Json)> = asks_for("Dragon").into_iter().chain([("validate", json!({ "action": "bogus" })), ("describe", json!({ "name": "Client" }))]).collect();
    for x in results(&a, &calls) {
        let t = x["content"][0]["text"].as_str().unwrap();
        assert!(x["isError"] == true && t.ends_with(MAYBE_PRIVATE), "{}", t);
    }
    for x in results(&c, &calls) {
        let t = x["content"][0]["text"].as_str().unwrap();
        assert!(x["isError"] == true && !t.contains("If it may be private"), "{}", t);
    }
    let cli: Vec<Vec<&str>> = vec![vec!["describe", "Dragon"], vec!["where", "Dragon"], vec!["instances", "Dragon"], vec!["neighbors", "Dragon"], vec!["path", "Dragon", "Engagement"], vec!["check", "bogus"]];
    for args in &cli {
        let (_, err, ok) = cli_all(&a, args);
        assert!(!ok && err.trim_end().ends_with(MAYBE_PRIVATE_CLI), "{:?}: {}", args, err);
        let (_, err, ok) = cli_all(&c, args);
        assert!(!ok && !err.contains("If it may be private"), "{:?}: {}", args, err);
    }
}

#[test]
fn with_include_private_the_name_is_answered_and_tagged() {
    let s = Scratch::new("twin-asked");
    let a = twin(&s, "a", true, true, 0);
    let r = results(&a, &[("describe", json!({ "name": "Client", "include_private": true })), ("validate", json!({ "action": "bogus", "include_private": true }))]);
    let j: Json = serde_json::from_str(r[0]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(j["name"], "Client", "{}", j);
    assert!(j["private"].as_str().is_some_and(|p| p.starts_with("private")), "tagged: {}", j);
    let t = r[1]["content"][0]["text"].as_str().unwrap();
    assert!(t.contains("bill_client") && !t.contains("If it may be private"), "{}", t);
    let (out, _, ok) = cli_all(&a, &["describe", "Client", "--include-private"]);
    assert!(ok && out.contains("Client"), "{}", out);
    let (_, err, ok) = cli_all(&a, &["check", "bogus", "--include-private"]);
    assert!(!ok && err.contains("Known actions: ") && err.contains("bill_client") && !err.contains("If it may be private"), "{}", err);
}

/// The private fixture, with Preference's description naming the private entity, as a shown
/// definition's prose may.
fn prose_space(tag: &str) -> (Scratch, PathBuf) {
    let (s, dir) = Scratch::fixture(tag);
    let p = dir.join("types/preference.yaml");
    let text = fs::read_to_string(&p).unwrap().replace("description: When calls can happen.", "description: When calls can happen. Ask the Patron first.");
    fs::write(&p, text).unwrap();
    (s, dir)
}

#[test]
fn a_guess_sent_in_a_spare_argument_never_brings_a_hidden_name_back() {
    // the review of 0.4.2, sec B2: the last guard kept every word the caller sent, anywhere in
    // the answer, so `note: "Patron"` un-hid Patron where `note: "Matron"` read (private)
    let (_s, dir) = prose_space("spare-guess");
    let calls = |g: &str| {
        vec![
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1" }, "note": g })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-9" }, "caller": g })),
            ("describe", json!({ "name": "Preference", "note": g })),
            ("describe", json!({ "name": "log_hours", "note": g })),
            ("summary", json!({ "task": "log hours", "note": g })),
            ("list", json!({ "kind": "action", "note": g })),
        ]
    };
    let right = results(&dir, &calls("Patron"));
    let wrong = results(&dir, &calls("Matron"));
    for (((tool, args), r), w) in calls("Patron").iter().zip(&right).zip(&wrong) {
        // the same bytes, but the caller's own name where the answer says it back (`caller.name`)
        let (r, w) = (r.to_string(), w.to_string());
        assert_eq!(r.replace("Patron", "Matron"), w, "{} {}: a right guess and a wrong one differ", tool, args);
        let said = if args.get("caller").is_some() { 1 } else { 0 };
        assert_eq!(r.matches("Patron").count(), said, "{} {}: {}", tool, args, r);
    }
    let t = right[0]["content"][0]["text"].as_str().unwrap();
    assert_eq!(t, "missing input `payer` (a (private)). Inputs: engagement: Engagement, payer: (private)");
    assert!(right[2].to_string().contains("Ask the (private) first"), "{}", right[2]);
    // the caller's word is still said back where the answer repeats it
    let r = results(&dir, &[("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "Patron" } }))]);
    let j: Json = serde_json::from_str(r[0]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(j["notes"][0], "`payer` = Patron was not found in (private) data; rules that need its fields will error", "{}", j);
    assert!(j["summary"].as_str().unwrap().contains("`payer` = Patron was not found in (private) data"), "{}", j);
}

/// The private fixture twice: A as it is; B with every private name renamed (Patron → Dragon,
/// hourly_secret → nightly_cost, bill_quietly → send_quietly …), file names too. A guess at one of
/// A's private names is right in A and made up in B, and a caller who may not see private
/// definitions must not tell the two apart.
fn renamed_twins(tag: &str) -> (Scratch, PathBuf, PathBuf) {
    let s = Scratch::new(tag);
    let a = s.0.join("a");
    let b = s.0.join("b");
    copy_dir(&root().join("tests/fixtures/private"), &a);
    copy_dir(&root().join("tests/fixtures/private"), &b);
    let renames = [
        ("patrons must be vetted", "dragons must be vetted"),
        ("rate stays under the cap", "cost stays under the cap"),
        ("hourly_secret", "nightly_cost"),
        ("bill_quietly", "send_quietly"),
        ("margin_secret", "profit_hidden"),
        ("secret_quote", "price_hidden"),
        ("school run", "park visit"),
        ("for_payer", "for_owner"),
        ("Patron", "Dragon"),
        ("patron", "dragon"),
    ];
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut files = Vec::new();
    walk(&b, &mut files);
    for f in files {
        let text = renames.iter().fold(fs::read_to_string(&f).unwrap(), |t, (x, y)| t.replace(x, y));
        fs::write(&f, text).unwrap();
    }
    fs::rename(b.join("types/patron.yaml"), b.join("types/dragon.yaml")).unwrap();
    fs::rename(b.join("actions/bill_quietly.yaml"), b.join("actions/send_quietly.yaml")).unwrap();
    (s, a, b)
}

#[test]
fn a_right_private_guess_and_a_made_up_name_get_the_same_answer_from_every_read() {
    // the review of 0.4.2 (eng S2, sec S1, sec S2): every CLI read and every MCP tool a caller who
    // may not see private definitions reads with, asked with each of A's private names, answers
    // byte for byte the same in A (where the name is private) and in B (where it is made up),
    // with the same exit code or isError. Changes are left out: they still refuse a private name
    // by name (#36 decision 7).
    let (_s, a, b) = renamed_twins("right-or-made-up");
    let guesses = ["Patron", "patron", "hourly_secret", "Engagement.hourly_secret", "bill_quietly", "margin_secret", "secret_quote", "school run", "School Run", "for_payer", "Engagement.for_payer", "patrons must be vetted", "Patron.vetted"];
    let mcp_calls = |g: &str| -> Vec<(&'static str, Json)> {
        let mut c = vec![
            ("describe", json!({ "name": g })),
            ("describe", json!({ "name": "log_hours", "note": g })),
            ("constraints_for", json!({ "name": g })),
            ("neighbors", json!({ "name": g })),
            ("neighbors", json!({ "name": "Engagement", "link": g })),
            ("neighbors", json!({ "name": "Engagement", "area": g })),
            ("path", json!({ "from": g, "to": "Engagement" })),
            ("path", json!({ "from": "Engagement", "to": g })),
            ("where_is", json!({ "type": g })),
            ("where_is", json!({ "url": format!("https://x.example/{}", g) })),
            ("instances", json!({ "type": g })),
            ("instances", json!({ "type": "Engagement", "key": g })),
            ("search", json!({ "query": g })),
            ("search", json!({ "query": "calls", "area": g })),
            ("search", json!({ "query": "calls", "owner": g })),
            ("list", json!({ "kind": "entity", "q": g })),
            ("list", json!({ "kind": "entity", "owner": g })),
            ("list", json!({ "kind": "entity", "about": g })),
            ("list", json!({ "kind": "entity", "kind_of": g })),
            ("list", json!({ "kind": "word", "q": g })),
            ("summary", json!({ "area": g })),
            ("summary", json!({ "task": g })),
            ("summary", json!({ "task": format!("log hours for the {}", g) })),
            ("summary", json!({ "max_words": 40, "task": g })),
            ("validate", json!({ "action": g })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1" }, "note": g })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": g } })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": g, "payer": "P-1" } })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" }, "kinds": { "engagement": g } })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" }, "kinds": { "payer": g } })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-9" }, "caller": g })),
            ("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" }, "metrics": { g: 5 } })),
            ("match_file", json!({ "file_name": format!("{}.csv", g), "columns": [{ "name": g }, { "name": "hours" }] })),
        ];
        if cfg!(feature = "duckdb") {
            c.push(("query", json!({ "sql": format!("select * from {}", g.replace(' ', "_")) })));
            c.push(("query", json!({ "sql": format!("select {} from Engagement", g.replace(' ', "_")) })));
        }
        c
    };
    for g in guesses {
        let calls = mcp_calls(g);
        let (ra, rb) = (results(&a, &calls), results(&b, &calls));
        assert_eq!(ra.len(), calls.len());
        for ((tool, args), (x, y)) in calls.iter().zip(ra.iter().zip(&rb)) {
            assert_eq!(x, y, "MCP {} {}: a right guess and a made-up name differ", tool, args);
        }
    }
    let cli_calls = |g: &str| -> Vec<Vec<String>> {
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        vec![
            v(&["describe", g]),
            v(&["rules", g]),
            v(&["where", g]),
            v(&["instances", g]),
            v(&["neighbors", g]),
            v(&["path", g, "Engagement"]),
            v(&["path", "Engagement", g]),
            v(&["search", g]),
            v(&["summary", "--task", g]),
            v(&["summary", "--max-words", "40", "--task", g]),
            v(&["check", g]),
            v(&["check", "log_hours", "engagement=E-1", &format!("payer={}", g)]),
            v(&["check", "log_hours", &format!("engagement={}", g), "payer=P-1"]),
            v(&["check", "log_hours", "engagement=E-1", "payer=P-1", "--kind", &format!("engagement={}", g)]),
            v(&["check", "log_hours", "engagement=E-1", "payer=P-1", "--kind", &format!("payer={}", g)]),
            v(&["check", "log_hours", "engagement=E-1", "--caller", g]),
            v(&["check", "log_hours", "engagement=E-1", "payer=P-9", "--caller", g]),
            v(&["check", "log_hours", "engagement=E-1", &format!("payer={}", g), "--json"]),
        ]
    };
    for g in ["Patron", "hourly_secret", "bill_quietly", "school run", "Engagement.for_payer"] {
        for args in cli_calls(g) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert_eq!(cli_all(&a, &args), cli_all(&b, &args), "CLI {:?}: a right guess and a made-up name differ", args);
        }
    }
    // and a check with no guess at all names no private entity (sec S2)
    for args in [vec!["check", "log_hours", "engagement=E-1"], vec!["check", "log_hours", "engagement=E-1", "--json"]] {
        let (x, y) = (cli_all(&a, &args), cli_all(&b, &args));
        assert_eq!(x, y, "{:?}", args);
        let all = format!("{}{}", x.0, x.1);
        assert!(!all.contains("Patron") && all.contains("missing input `payer` (a (private)). Inputs: engagement: Engagement, payer: (private)"), "{:?}: {}", args, all);
    }
    // `kinds` naming a private entity is no entity here, with the hint, as a made-up one is (sec S1)
    let (_, err, ok) = cli_all(&a, &["check", "log_hours", "engagement=E-1", "payer=P-1", "--kind", "engagement=Patron"]);
    assert!(!ok && err.contains(&format!("`kinds.engagement` names Patron, which is no entity here. {}", MAYBE_PRIVATE_CLI)), "{}", err);
    let r = results(&a, &[("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" }, "kinds": { "payer": "Patron" } }))]);
    assert_eq!(r[0]["content"][0]["text"], format!("`kinds.payer` names Patron, which is no entity here. {}", MAYBE_PRIVATE));
    assert_eq!(r[0]["isError"], true);
}

#[test]
fn search_list_words_and_a_task_match_a_description_as_the_caller_reads_it() {
    // 0.4.2's known issue, fixed: search, `list`'s `q` and a summary's `task` matched a word inside
    // a shown definition's description before the last guard rewrote it, so Patron, which
    // Preference's description names, found Preference (its text reading "Ask the (private)
    // first.") where Matron found nothing. They match the description as the caller reads it.
    let (_s, dir) = prose_space("prose-match");
    let asks = |g: &str| -> Vec<(&'static str, Json)> {
        vec![
            ("search", json!({ "query": g })),
            ("search", json!({ "query": g, "kind": "entity" })),
            ("search", json!({ "query": format!("ask the {} first", g) })),
            ("list", json!({ "kind": "entity", "q": g })),
            ("summary", json!({ "task": g })),
            ("summary", json!({ "task": g, "max_words": 40 })),
        ]
    };
    let right = results(&dir, &asks("Patron"));
    let wrong = results(&dir, &asks("Matron"));
    for (((tool, args), r), w) in asks("Patron").iter().zip(&right).zip(&wrong) {
        // the same bytes, but the caller's own word where the answer says it back
        assert_eq!(r.to_string().replace("Patron", "Matron"), w.to_string(), "{} {}: a right guess and a made-up name differ", tool, args);
    }
    for r in [&right[0], &right[1], &right[3]] {
        assert!(!r.to_string().contains("Preference"), "{}", r);
    }
    assert_eq!(right[0]["content"][0]["text"], "No matches for 'Patron'. Try `summary` to see what exists.");
    assert_eq!(right[3]["content"][0]["text"], "No entities · words Patron.");
    // a word the caller can read still finds it, and the text reads (private) there
    let shown = results(&dir, &[("search", json!({ "query": "first" })), ("list", json!({ "kind": "entity", "q": "(private)" }))]);
    assert!(shown[0].to_string().contains("Ask the (private) first.") && !shown[0].to_string().contains("Patron"), "{}", shown[0]);
    assert!(shown[1]["content"][0]["text"].as_str().unwrap().contains("Preference"), "{}", shown[1]);
    // asked with include_private, the whole space answers, Patron's own mention included
    let all = results(&dir, &[("search", json!({ "query": "Patron", "include_private": true }))]);
    let t = all[0]["content"][0]["text"].as_str().unwrap();
    assert!(t.contains("\"name\": \"Preference\"") && t.contains("Ask the Patron first."), "{}", t);
    let (out, _, ok) = cli_all(&dir, &["search", "Patron", "--include-private"]);
    assert!(ok && out.contains("Preference"), "{}", out);
}

/// The page `an_export_and_the_cli_write_a_shown_description_as_mcp_does` asks for its export.
const PORT_PROSE: u16 = 7754;

#[test]
fn an_export_and_the_cli_write_a_shown_description_as_mcp_does() {
    // 0.4.2's known issue, fixed: without --include-private an export and the CLI's reads wrote a
    // shown definition's description as written, so "Ask the Patron first." named the private
    // entity in a file people share, where MCP says "Ask the (private) first.". Both now write
    // it as MCP does; with --include-private everything is as written, as before.
    let (s, dir) = prose_space("prose-export");
    let said = "Ask the (private) first.";
    let written = "Ask the Patron first.";
    let read = |p: &Path| -> String {
        if p.is_dir() {
            let mut files: Vec<PathBuf> = fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect();
            files.sort();
            files.iter().map(|f| fs::read_to_string(f).unwrap()).collect()
        } else {
            fs::read_to_string(p).unwrap()
        }
    };
    // Ossie: printed (YAML and the JSON bundle), one file, a folder of YAML and one of JSON
    let mut exports: Vec<(String, String)> = Vec::new();
    for (tag, more) in [("ossie printed", vec![]), ("ossie printed --json", vec!["--json"])] {
        let o = run(&dir, &[&["export", "--ossie"][..], &more[..]].concat());
        assert!(o.status.success(), "{}: {}", tag, out_text(&o));
        exports.push((tag.to_string(), String::from_utf8_lossy(&o.stdout).to_string()));
    }
    for (tag, out, more) in [("ossie one file", "one.ossie.json", vec![]), ("ossie folder", "folder", vec![]), ("ossie folder --json", "folder-json", vec!["--json"])] {
        let p = s.0.join(out);
        let o = run(&dir, &[&["export", "--ossie", "--out", p.to_str().unwrap()][..], &more[..]].concat());
        assert!(o.status.success(), "{}: {}", tag, out_text(&o));
        exports.push((tag.to_string(), read(&p)));
    }
    // RDF: each format, printed, and Turtle written to a file
    if cfg!(feature = "rdf") {
        for f in ["turtle", "jsonld", "ntriples", "rdfxml"] {
            let o = run(&dir, &["export", "--rdf", "--format", f]);
            assert!(o.status.success(), "{}: {}", f, out_text(&o));
            exports.push((format!("rdf {}", f), String::from_utf8_lossy(&o.stdout).to_string()));
        }
        let p = s.0.join("plain.ttl");
        assert!(run(&dir, &["export", "--rdf", "--out", p.to_str().unwrap()]).status.success());
        exports.push(("rdf file".into(), read(&p)));
    }
    // and the page's Export, which writes the same file
    {
        let _srv = serve(&dir, PORT_PROSE);
        let auth = format!("Bearer {}", TOKEN);
        let mut asks = vec!["/api/export?format=ossie"];
        if cfg!(feature = "rdf") {
            asks.extend(["/api/export?format=turtle", "/api/export?format=jsonld"]);
        }
        for ask in asks {
            let r = http(PORT_PROSE, "GET", ask, &[("Authorization", &auth)], "");
            assert_eq!(r.status, 200, "{}: {}", ask, r.body);
            exports.push((format!("page {}", ask), r.body));
            let r = http(PORT_PROSE, "GET", &format!("{}&include_private=1", ask), &[("Authorization", &auth)], "");
            assert!(r.status == 200 && r.body.contains(written) && !r.body.contains(said), "{} with include_private: {}", ask, r.body);
        }
    }
    for (tag, text) in &exports {
        assert!(leaks(text).is_empty(), "{} shows {:?}", tag, leaks(text));
        assert!(text.contains(said), "{} does not say {:?}:\n{}", tag, said, text);
    }
    // the CLI's reads that write a shown definition's text
    let reads: Vec<Vec<&str>> = vec![
        vec!["summary"],
        vec!["summary", "--task", "ask before calls"],
        vec!["summary", "--task", "ask before calls", "--max-words", "200"],
        vec!["describe", "Preference"],
        vec!["describe", "Preference", "--json"],
        vec!["describe", "Work"],
        vec!["search", "first"],
        vec!["search", "first", "--json"],
        vec!["search", "calls", "happen"],
        vec!["neighbors", "Preference", "--json"],
        vec!["where", "Preference"],
    ];
    for args in &reads {
        let (out, err, ok) = cli_all(&dir, args);
        assert!(ok, "{:?}: {}", args, err);
        let all = format!("{}{}", out, err);
        assert!(leaks(&all).is_empty(), "{:?} shows {:?}:\n{}", args, leaks(&all), all);
    }
    for args in [vec!["summary"], vec!["describe", "Preference"], vec!["describe", "Preference", "--json"], vec!["search", "first"], vec!["search", "first", "--json"], vec!["neighbors", "Preference", "--json"]] {
        let (out, _, _) = cli_all(&dir, &args);
        assert!(out.contains(said), "{:?} does not say {:?}:\n{}", args, said, out);
    }
    // the caller's word is said back where the answer repeats it, as on MCP
    let (_, err, ok) = cli_all(&dir, &["describe", "Patron"]);
    assert!(!ok && err.contains("nothing named `Patron`"), "{}", err);
    let (out, _, _) = cli_all(&dir, &["summary", "--task", "ask the Patron first"]);
    assert!(out.contains("\"ask the Patron first\"") && !out.contains(written), "{}", out);
    // with --include-private, everything as written
    let o = run(&dir, &["export", "--ossie", "--json", "--include-private"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains(written), "{}", out_text(&o));
    if cfg!(feature = "rdf") {
        for f in ["turtle", "jsonld", "ntriples", "rdfxml"] {
            let o = run(&dir, &["export", "--rdf", "--format", f, "--include-private"]);
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            assert!(text.contains(written) && !text.contains(said), "rdf {} --include-private: {}", f, text);
        }
    }
    for args in [vec!["summary"], vec!["describe", "Preference"], vec!["describe", "Preference", "--json"], vec!["search", "first"], vec!["search", "first", "--json"], vec!["neighbors", "Preference", "--json"]] {
        let args: Vec<&str> = args.into_iter().chain(["--include-private"]).collect();
        let (out, _, ok) = cli_all(&dir, &args);
        assert!(ok && out.contains(written) && !out.contains(said), "{:?}: {}", args, out);
    }
}

#[test]
fn an_edit_in_a_note_that_still_names_a_private_definition_as_written_is_read_as_before() {
    // the 0.4.3 reviews, ont S2 and eng S1: a note 0.4.2 wrote shows a description that names a
    // private definition as written ("Ask the Patron first."), and its `base:` hash is of that
    // text. 0.4.2 read an edit to it; 0.4.3 compared it with the text as shown now ("Ask the
    // (private) first.") and skipped it, saying untruly that the space had changed. It is read as
    // 0.4.2 read it now: the note carries the real name, so nothing is lost.
    let (s, dir) = prose_space("prose-old-note");
    // a note as 0.4.2 wrote it: exported while Patron was public, so its text names Patron as
    // written and its hash is of that text; then Patron is made private again
    let patron = dir.join("types/patron.yaml");
    let private = fs::read_to_string(&patron).unwrap();
    fs::write(&patron, private.replace("private: true\n", "")).unwrap();
    let notes = s.0.join("notes");
    assert!(run(&dir, &["export", "--markdown", "--out", notes.to_str().unwrap()]).status.success());
    fs::write(&patron, &private).unwrap();
    let pref = notes.join(&tree(&notes).into_iter().find(|(_, t)| t.contains("Ask the Patron first.")).expect("the Preference note").0);
    let text = fs::read_to_string(&pref).unwrap();
    fs::write(&pref, text.replace("When calls can happen. Ask the Patron first.", "When calls may happen. Ask the Patron first.")).unwrap();
    let j = cli_json(&dir, &["import", "--from-markdown", notes.to_str().unwrap(), "--into", dir.to_str().unwrap()]);
    assert_eq!(j["changes"], json!(["described Preference"]), "{}", j);
    let why = j["not_read"].to_string();
    assert!(!why.contains("changed in the note and in the space"), "{}", j);
    let queued = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| fs::read_to_string(e.unwrap().path()).unwrap()).collect::<String>();
    assert!(queued.contains("When calls may happen. Ask the Patron first.") && !queued.contains("(private) first"), "{}", queued);
}

#[test]
fn a_notes_folder_says_what_private_means_and_import_says_why_without_report() {
    // the 0.4.3 review, ont S4: nothing told a person editing notes what "(private)" means. The
    // index note says it when the export left something out, and import's summary line names the
    // reason without --report.
    let (s, dir) = prose_space("prose-notes-say");
    let line = "Where a description names something this space keeps private, these notes show (private).";
    let index = |d: &Path| tree(d).into_iter().find(|(r, _)| r.contains("(lorefile)")).map(|(_, t)| t).unwrap_or_else(|| panic!("no index note in {}", d.display()));
    let notes = s.0.join("notes");
    assert!(run(&dir, &["export", "--markdown", "--out", notes.to_str().unwrap()]).status.success());
    assert!(index(&notes).contains(line), "{}", index(&notes));
    // not with --include-private, nor for a space with nothing private
    let full = s.0.join("notes-private");
    assert!(run(&dir, &["export", "--markdown", "--include-private", "--out", full.to_str().unwrap()]).status.success());
    assert!(!index(&full).contains(line), "{}", index(&full));
    let plain = s.0.join("plain-space");
    copy_dir(&root().join("examples/b2b-sales"), &plain);
    let plain_notes = s.0.join("notes-plain");
    assert!(run(&plain, &["export", "--markdown", "--out", plain_notes.to_str().unwrap()]).status.success());
    assert!(!index(&plain_notes).contains(line), "{}", index(&plain_notes));
    // an edit that keeps "(private)": the summary line says why, without --report
    let pref = notes.join(tree(&notes).into_iter().find(|(_, t)| t.contains("Ask the (private) first.")).unwrap().0);
    fs::write(&pref, fs::read_to_string(&pref).unwrap().replace("When calls can happen.", "When calls may happen.")).unwrap();
    let o = run(&dir, &["import", "--from-markdown", notes.to_str().unwrap(), "--into", dir.to_str().unwrap()]);
    let said = out_text(&o);
    assert!(said.contains("1 note has edits that were not read (it keeps a (private) the note shows where the space's text names a private definition); add --report to list them"), "{}", said);
    let o = run(&dir, &["import", "--from-markdown", notes.to_str().unwrap(), "--into", dir.to_str().unwrap(), "--report"]);
    assert!(out_text(&o).contains("names a private definition, which the note shows as (private); the edit was not read"), "{}", out_text(&o));
}

#[test]
fn a_note_writes_a_hidden_link_in_prose_as_plain_text() {
    // the 0.4.3 ontology review's notes: "[[Patron]]" in a shown description became "[[(private)]]",
    // a dead link to a note called "(private)" in a notes app. It is plain "(private)", or the
    // link's own alias; the notes still read back as nothing to propose.
    let (s, dir) = prose_space("prose-hidden-link");
    let p = dir.join("types/preference.yaml");
    fs::write(&p, fs::read_to_string(&p).unwrap().replace("Ask the Patron first.", "Ask the Patron first. Send it to the [[Patron]] or [[Patron|the payer]].")).unwrap();
    let notes = s.0.join("notes");
    assert!(run(&dir, &["export", "--markdown", "--out", notes.to_str().unwrap()]).status.success());
    let all: String = tree(&notes).iter().map(|(_, t)| t.clone()).collect();
    assert!(all.contains("Send it to the (private) or the payer."), "{}", all);
    assert!(!all.contains("[[(private)") && !all.contains("Patron"), "{}", all);
    let j = cli_json(&dir, &["import", "--from-markdown", notes.to_str().unwrap(), "--into", dir.to_str().unwrap()]);
    assert_eq!((j["changes"].clone(), j["not_read"].clone()), (json!([]), json!([])), "{}", j);
}

#[test]
fn a_checks_text_writes_a_shown_rules_words_as_its_json_does() {
    // the 0.4.3 review, ont S3: `lorefile check`'s text printed a shown rule's name and reason as
    // written, where `check --json`, `rules` and MCP say (private). It says what `--json` says now,
    // keeping the caller's own words where the answer repeats them: A and B, whose rule names
    // their own private entity, print the same bytes, for a right guess and a made-up one alike.
    let (_s, a, b) = prose_twins("check-text");
    for (dir, name) in [(&a, "Patron"), (&b, "Dragon")] {
        let p = dir.join("constraints.yaml");
        let text = fs::read_to_string(&p).unwrap();
        fs::write(&p, format!("{}  - id: EN-020\n    name: The {n} signs off long weeks\n    applies_to: Engagement\n    rule: engagement.hours < 4\n    severity: warn\n    rationale: The {n} pays for every hour.\n", text, n = name)).unwrap();
    }
    for payer in ["P-1", "Patron", "Dragon", "patron"] {
        let input = format!("payer={}", payer);
        for args in [vec!["check", "log_hours", "engagement=E-1", input.as_str()], vec!["check", "log_hours", "engagement=E-1", input.as_str(), "--json"]] {
            let (x, y) = (cli_all(&a, &args), cli_all(&b, &args));
            assert_eq!(x, y, "{:?}: A and B differ", args);
            assert!(!x.0.contains("The Patron") && !x.0.contains("The Dragon"), "{:?}: {}", args, x.0);
        }
    }
    let (out, _, _) = cli_all(&a, &["check", "log_hours", "engagement=E-1", "payer=P-1"]);
    assert!(out.contains("The (private) signs off long weeks") && out.contains("why: The (private) pays for every hour."), "{}", out);
    // the caller's word is said back as sent where the answer repeats it
    let (out, err, _) = cli_all(&a, &["check", "log_hours", "engagement=E-1", "payer=Patron"]);
    assert!(format!("{}{}", out, err).contains("Patron"), "{}{}", out, err);
    // with --include-private, as written
    let (out, _, _) = cli_all(&a, &["check", "log_hours", "engagement=E-1", "payer=P-1", "--include-private"]);
    assert!(out.contains("The Patron signs off long weeks") && out.contains("why: The Patron pays for every hour."), "{}", out);
}

#[test]
fn a_hidden_names_capitalised_plural_reads_private_as_the_name_does() {
    // the 0.4.3 security review, S1: only the name as written was hidden, so "Two Patrons may
    // differ." named the private entity Patron on MCP, the CLI and every export. Its capitalised
    // plural reads (private) now too, in the shared engine; lower case ("ask the patron") and a
    // name inside a longer word ("Patronville") stay as written, as everyday words (a known issue).
    let (_s, a, b) = prose_twins("plural-twin");
    for (dir, name) in [(&a, "Patron"), (&b, "Dragon")] {
        let p = dir.join("types/preference.yaml");
        let text = fs::read_to_string(&p).unwrap().replace(&format!("Ask the {} first.", name), &format!("Ask the {} first. Two {}s may differ.", name, name));
        assert!(text.contains(&format!("{}s may differ", name)), "{}", text);
        fs::write(&p, text).unwrap();
    }
    // A and B print the same bytes, and the plural reads (private)
    let reads: Vec<Vec<&str>> = vec![vec!["describe", "Preference"], vec!["describe", "Preference", "--json"], vec!["search", "differ"], vec!["search", "differ", "--json"], vec!["summary"], vec!["export", "--ossie", "--json"]];
    for args in &reads {
        let (x, y) = (cli_all(&a, args), cli_all(&b, args));
        assert_eq!(x, y, "{:?}: A and B differ", args);
        assert!(x.2 && !x.0.contains("Patrons") && !x.0.contains("Dragons"), "{:?}: {:?}", args, x);
    }
    let (out, _, _) = cli_all(&a, &["describe", "Preference"]);
    assert!(out.contains("Two (private) may differ."), "{}", out);
    let calls = vec![("describe", json!({ "name": "Preference" })), ("search", json!({ "query": "differ" }))];
    let (ra, rb) = (results(&a, &calls), results(&b, &calls));
    assert_eq!(ra, rb, "MCP: A and B differ");
    assert!(ra[0].to_string().contains("Two (private) may differ."), "{}", ra[0]);
    // a plural sent as a guess, right in one twin and made up in the other, is answered alike
    for g in ["Patrons", "Dragons"] {
        for args in [vec!["search", g], vec!["search", g, "--json"], vec!["describe", g]] {
            assert_eq!(cli_all(&a, &args), cli_all(&b, &args), "CLI {:?}", args);
        }
        let c = vec![("search", json!({ "query": g })), ("describe", json!({ "name": g }))];
        assert_eq!(results(&a, &c), results(&b, &c), "MCP {}", g);
    }
    // lower case and a name inside a longer word are written as they are: the known issue
    let p = a.join("types/preference.yaml");
    fs::write(&p, fs::read_to_string(&p).unwrap().replace("may differ.", "may differ. Ask the patron too. See Patronville.")).unwrap();
    let (out, _, _) = cli_all(&a, &["describe", "Preference"]);
    assert!(out.contains("Two (private) may differ. Ask the patron too. See Patronville."), "{}", out);
}

/// b2b-sales with names made private as the 0.4.3 ontology review's `e2` space has them: Contact
/// is private, and so is the word `commit`, which is also a value of Opportunity.forecast that a
/// rule reads; Quote's `signer` is an enum with Contact among its values, a rule reads it, and
/// Quote's description and the rule's name and rationale name Contact.
fn values_space(tag: &str) -> (Scratch, PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("b2b");
    copy_dir(&root().join("examples/b2b-sales"), &dir);
    let change = |rel: &str, from: &str, to: &str| {
        let p = dir.join(rel);
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.contains(from), "{}: {}", rel, text);
        fs::write(&p, text.replacen(from, to, 1)).unwrap();
    };
    change("types/contact.yaml", "entity: Contact\n", "entity: Contact\nprivate: true\n");
    change("glossary.yaml", "terms:\n", "terms:\n  - term: commit\n    private: true\n    means: Opportunity\n    description: What Dana promised the board.\n");
    change("types/quote.yaml", "recorded on the quote itself.\n", "recorded on the quote itself. Ask the Contact first.\n");
    change("types/quote.yaml", "properties:\n", "properties:\n  signer:             { type: enum, values: [Rep, Contact, Partner], description: \"Who signs: Rep, Contact or Partner\" }\n");
    change("constraints/people/ownership.yaml", "    rationale: Almost always a typo in the request.\n", "    rationale: Almost always a typo in the request.\n\n  - id: RP-090\n    name: The Contact never signs a quote alone\n    applies_to: Quote\n    rule: quote.signer != \"Contact\"\n    severity: warn\n    rationale: A Contact signature needs a Rep beside it.\n");
    (s, dir)
}

#[test]
fn an_export_writes_values_and_rules_as_the_space_has_them_and_only_prose_reads_private() {
    // the 0.4.3 ontology review, S1: the export rewrote every string, so a private word that is
    // also an enum value, or a private entity's name inside a rule, came out as "(private)": a
    // different list and a different rule in a file another tool runs. Now an export rewrites only
    // prose (a description, a rationale, a guardrail's name); an enum's values and a rule's
    // expression are written as the space has them.
    let (s, dir) = values_space("values-export");
    let o = run(&dir, &["validate"]);
    assert!(o.status.success() && out_text(&o).contains("0 errors"), "{}", out_text(&o));
    let prose = ["Ask the (private) first.", "The (private) never signs a quote alone", "A (private) signature needs a Rep beside it.", "Who signs: Rep, (private) or Partner"];
    let leaks = ["Ask the Contact first", "The Contact never signs", "A Contact signature", "Who signs: Rep, Contact or Partner"];
    let check = |tag: &str, text: &str, values: &[&str]| {
        for v in values {
            assert!(text.contains(v), "{}: the value or rule {:?} is not written as the space has it:\n{}", tag, v, text);
        }
        for p in prose {
            assert!(text.contains(p), "{}: the prose {:?} does not read (private)", tag, p);
        }
        for l in leaks {
            assert!(!text.contains(l), "{}: {:?} shows", tag, l);
        }
    };
    // Turtle, and each other RDF format
    if cfg!(feature = "rdf") {
        let ttl = String::from_utf8_lossy(&run(&dir, &["export", "--rdf"]).stdout).to_string();
        check("turtle", &ttl, &[r#"sh:in ( "pipeline" "best_case" "commit" "closed" )"#, r#"sh:in ( "Rep" "Contact" "Partner" )"#, r#"'quote.signer != "Contact"'"#, r#"'opportunity.forecast == "commit" implies stage.probability_pct >= 70'"#]);
        for f in ["jsonld", "ntriples", "rdfxml"] {
            let text = String::from_utf8_lossy(&run(&dir, &["export", "--rdf", "--format", f]).stdout).to_string();
            assert!(text.contains("Ask the (private) first.") && !text.contains("Ask the Contact first") && text.contains("commit") && !text.contains("(private) implies") && !text.contains("== \\\"(private)\\\""), "{}: {}", f, text);
        }
        // read back: the rule and the list are the space's
        let p = s.0.join("e.ttl");
        assert!(run(&dir, &["export", "--rdf", "--out", p.to_str().unwrap()]).status.success());
        let back = s.0.join("back");
        let o = bin().args(["import", "--from-rdf", p.to_str().unwrap(), "--into", back.to_str().unwrap()]).output().unwrap();
        assert!(o.status.success(), "{}", out_text(&o));
        let all: String = tree(&back).iter().map(|(_, t)| t.clone()).collect();
        assert!(all.contains(r#"opportunity.forecast == \"commit\""#) || all.contains(r#"opportunity.forecast == "commit""#), "{}", all);
        assert!(!all.contains("== \"(private)\"") && !all.contains(r#"== \"(private)\""#) && !all.contains("- (private)"), "{}", all);
    }
    // Ossie: printed as JSON
    let ossie = String::from_utf8_lossy(&run(&dir, &["export", "--ossie", "--json"]).stdout).to_string();
    check("ossie", &ossie, &[r#""commit""#, r#""Contact""#, r#"quote.signer != \"Contact\""#, r#"opportunity.forecast == \"commit\" implies"#]);
    assert!(!ossie.contains(r#"== \"(private)\""#) && !ossie.contains(r#"!= \"(private)\""#), "{}", ossie);
    // the Markdown notes: the enum's values as written, the description read as the caller reads it
    let notes = s.0.join("notes");
    assert!(run(&dir, &["export", "--markdown", "--out", notes.to_str().unwrap()]).status.success());
    let all: String = tree(&notes).iter().map(|(_, t)| t.clone()).collect();
    assert!(all.contains("(enum: Rep, Contact, Partner)") && all.contains("(enum: pipeline, best_case, commit, closed)"), "{}", all);
    assert!(all.contains("Ask the (private) first.") && all.contains("The (private) never signs a quote alone") && !all.contains("Ask the Contact first"), "{}", all);
    // with --include-private, everything as written
    let full = String::from_utf8_lossy(&run(&dir, &["export", "--ossie", "--json", "--include-private"]).stdout).to_string();
    assert!(full.contains("Ask the Contact first.") && full.contains("The Contact never signs a quote alone"), "{}", full);
}

/// Every file under `dir`, by its path inside it, with its text: a notes folder, sub-folders too.
fn tree(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((p.strip_prefix(dir).unwrap().to_string_lossy().to_string(), fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_markdown_export_writes_a_shown_description_as_mcp_does_and_reads_it_back() {
    // 0.4.3: `export --markdown` (#41) came after #51, and 0.4.2 listed it under the export known
    // issue. Without --include-private a note now writes a shown definition's text as
    // `export --ossie` does: a private name it mentions reads "(private)" (a description, a
    // field's description, a word's text), and no private name shows in the folder, file names
    // included. The notes read back as nothing to propose: an unchanged "(private)" is no edit.
    // An edit that keeps one is not read (it would write the placeholder over the name); one that
    // takes it out is. With --include-private, every text as written.
    let (s, dir) = prose_space("prose-markdown");
    let change = |rel: &str, from: &str, to: &str| {
        let p = dir.join(rel);
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.contains(from), "{}: {}", rel, text);
        fs::write(&p, text.replace(from, to)).unwrap();
    };
    change("types/engagement.yaml", "description: Hours worked.", "description: Hours worked as the Patron agreed.");
    change("glossary.yaml", "description: What we call a job.", "description: What the Patron calls a job.");
    let said = ["Ask the (private) first.", "Hours worked as the (private) agreed.", "What the (private) calls a job."];
    let notes = s.0.join("notes");
    let o = run(&dir, &["export", "--markdown", "--out", notes.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let files = tree(&notes);
    for (rel, text) in &files {
        assert!(leaks(rel).is_empty(), "a note's file name shows {:?}: {}", leaks(rel), rel);
        assert!(leaks(text).is_empty(), "{} shows {:?}:\n{}", rel, leaks(text), text);
    }
    let all: String = files.iter().map(|(_, t)| t.as_str()).collect();
    for line in said {
        assert!(all.contains(line), "the notes don't say {:?}", line);
    }
    // read back: nothing to propose, nothing not read
    let import = |extra: &[&str]| cli_json(&dir, &[&["import", "--from-markdown", notes.to_str().unwrap(), "--into", dir.to_str().unwrap()][..], extra].concat());
    let j = import(&[]);
    assert_eq!((j["changes"].clone(), j["not_read"].clone(), j["landed"]["files"].clone()), (json!([]), json!([]), json!(0)), "{}", j);
    // edits that keep "(private)": not read, said why, nothing queued
    let note = |needle: &str| notes.join(&files.iter().find(|(_, t)| t.contains(needle)).unwrap_or_else(|| panic!("no note says {:?}", needle)).0);
    let (pref, work) = (note("Ask the (private) first."), note("Hours worked as the (private) agreed."));
    let edit = |p: &Path, from: &str, to: &str| {
        let text = fs::read_to_string(p).unwrap();
        assert!(text.contains(from), "{}: {}", p.display(), text);
        fs::write(p, text.replace(from, to)).unwrap();
    };
    edit(&pref, "When calls can happen. Ask the (private) first.", "When calls may happen. Ask the (private) first.");
    edit(&work, "Hours worked as the (private) agreed.", "Hours logged as the (private) agreed.");
    let j = import(&[]);
    assert_eq!((j["changes"].clone(), j["landed"]["files"].clone()), (json!([]), json!(0)), "{}", j);
    let why: Vec<String> = j["not_read"].as_array().unwrap().iter().map(|n| n["why"].as_str().unwrap().to_string()).collect();
    assert_eq!(why.len(), 2, "{}", j);
    assert!(why.iter().any(|w| w.starts_with("the description names a private definition, which the note shows as (private)")), "{:?}", why);
    assert!(why.iter().any(|w| w.starts_with("the description of hours names a private definition")), "{:?}", why);
    assert!(why.iter().all(|w| w.contains("Export with --include-private to edit it")), "{:?}", why);
    // an edit that takes "(private)" out is read: the sentence is the person's to drop
    edit(&pref, "When calls may happen. Ask the (private) first.", "When calls may happen.");
    let j = import(&[]);
    assert_eq!(j["changes"].as_array().map(|c| c.len()), Some(1), "{}", j);
    assert_eq!(j["landed"]["files"], 1, "{}", j);
    let queued = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| fs::read_to_string(e.unwrap().path()).unwrap()).collect::<String>();
    assert!(queued.contains("When calls may happen.") && !queued.contains("(private) first") && !queued.contains("may happen. Ask"), "{}", queued);
    // with --include-private: every text as written, and read back as nothing to propose
    let full = s.0.join("notes-private");
    let o = run(&dir, &["export", "--markdown", "--include-private", "--out", full.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let all: String = tree(&full).iter().map(|(_, t)| t.clone()).collect();
    assert!(all.contains("Ask the Patron first.") && all.contains("Hours worked as the Patron agreed.") && all.contains("What the Patron calls a job."), "{}", all);
    assert!(!all.contains("(private) first") && !all.contains("as the (private)"), "{}", all);
    let j = cli_json(&dir, &["import", "--from-markdown", full.to_str().unwrap(), "--into", dir.to_str().unwrap(), "--include-private"]);
    assert_eq!((j["changes"].clone(), j["not_read"].clone()), (json!([]), json!([])), "{}", j);
}

/// `renamed_twins`, with Preference's description naming the private entity in each: "Ask the
/// Patron first." in A, "Ask the Dragon first." in B.
fn prose_twins(tag: &str) -> (Scratch, PathBuf, PathBuf) {
    let (s, a, b) = renamed_twins(tag);
    for (dir, name) in [(&a, "Patron"), (&b, "Dragon")] {
        let p = dir.join("types/preference.yaml");
        let text = fs::read_to_string(&p).unwrap().replace("description: When calls can happen.", &format!("description: When calls can happen. Ask the {} first.", name));
        assert!(text.contains(name), "{}", text);
        fs::write(&p, text).unwrap();
    }
    (s, a, b)
}

#[test]
fn a_renamed_twin_answers_search_list_words_and_a_task_byte_for_byte_alike() {
    // A is the private fixture with Preference saying "Ask the Patron first."; B is A with every
    // private name renamed, its prose mention too ("Ask the Dragon first."). Each of A's and B's
    // private names is right in one and made up in the other: search, `list`'s `q` (every kind)
    // and a summary's `task`, on MCP, the CLI and the library, answer A and B alike, and so does
    // describe, whose "Closest:" (the CLI's "Did you mean") for a name it hasn't starts from search.
    let (_s, a, b) = prose_twins("prose-twin");
    let guesses = [
        "Patron", "patron", "Dragon", "dragon", "hourly_secret", "nightly_cost", "Engagement.hourly_secret", "bill_quietly", "send_quietly", "margin_secret", "profit_hidden", "secret_quote", "price_hidden",
        "school run", "park visit", "for_payer", "for_owner", "patrons must be vetted", "dragons must be vetted", "Patron.vetted",
    ];
    let mcp_calls = |g: &str| -> Vec<(&'static str, Json)> {
        let mut c = vec![
            ("search", json!({ "query": g })),
            ("search", json!({ "query": format!("ask the {} first", g) })),
            ("search", json!({ "query": g, "kind": "entity" })),
            ("search", json!({ "query": g, "area": "Work" })),
            ("search", json!({ "query": g, "limit": 1, "offset": 0 })),
            // an unknown name's "Closest:" starts from search
            ("describe", json!({ "name": g })),
            ("summary", json!({ "task": g })),
            ("summary", json!({ "task": format!("ask the {} first", g) })),
            ("summary", json!({ "task": g, "max_words": 40 })),
            ("summary", json!({ "task": g, "max_words": 200 })),
        ];
        for kind in ["entity", "link", "guardrail", "action", "metric", "function", "source", "word", "area", "decision"] {
            c.push(("list", json!({ "kind": kind, "q": g })));
        }
        c
    };
    for g in guesses {
        let calls = mcp_calls(g);
        let (ra, rb) = (results(&a, &calls), results(&b, &calls));
        assert_eq!(ra.len(), calls.len());
        for ((tool, args), (x, y)) in calls.iter().zip(ra.iter().zip(&rb)) {
            assert_eq!(x, y, "MCP {} {}: a right guess and a made-up name differ", tool, args);
        }
        for args in [vec!["search", g], vec!["search", g, "--json"], vec!["describe", g], vec!["summary", "--task", g], vec!["summary", "--max-words", "40", "--task", g]] {
            assert_eq!(cli_all(&a, &args), cli_all(&b, &args), "CLI {:?}: a right guess and a made-up name differ", args);
        }
        let (sa, sb) = (lorefile::Space::load(&a).unwrap(), lorefile::Space::load(&b).unwrap());
        for ask in [lorefile::SummaryAsk::new().task(g), lorefile::SummaryAsk::new().task(g).max_words(40)] {
            assert_eq!(sa.summary(&ask).unwrap(), sb.summary(&ask).unwrap(), "library summary {:?}: a right guess and a made-up name differ", g);
        }
    }
}

#[test]
fn a_tool_name_a_search_query_and_the_sql_door_tell_no_right_guess_from_a_made_up_one() {
    // the re-check of 0.4.2 (R3, sec N1): a call to a tool named the guess said a private name back
    // as `(private)`; a filtered search rewrote its own `query` field; and the SQL door rewrote a
    // literal the caller sent, and read out a private name a shown description mentions through
    // `reverse()`. A is the private fixture with Preference saying "Ask the Patron first."; B is A
    // with every private name renamed. Each guess is right in one and made up in the other.
    let (_s, a, b) = prose_twins("tool-query-sql-twin");
    let guesses = ["Patron", "Dragon", "bill_quietly", "send_quietly", "hourly_secret", "nightly_cost", "school run", "park visit", "margin_secret", "profit_hidden"];
    for g in guesses {
        // a tool named the guess
        let (ta, tb) = (results(&a, &[(g, json!({}))]), results(&b, &[(g, json!({}))]));
        assert_eq!(ta, tb, "tools/call {:?}: a right guess and a made-up name differ", g);
        assert_eq!(ta[0]["content"][0]["text"], format!("Unknown tool '{}'", g), "said back as sent");
        let mut calls: Vec<(&str, Json)> = vec![
            ("search", json!({ "query": format!("{} work", g), "kind": "entity" })),
            ("search", json!({ "query": format!("{} hours", g), "area": "Work" })),
            ("search", json!({ "query": format!("{} calls", g), "offset": 0, "limit": 5 })),
        ];
        if cfg!(feature = "duckdb") {
            calls.extend([
                ("query", json!({ "sql": format!("select '{}' as v from nodes limit 1", g) })),
                ("query", json!({ "sql": format!("select '{}' as v, 'hourly_secret' as w, 'bill_quietly' as x from nodes limit 1", g) })),
                ("query", json!({ "sql": format!("select count(*) as n from nodes where description like '%{}%'", g) })),
                ("query", json!({ "sql": format!("select count(*) as n from properties where description ilike '%{}%'", g) })),
                ("query", json!({ "sql": format!("select '{}'", g) })),
                ("query", json!({ "sql": "select reverse(description) as r from nodes where name = 'Preference'" })),
                ("query", json!({ "sql": "select substr(description, 22) as s from nodes where name = 'Preference'" })),
                ("query", json!({ "sql": "select string_agg(description, ' ') as all_text from nodes" })),
            ]);
        }
        // a query's answer says how long it took: that is not the answer
        let timeless = |r: &Json| -> Json {
            let mut r = r.clone();
            if let Some(mut j) = r["content"][0]["text"].as_str().and_then(|t| serde_json::from_str::<Json>(t).ok()) {
                if let Some(o) = j.as_object_mut() {
                    o.remove("elapsed_ms");
                }
                r["content"][0]["text"] = json!(j.to_string());
            }
            r
        };
        let (ra, rb) = (results(&a, &calls), results(&b, &calls));
        assert_eq!(ra.len(), calls.len());
        for ((tool, args), (x, y)) in calls.iter().zip(ra.iter().zip(&rb)) {
            assert_eq!(timeless(x), timeless(y), "MCP {} {}: a right guess and a made-up name differ", tool, args);
        }
        // the search's own query field is what the caller sent
        let j: Json = serde_json::from_str(ra[0]["content"][0]["text"].as_str().unwrap()).unwrap_or(Json::Null);
        if j.is_object() {
            assert_eq!(j["query"], format!("{} work", g), "{}", j);
        }
    }
    if cfg!(feature = "duckdb") {
        // with no guess at all, the SQL door reads the shown description as the caller reads it
        let r = results(&a, &[("query", json!({ "sql": "select reverse(description) as r, description as d from nodes where name = 'Preference'" }))]);
        let t = r[0]["content"][0]["text"].as_str().unwrap();
        assert!(!t.contains("nortaP") && !t.contains("Patron") && t.contains("Ask the (private) first."), "{}", t);
        // a caller's literal is said back as sent, private name or not
        let r = results(&a, &[("query", json!({ "sql": "select 'Patron' as v, 'school run' as w from nodes limit 1" }))]);
        let t = r[0]["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("\"v\": \"Patron\"") && t.contains("\"w\": \"school run\""), "{}", t);
        // asked with include_private, the tables hold the text as written
        let r = results(&a, &[("query", json!({ "sql": "select description as d from nodes where name = 'Preference'", "include_private": true }))]);
        assert!(r[0]["content"][0]["text"].as_str().unwrap().contains("Ask the Patron first."), "{}", r[0]);
    }
}

#[test]
fn a_renamed_twin_prints_a_shown_description_and_exports_byte_for_byte_alike() {
    // A's Preference says "Ask the Patron first.", B's "Ask the Dragon first.", each naming its
    // own private entity. Without --include-private the CLI's reads and the exports write that
    // text as MCP does, so A and B print the same bytes: for each guess the twin tests send, and
    // for the reads and exports that send none.
    let (s, a, b) = prose_twins("prose-twin-print");
    let guesses = [
        "Patron", "patron", "Dragon", "dragon", "hourly_secret", "nightly_cost", "Engagement.hourly_secret", "bill_quietly", "send_quietly", "margin_secret", "profit_hidden", "secret_quote", "price_hidden",
        "school run", "park visit", "for_payer", "for_owner", "patrons must be vetted", "dragons must be vetted", "Patron.vetted",
    ];
    for g in guesses {
        let asked = format!("ask the {} first", g);
        for args in [vec!["search", asked.as_str()], vec!["search", asked.as_str(), "--json"], vec!["summary", "--task", asked.as_str()], vec!["summary", "--task", asked.as_str(), "--max-words", "200"], vec!["describe", g, "--json"], vec!["rules", g, "--json"], vec!["neighbors", g, "--json"]] {
            assert_eq!(cli_all(&a, &args), cli_all(&b, &args), "CLI {:?}: a right guess and a made-up name differ", args);
        }
    }
    let reads: Vec<Vec<&str>> = vec![
        vec!["summary"],
        vec!["describe", "Preference"],
        vec!["describe", "Preference", "--json"],
        vec!["describe", "Work"],
        vec!["search", "first"],
        vec!["search", "first", "--json"],
        vec!["neighbors", "Preference", "--json"],
        vec!["where", "Preference"],
        vec!["rules", "Engagement", "--json"],
        vec!["export", "--ossie"],
        vec!["export", "--ossie", "--json"],
    ];
    let rdf: Vec<Vec<&str>> = if cfg!(feature = "rdf") { ["turtle", "jsonld", "ntriples", "rdfxml"].iter().map(|f| vec!["export", "--rdf", "--format", f]).collect() } else { vec![] };
    for args in reads.iter().chain(&rdf) {
        let (x, y) = (cli_all(&a, args), cli_all(&b, args));
        assert_eq!(x, y, "CLI {:?}: A and B differ", args);
        assert!(x.2 && !x.0.contains("Patron") && !x.0.contains("Dragon"), "{:?}: {:?}", args, x);
    }
    // and an export written to a folder: the same files, byte for byte
    let (fa, fb) = (s.0.join("export-a"), s.0.join("export-b"));
    assert!(run(&a, &["export", "--ossie", "--out", fa.to_str().unwrap()]).status.success());
    assert!(run(&b, &["export", "--ossie", "--out", fb.to_str().unwrap()]).status.success());
    let files = |d: &Path| -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), fs::read_to_string(&p).unwrap())).collect();
        out.sort();
        out
    };
    assert_eq!(files(&fa), files(&fb));
    // and the Markdown notes (0.4.3): the same files, byte for byte
    let (ma, mb) = (s.0.join("notes-a"), s.0.join("notes-b"));
    assert!(run(&a, &["export", "--markdown", "--out", ma.to_str().unwrap()]).status.success());
    assert!(run(&b, &["export", "--markdown", "--out", mb.to_str().unwrap()]).status.success());
    let (ta, tb) = (tree(&ma), tree(&mb));
    assert!(ta.iter().any(|(_, t)| t.contains("Ask the (private) first.")), "{:?}", ta);
    assert_eq!(ta, tb);
}

#[test]
fn a_change_to_a_private_definition_is_still_refused_by_name() {
    let s = Scratch::new("twin-change");
    let a = twin(&s, "a", true, true, 0);
    let steps = json!([{ "n": 1, "action": "read the client list", "result": "one client" }]);
    let r = tools(
        &a,
        true,
        &[
            ("propose_patch", json!({ "op": "add_term", "term": "sponsor", "means": "Client", "description": "Who pays.", "reason": "r" })),
            ("learn_run", json!({ "run_name": "clients, 5 Dec", "run_at": "2026-12-05", "steps": steps, "claims": [{ "op": "set_type_description", "type": "Client", "text": "Who pays.", "evidence_step": 1 }] })),
            ("learn_file", json!({ "file_name": "clients.csv", "entity": "Client", "columns": [{ "name": "client_id", "examples": ["C-1"] }] })),
        ],
    );
    for x in &r {
        assert_eq!(answer(x), not_shown("Client"), "{}", x);
    }
    let space = lorefile::Space::load(&a).unwrap();
    match space.plan(&lorefile::Change::ops([json!({ "op": "add_term", "term": "sponsor", "means": "Client", "description": "Who pays." })])) {
        Err(lorefile::Error::Refused { message }) => assert_eq!(message, not_shown("Client")),
        other => panic!("{:?}", other.map(|p| p.summary)),
    }
}

// ---------------- a summary under 100 words (#37) ----------------

#[test]
fn a_compact_summary_names_no_private_definition() {
    let dir = root().join("tests/fixtures/private");
    let calls: Vec<(&str, Json)> = vec![
        ("summary", json!({ "max_words": 60 })),
        ("summary", json!({ "max_words": 40 })),
        ("summary", json!({ "task": "log hours for a payer and quote a secret rate", "max_words": 60 })),
        ("summary", json!({ "task": "bill quietly", "max_words": 10 })),
    ];
    for ((_, args), r) in calls.iter().zip(tools(&dir, false, &calls)) {
        let t = answer(&r);
        assert_eq!(r["result"]["isError"], Json::Null, "{}: {}", args, t);
        let said = without_own_words(&t, args);
        assert!(leaks(&said).is_empty(), "{} shows {:?}:\n{}", args, leaks(&said), t);
        assert!(!t.contains("private"), "under 100 words nothing private is counted either: {}", t);
    }
}
