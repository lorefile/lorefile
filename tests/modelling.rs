//! 0.4.14: an agent models things the right way on its own. Lorefile's instructions say how, and its
//! checks answer at the moment the agent suggests, so it corrects itself before a person reads the
//! suggestion. The fixture is a real agent's suggestion from a client's onboarding thread, with every
//! name made up (tests/fixtures/agency-onboarding): `before/` as it was sent, `after/` in the shape
//! Lorefile can use.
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
    assert_eq!(j["warnings"], 5, "{}", j);
    assert_eq!(
        codes(&j),
        ["W171 BusinessRevenueDaily", "W171 MediaSpendDaily", "W172 BusinessRevenueDaily", "W172 MediaSpendDaily", "W173 MarketingTableMapping"],
        "{}",
        j
    );
    let said = |code: &str, about: &str| j["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == code && d["subject"]["name"] == about).unwrap()["message"].as_str().unwrap().to_string();
    assert!(said("W171", "MediaSpendDaily").starts_with("entity `MediaSpendDaily` has fields and no key"), "{}", j);
    assert!(said("W172", "MediaSpendDaily").starts_with("link `MediaSpendDaily.defined_by_contract` joins MediaSpendDaily to MarketingDataContract, but no field says which rows go together"), "{}", j);
    assert!(said("W173", "MarketingTableMapping").starts_with("entity `MarketingTableMapping` keeps `schema_name`, `warehouse` and `table_name` as text. This looks like where data lives: use a source and a binding."), "{}", j);
    let first = j["queued"].as_str().unwrap().to_string();
    assert!(j["fix_first"].as_str().unwrap().contains(&format!("`replaces: \"{}\"`", first)), "{}", j);

    // the corrected files, in place of the first: one suggestion waits, and it hears nothing
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": bundle_files(&fixture("after")), "reason": "The same notes, modelled", "replaces": first }))]);
    let j = answer(&r[1]);
    assert_eq!((j["ok"].clone(), j["warnings"].clone(), j["replaced"].clone()), (json!(true), json!(0), json!(first)), "{}", j);
    assert!(j.get("diagnostics").is_none() && j.get("fix_first").is_none(), "{}", j);
    assert_eq!(proposal(&dir, &first)["status"], "replaced");
    assert_eq!(proposal(&dir, j["queued"].as_str().unwrap())["status"], "pending");
    let _ = fs::remove_dir_all(&dir);
}

/// The corrected shape on its own: a source with `status: proposed`, templates with keys whose tables
/// are their kinds, open questions as decisions. None of the three warnings, and no other.
#[test]
fn the_corrected_shape_hears_none_of_them() {
    let dir = empty_space("good");
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": bundle_files(&fixture("after")), "reason": "Onboarding notes, modelled" }))]);
    let j = answer(&r[1]);
    assert_eq!((j["ok"].clone(), j["warnings"].clone()), (json!(true), json!(0)), "{}", j);
    assert!(codes(&j).is_empty(), "{}", j);
    // and `validate` on the folder as it would be after Accept says the same
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir", fixture("after").to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagnostics"], json!([]), "{}", v);
    let before = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir", fixture("before").to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&before.stdout).unwrap();
    assert_eq!(v["diagnostics"].as_array().map(|a| a.len()), Some(5), "{}", v);
    let _ = fs::remove_dir_all(&dir);
}

/// `replaces` names only a bundle of the caller's own that still waits: anything else is refused and
/// nothing is queued.
#[test]
fn replaces_names_only_the_callers_own_waiting_bundle() {
    let dir = empty_space("replaces");
    let files = bundle_files(&fixture("after"));
    let r = talk(&dir, &[], &[serde_json::from_str(INIT).unwrap(), call(2, "propose_bundle", json!({ "files": files, "replaces": "p-nothing-here" })), call(3, "propose_bundle", json!({ "files": files, "replaces": "../../etc/passwd" }))]);
    for reply in &r[1..] {
        assert_eq!(reply["result"]["isError"], true, "{}", reply);
        assert!(answer(reply)["text"].as_str().unwrap().contains("which is not a bundle of yours still waiting for review (nothing was queued)"), "{}", reply);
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
        "Where an entity's rows live goes in a source and the entity's binding (`add_source`, then `set_source`), never in text fields like `table_name` or `warehouse`.",
        "A system nobody has confirmed yet is a source with `status: proposed`.",
        "Every link says how its rows meet: `via:` names the field holding the other end's key, or the link has its own table, or it says `resolved: elsewhere`.",
        "An open question is a `decided:` entry with `status: open` on the definition it is about, never a text field saying \"Open: …\"; it lands in To settle for a person.",
        "Every propose answer lists the warnings your change adds: fix them before you say it is done.",
        "When several clients', brands' or regions' tables share one set of columns, make the columns one entity (the template, with its key) and each table a kind of it with its own source; `rows: kinds` on the template reads them all as one.",
    ] {
        assert!(text.contains(said), "missing {:?} in {}", said, text);
    }
    assert!(!text.contains("Use `extends` when the user asks for it"), "the old kinds sentence steered agents away from templates: {}", text);
    let _ = fs::remove_dir_all(&dir);
}
