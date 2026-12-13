//! 0.4.15: an agent that rewrites a definition hears what is still wrong in it. Live, on 0.4.14, a chat
//! agent asked to fix its earlier suggestion (already accepted, so on main with five warnings) only reworded
//! four descriptions, heard nothing (every answer listed only the warnings a suggestion adds) and said it
//! compiled cleanly. Now `propose_patch`, `propose_change` and `propose_bundle` list the warnings already
//! there in what they touch, apart from what they add, each with the op that fixes it; `describe` and
//! `where_is` carry an entity's or a link's own; `summary` counts them. The space is
//! tests/fixtures/agency-onboarding/before (every name made up), as if accepted.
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

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

/// The weak suggestion's files, on main: what the live space held after the first Accept.
fn accepted_space(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-still-open-{}-{}-{}", tag, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&fixture("before"), &dir);
    dir
}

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
    String::from_utf8_lossy(&out.stdout).lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn call(id: u64, name: &str, args: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}

fn text(reply: &Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn answer(reply: &Value) -> Value {
    serde_json::from_str(&text(reply)).unwrap_or_else(|_| panic!("not JSON: {}", reply))
}

fn codes(list: &Value) -> Vec<String> {
    let mut out: Vec<String> = list.as_array().into_iter().flatten().map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["subject"]["name"].as_str().unwrap_or(""))).collect();
    out.sort();
    out
}

/// One file of the space with its description line changed: what the agent sent live.
fn reworded(dir: &Path, file: &str, from: &str, to: &str) -> Value {
    let text = fs::read_to_string(dir.join(file)).unwrap();
    assert!(text.contains(from), "{}", file);
    json!({ "path": file, "content": text.replace(from, to) })
}

#[test]
fn a_bundle_rewording_definitions_hears_what_is_still_open_in_them_and_only_there() {
    let dir = accepted_space("bundle");
    let files = vec![
        reworded(&dir, "types/media_spend_daily.yaml", "Marketing Data v1 paid-media input.", "The paid-media input every client sends."),
        reworded(&dir, "types/business_revenue_daily.yaml", "Marketing Data v1 business outcome input.", "The revenue input every client sends."),
        reworded(&dir, "types/client.yaml", "A company being onboarded.", "A company we are onboarding."),
        reworded(&dir, "types/marketing_data_contract.yaml", "A versioned data contract", "A versioned contract"),
    ];
    let r = talk(&dir, &[call(1, "propose_bundle", json!({ "files": files, "reason": "Fix the earlier version in place." }))]);
    let j = answer(&r[0]);
    assert_eq!((j["ok"].clone(), j["warnings"].clone()), (json!(true), json!(0)), "it adds nothing wrong: {}", j);
    assert!(j.get("diagnostics").is_none(), "{}", j);
    // what was already wrong in the four definitions it rewrote, apart from what it adds, with the op for each
    assert_eq!(codes(&j["still_open"]), ["W171 BusinessRevenueDaily", "W171 MediaSpendDaily", "W172 BusinessRevenueDaily", "W172 MediaSpendDaily"], "{}", j);
    let w171 = j["still_open"].as_array().unwrap().iter().find(|d| d["code"] == "W171").unwrap();
    assert!(w171["fix"].as_str().unwrap().contains("set_key"), "{}", w171);
    let w172 = j["still_open"].as_array().unwrap().iter().find(|d| d["code"] == "W172").unwrap();
    assert!(w172["fix"].as_str().unwrap().contains("set_relationship_via"), "{}", w172);
    let fix = j["fix_first"].as_str().unwrap();
    assert!(fix.starts_with("4 warnings were already in what you changed and still open (`still_open`)."), "{}", fix);
    assert!(fix.contains(&format!("`replaces: \"{}\"`", j["queued"].as_str().unwrap())), "{}", fix);
    // the mapping it never touched keeps its W173 to itself
    assert!(!j.to_string().contains("MarketingTableMapping"), "{}", j);

    // a bundle touching only an entity with no warning hears nothing
    let brand = vec![reworded(&dir, "types/brand.yaml", "The business or brand", "The brand")];
    let r = talk(&dir, &[call(1, "propose_bundle", json!({ "files": brand }))]);
    let j = answer(&r[0]);
    assert!(j.get("still_open").is_none() && j.get("fix_first").is_none(), "{}", j);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_corrected_shape_sent_onto_the_accepted_space_leaves_nothing_open_in_what_it_sends() {
    let dir = accepted_space("corrected");
    let files: Vec<Value> = ["sources/acme_warehouse.yaml", "types/brand.yaml", "types/business_revenue_daily.yaml", "types/client.yaml", "types/media_spend_daily.yaml"]
        .iter()
        .map(|f| json!({ "path": f, "content": fs::read_to_string(fixture("after").join(f)).unwrap() }))
        .collect();
    let r = talk(&dir, &[call(1, "propose_bundle", json!({ "files": files, "reason": "The same notes, modelled." }))]);
    let j = answer(&r[0]);
    assert_eq!(j["ok"], true, "{}", j);
    assert!(j.get("still_open").is_none(), "{}", j);
    assert!(!codes(&j["diagnostics"]).iter().any(|c| c.starts_with("W171") || c.starts_with("W172") || c.starts_with("W173")), "{}", j);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn describe_where_is_and_summary_say_what_is_still_open() {
    let dir = accepted_space("read");
    let r = talk(&dir, &[call(1, "describe", json!({ "name": "MediaSpendDaily" })), call(2, "where_is", json!({ "type": "MarketingTableMapping" })), call(3, "summary", json!({})), call(4, "describe", json!({ "name": "Brand" })), call(5, "describe", json!({ "name": "MediaSpendDaily.defined_by_contract" }))]);
    let d = answer(&r[0]);
    let open: Vec<&str> = d["open_warnings"].as_array().unwrap_or_else(|| panic!("{}", d)).iter().map(|w| w["code"].as_str().unwrap()).collect();
    assert_eq!(open, ["W171", "W172"], "{}", d["open_warnings"]);
    assert!(d["open_warnings"][0]["text"].as_str().unwrap().starts_with("entity `MediaSpendDaily` has fields and no key"));
    assert!(d["open_warnings"][0]["fix"].as_str().unwrap().contains("set_key"));
    let w = answer(&r[1]);
    assert_eq!(w["open_warnings"][0]["code"], "W173", "{}", w);
    let s = text(&r[2]);
    assert!(s.contains("Still open in how this space is modelled: 2 entities with no key (W171), 2 links that connect nothing (W172), 1 entity keeping where data lives as text (W173). `describe` shows each with the op that fixes it: "), "{}", s);
    assert!(answer(&r[3]).get("open_warnings").is_none(), "Brand has none");
    let link = answer(&r[4]);
    assert_eq!(link["open_warnings"][0]["code"], "W172", "{}", link);
    let _ = fs::remove_dir_all(&dir);
}

/// The one-op path: rewording keeps what is still open apart; `set_key` and `set_relationship_via` fix it.
#[test]
fn propose_patch_hears_what_is_still_open_and_set_key_fixes_it() {
    let dir = accepted_space("patch");
    let r = talk(
        &dir,
        &[
            call(1, "propose_patch", json!({ "op": "set_type_description", "type": "MediaSpendDaily", "text": "The paid-media input every client sends.", "reason": "r" })),
            call(2, "propose_patch", json!({ "op": "set_key", "type": "MediaSpendDaily", "key": ["date", "location", "campaign_id"], "reason": "One row per day, place and campaign." })),
            call(3, "propose_patch", json!({ "op": "set_key", "type": "MediaSpendDaily", "key": ["day"], "reason": "r" })),
        ],
    );
    let j = answer(&r[0]);
    assert_eq!(codes(&j["still_open"]), ["W171 MediaSpendDaily", "W172 MediaSpendDaily"], "{}", j);
    assert!(!codes(&j["diagnostics"]).iter().any(|c| c.starts_with("W171") || c.starts_with("W172")), "kept apart: {}", j);
    assert!(j["fix_first"].as_str().unwrap().starts_with("2 warnings were already in what you changed and still open"), "{}", j);
    // the key, through the queue: the suggestion no longer has W171, and W172 is still open
    let k = answer(&r[1]);
    assert_eq!(k["ok"], true, "{}", k);
    assert_eq!(codes(&k["still_open"]), ["W172 MediaSpendDaily"], "{}", k);
    let queued = k["queued"].as_str().unwrap();
    let p: Value = serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", queued))).unwrap()).unwrap();
    let content = p["content"].as_str().unwrap();
    assert!(content.contains("date:\n    type: date\n    key: true") || content.contains("key: true"), "{}", content);
    assert_eq!(r[2]["result"]["isError"], true, "{}", r[2]);
    assert!(text(&r[2]).contains("MediaSpendDaily has no field `day`"), "{}", text(&r[2]));
    let _ = fs::remove_dir_all(&dir);
}
