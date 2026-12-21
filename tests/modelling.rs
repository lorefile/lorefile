//! 0.4.14: an agent models things the right way on its own. Lorefile's instructions say how, and its
//! checks answer at the moment the agent suggests, so it corrects itself before a person reads the
//! suggestion. The fixture is a real agent's suggestion from a client's onboarding thread, with every
//! name made up (tests/fixtures/agency-onboarding): `before/` as it was sent, `after/` in the shape
//! Lorefile can use and nothing the thread didn't say, `later/` once the client named its tables.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixture(which: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agency-onboarding").join(which)
}

/// A space of its own holding only `ontology.yaml`: where the agent's suggestion lands.
fn empty_space(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-modelling-{}-{}-{}", tag, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: acme-onboarding\nformat: 5\n").unwrap();
    dir
}

/// Every file of a fixture folder as `propose_bundle` takes it: its path inside the space and its text.
fn bundle_files(root: &Path) -> Vec<Value> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<Value>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(root, &p, out);
            } else if p.extension().is_some_and(|x| x == "yaml") {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.push(json!({ "path": rel, "content": fs::read_to_string(&p).unwrap() }));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// Send JSON-RPC lines to `lorefile mcp` and get one reply per request, in order.
fn talk(dir: &Path, extra: &[&str], requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("binary starts");
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("valid JSON per line")).collect()
}

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"chat"}}}"#;

fn call(id: u64, name: &str, args: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}

/// A tool's answer, parsed: every write answers with JSON text.
fn answer(reply: &Value) -> Value {
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("");
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "text": text, "isError": reply["result"]["isError"] }))
}

/// The codes and subjects of an answer's diagnostics: `W171 MediaSpendDaily`.
fn codes(j: &Value) -> Vec<String> {
    let mut out: Vec<String> = j["diagnostics"].as_array().into_iter().flatten().map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["subject"]["name"].as_str().unwrap_or(""))).collect();
    out.sort();
    out
}

fn proposal(dir: &Path, id: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join(".lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap()
}

/// The suggestion with the four weak spots: `propose_bundle` queues it, and its answer names the three
/// new warnings in words, with what to do. The corrected files, sent with `replaces`, take its place.
#[test]
fn propose_bundle_answers_the_weak_suggestion_with_three_warnings_and_the_fix_replaces_it() {
    let dir = empty_space("weak");
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": bundle_files(&fixture("before")), "reason": "Onboarding notes from the client thread" }))]);
    let j = answer(&r[1]);
    assert_eq!(j["ok"], true, "{}", j);
    // the open question kept as text ("Open: confirm …") is W175 from 0.4.18; the rule kept as an open question ("Record the
    // onboarding context while leaving … unconfirmed.") is W184 from 0.4.21
    assert_eq!(j["warnings"], 7, "{}", j);
    assert_eq!(
        codes(&j),
        ["W171 BusinessRevenueDaily", "W171 MediaSpendDaily", "W172 BusinessRevenueDaily", "W172 MediaSpendDaily", "W173 MarketingTableMapping", "W175 Client", "W184 Client"],
        "{}",
        j
    );
    let said = |code: &str, about: &str| j["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == code && d["subject"]["name"] == about).unwrap()["message"].as_str().unwrap().to_string();
    assert!(said("W171", "MediaSpendDaily").starts_with("entity `MediaSpendDaily` has fields and no key"), "{}", j);
    assert!(said("W172", "MediaSpendDaily").starts_with("link `MediaSpendDaily.defined_by_contract` joins MediaSpendDaily to MarketingDataContract, but no field says which rows go together"), "{}", j);
    assert!(said("W173", "MarketingTableMapping").starts_with("entity `MarketingTableMapping` keeps `schema_name`, `warehouse` and `table_name` as text. This looks like where data lives: use a source and a binding."), "{}", j);
    let first = j["queued"].as_str().unwrap().to_string();
    let fix = j["fix_first"].as_str().unwrap();
    assert!(fix.starts_with("7 warnings above. Fix each one you can from what you were told, never by inventing a table or a name") && fix.contains(&format!("`replaces: \"{}\"`", first)), "{}", j);

    // a corrected bundle that doesn't compile is refused, and the first one still waits
    let broken = vec![json!({ "path": "types/broken.yaml", "content": "entity: Broken\nextends: Nowhere\n" })];
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": broken, "replaces": first }))]);
    assert_eq!(r[1]["result"]["isError"], true, "{}", r[1]);
    assert_eq!(proposal(&dir, &first)["status"], "pending");

    // the corrected files, in place of the first: one suggestion waits, and it hears nothing
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": bundle_files(&fixture("after")), "reason": "The same notes, modelled", "replaces": first }))]);
    let j = answer(&r[1]);
    assert_eq!((j["ok"].clone(), j["warnings"].clone(), j["replaced"].clone()), (json!(true), json!(0), json!(first)), "{}", j);
    assert!(j.get("diagnostics").is_none() && j.get("fix_first").is_none(), "{}", j);
    assert_eq!(proposal(&dir, &first)["status"], "replaced");
    assert_eq!(proposal(&dir, j["queued"].as_str().unwrap())["status"], "pending");
    let _ = fs::remove_dir_all(&dir);
}

/// The corrected shape on its own: a source with `status: proposed`, templates with keys, open
/// questions as decisions; and later, each named table a kind of its template with its own source.
/// None of the three warnings, and no other.
#[test]
fn the_corrected_shape_hears_none_of_them() {
    for which in ["after", "later"] {
        let dir = empty_space(which);
        let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": bundle_files(&fixture(which)), "reason": "Onboarding notes, modelled" }))]);
        let j = answer(&r[1]);
        assert_eq!((j["ok"].clone(), j["warnings"].clone()), (json!(true), json!(0)), "{}: {}", which, j);
        assert!(codes(&j).is_empty(), "{}: {}", which, j);
        // and `validate` on the folder as it would be after Accept says the same
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir", fixture(which).to_str().unwrap()]).output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["diagnostics"], json!([]), "{}: {}", which, v);
        let _ = fs::remove_dir_all(&dir);
    }
    // what's still open lands in To settle; a named table's system says it doesn't exist yet
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["where", "AcmeShopSpendByState", "--no-examples", "--dir", fixture("later").to_str().unwrap()]).output().unwrap();
    let w: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(w["hint"].as_str().unwrap().contains("doesn't exist yet"), "{}", w);
    let dir = empty_space("settle");
    for f in bundle_files(&fixture("after")) {
        let to = dir.join(f["path"].as_str().unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, f["content"].as_str().unwrap()).unwrap();
    }
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "list", json!({ "kind": "decision", "status": "open" }))]);
    let open = r[1]["result"]["content"][0]["text"].as_str().unwrap().to_string();
    for q in ["Which tables hold each brand's spend", "Which brands will be measured?", "Is BigQuery the warehouse", "Is Acme Agency the measured business"] {
        assert!(open.contains(q), "{:?} is to settle: {}", q, open);
    }
    let before = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir", fixture("before").to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&before.stdout).unwrap();
    assert_eq!(v["diagnostics"].as_array().map(|a| a.len()), Some(7), "{}", v);
    assert!(v["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "W184"), "the rule kept as an open question: {}", v);
    assert!(v["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "W175"), "the open question kept as text: {}", v);
    let _ = fs::remove_dir_all(&dir);
}

/// `replaces` names only a bundle of the caller's own that still waits: anything else is refused and
/// nothing is queued.
#[test]
fn replaces_names_only_the_callers_own_waiting_bundle() {
    let dir = empty_space("replaces");
    let files = bundle_files(&fixture("after"));
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": files, "replaces": "p-nothing-here" })), call(3, "propose_bundle", json!({ "files": files, "replaces": "../../etc/passwd" }))]);
    let r2 = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": files, "replaces": "C:\\x" })), call(3, "propose_bundle", json!({ "files": files, "replaces": "\\\\host\\share\\x" })), call(4, "propose_bundle", json!({ "files": files, "replaces": 7 }))]);
    for reply in r[1..].iter().chain(&r2[1..]) {
        assert_eq!(reply["result"]["isError"], true, "{}", reply);
        let said = answer(reply)["text"].as_str().unwrap().to_string();
        assert!(said.starts_with("`replaces` must name a suggestion of yours still waiting for review"), "{}", reply);
        assert!(!said.contains("p-nothing-here") && !said.contains("passwd") && !said.contains("host"), "the id is never said back: {}", said);
    }
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing queued");
    // another caller's bundle is not yours to replace
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": files }))]);
    let theirs = answer(&r[1])["queued"].as_str().unwrap().to_string();
    let other = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"someone-else"}}}"#;
    let r = talk(&dir, &[], &[serde_json::from_str(other).unwrap(), call(2, "propose_bundle", json!({ "files": files, "replaces": theirs }))]);
    assert_eq!(r[1]["result"]["isError"], true, "{}", r[1]);
    assert_eq!(proposal(&dir, &theirs)["status"], "pending");
    let _ = fs::remove_dir_all(&dir);
}

/// The one-op path hears the same: an entity with no key from `add_type`, and a source an agent marks
/// `status: proposed` with `add_source` (a word that isn't a status is refused).
#[test]
fn propose_patch_hears_w171_and_add_source_takes_a_status() {
    let dir = empty_space("patch");
    let r = talk(
        &dir,
        &[],
        &[
            serde_json::from_str(INIT).unwrap(),
            call(2, "propose_patch", json!({ "op": "add_type", "name": "MediaSpendDaily", "description": "Paid-media spend per day.", "properties": { "date": "date", "location": "string", "spend": "number" }, "reason": "the client's spend table" })),
            call(3, "propose_patch", json!({ "op": "add_source", "connection": "acme_warehouse", "kind": "bigquery", "status": "proposed", "description": "Suggested, not confirmed.", "reason": "the warehouse the client named" })),
            call(4, "propose_patch", json!({ "op": "add_source", "connection": "acme_other", "kind": "bigquery", "status": "maybe", "reason": "x" })),
        ],
    );
    let added = answer(&r[1]);
    assert!(codes(&added).contains(&"W171 MediaSpendDaily".to_string()), "{}", added);
    let source = answer(&r[2]);
    assert_ne!(r[2]["result"]["isError"], true, "{}", r[2]);
    let queued = source["queued"].as_str().or_else(|| source["proposal"].as_str()).unwrap_or("");
    let text = if queued.is_empty() { fs::read_to_string(dir.join("sources/acme_warehouse.yaml")).unwrap_or_default() } else { proposal(&dir, queued).to_string() };
    assert!(text.contains("status: proposed"), "{} {}", source, text);
    assert_eq!(r[3]["result"]["isError"], true, "{}", r[3]);
    assert!(r[3]["result"]["content"][0]["text"].as_str().unwrap().contains("status is one of live, planned, proposed (not `maybe`)"), "{}", r[3]);
    let _ = fs::remove_dir_all(&dir);
}

/// What every agent that may suggest is told at `initialize` (0.4.14): keys, sources and bindings, a
/// proposed system, links that say how rows meet, open questions as decisions, templates and kinds.
/// (A connection that only reads: `mcp::tests::a_reader_hears_the_kinds_sentence_for_reading`.)
#[test]
fn the_instructions_say_how_to_model() {
    let dir = empty_space("words");
    let full = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap()]);
    let text = full[0]["result"]["instructions"].as_str().unwrap();
    for said in [
        "Every entity says how its rows are told apart: a key, one field with `key: true` or several together (`date`, `location` and `campaign_id`).",
        "Where an entity's rows live goes in a source and the entity's binding (`add_source`, then `set_source`), never in text fields like `table_name` or `warehouse`, nor in `extra:`.",
        "A system nobody has confirmed yet is a source with `status: proposed`.",
        "Never invent a table, a field, a key or a name nobody gave you: leave it out and ask with a `decided:` entry, `status: open`.",
        "A link is only for rows that name each other: when no row of one names a row of the other, there is no link; say it in the description.",
        "Every link says how its rows meet: a field named as the other end's key is enough; otherwise `via:` names the field, on either end, that holds the other end's key, or the link has its own table, or it says `resolved: elsewhere` (the pairs are kept where a check can't read them).",
        "An open question is a `decided:` entry with `status: open` on the definition it is about, never a text field saying \"Open: …\"; it lands in To settle for a person.",
        "Every propose answer lists the warnings your change adds and those still there in what it touched (`still_open`), most with a `fix`: fix each one you can from what you were told, send the corrected suggestion with `replaces` set to the `queued` id so the person reviews only that one, and tell the user which you left and why.",
        "Before you add an entity, a link, a word or a metric, look at what is there (`summary`, `search`, `describe`): many people's agents write to one space, so extend what exists (a field, a row, a link, or a kind with `extends`), change what a definition says only when you were told it is wrong, and add a new one only when nothing fits, saying in its description how it differs.",
        "A column a table may have is a field of its entity, even when only some tables have it: a field that is not a key may be empty unless `required: true`, so say in its description when it is empty; never list columns with their types as text in another record.",
        "When one entity relates to another in two roles (the client that signs, the agency that supplies its data), give each role its own field holding the other's key and its own link (`via:` that field, its role in the description), never a sentence in a text field.",
        "When two or more clients', brands' or regions' tables share one set of columns, make the columns one entity (the template, with its key) and each table a kind of it with its own source, when the business reads them side by side; when each customer will read its own definitions (a customer key), suggest a space per customer on a shared base instead (the layout of spaces), and ask the user when you can't tell.",
        "One table holding every brand, with a column saying which, is one entity with that column in its key.",
    ] {
        assert!(text.contains(said), "missing {:?} in {}", said, text);
    }
    assert!(!text.contains("Use `extends` when the user asks for it"), "the old kinds sentence steered agents away from templates: {}", text);
    assert!(!text.contains("rows: kinds"), "one brand's state and DMA tables are the same spend twice: {}", text);
    // the tools that write say it too, for a client that never shows the model these words
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })]);
    for tool in r[1]["result"]["tools"].as_array().unwrap().iter().filter(|t| ["propose_patch", "propose_change", "propose_bundle"].contains(&t["name"].as_str().unwrap_or(""))) {
        let d = tool["description"].as_str().unwrap();
        assert!(d.contains("key") && d.contains("a source and a binding") && d.contains("`status: open`"), "{}: {}", tool["name"], d);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A link's warning can be answered with one op (the 0.4.14 review): `add_relationship` takes `via`
/// and `resolved`, and `set_relationship_via` says how an existing link's rows meet.
#[test]
fn propose_patch_can_say_how_a_links_rows_meet() {
    let dir = empty_space("via");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("types/contract.yaml"), "entity: Contract\ndescription: c\nproperties: { contract_id: { type: string, key: true } }\n").unwrap();
    fs::write(dir.join("types/spend.yaml"), "entity: Spend\ndescription: s\nproperties: { spend_id: { type: string, key: true }, contract_ref: string }\nrelationships:\n  defined_by: { to: Contract, cardinality: many-to-one }\n").unwrap();
    let r = talk(
        &dir,
        &["--allow-edit", "--no-history"],
        &[
            serde_json::from_str(INIT).unwrap(),
            call(2, "propose_patch", json!({ "op": "set_relationship_via", "type": "Spend", "relationship": "defined_by", "via": "contract_ref", "reason": "r" })),
            call(3, "propose_patch", json!({ "op": "add_relationship", "type": "Spend", "name": "billed_under", "to": "Contract", "via": "contract_ref", "reason": "r" })),
            call(4, "propose_patch", json!({ "op": "add_relationship", "type": "Contract", "name": "audited_in", "to": "Spend", "resolved": "elsewhere", "description": "The audit file holds the pairs.", "reason": "r" })),
            call(5, "propose_patch", json!({ "op": "add_relationship", "type": "Spend", "name": "odd", "to": "Contract", "resolved": "there", "reason": "r" })),
        ],
    );
    for (i, reply) in r[1..4].iter().enumerate() {
        let j = answer(reply);
        assert_eq!(j["ok"], true, "{}: {}", i, j);
        assert!(!codes(&j).iter().any(|c| c.starts_with("W172")), "{}: {}", i, j);
    }
    let spend = fs::read_to_string(dir.join("types/spend.yaml")).unwrap();
    assert!(spend.contains("via: contract_ref"), "{}", spend);
    assert_eq!(r[4]["result"]["isError"], true, "{}", r[4]);
    assert!(r[4]["result"]["content"][0]["text"].as_str().unwrap().contains("`resolved` is `elsewhere`"), "{}", r[4]);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagnostics"], json!([]), "{}", v);
    let _ = fs::remove_dir_all(&dir);
}

/// A bundle with more warnings than its answer lists: the first 20 in words, the rest counted.
#[test]
fn a_bundle_answer_lists_twenty_warnings_and_counts_the_rest() {
    let dir = empty_space("many");
    let files: Vec<Value> = (0..23).map(|i| json!({ "path": format!("types/t{}.yaml", i), "content": format!("entity: Table{}\ndescription: t\nproperties: {{ day: date, amount: number }}\n", i) })).collect();
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": files }))]);
    let j = answer(&r[1]);
    assert_eq!((j["warnings"].clone(), j["diagnostics"].as_array().map(|a| a.len()), j["more_warnings"].clone()), (json!(23), Some(20), json!(3)), "{}", j);
    assert!(j["fix_first"].as_str().unwrap().starts_with("23 warnings: the first 20 above, the rest counted in `more_warnings`."), "{}", j);
    let _ = fs::remove_dir_all(&dir);
}
