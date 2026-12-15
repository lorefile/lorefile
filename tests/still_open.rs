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
    // and, from 0.4.18, the open question the client's row keeps as text ("Open: confirm …", W175); from 0.4.21 the
    // row's open entry that is a rule ("Record the onboarding context while leaving … unconfirmed", W184)
    assert_eq!(codes(&j["still_open"]), ["W171 BusinessRevenueDaily", "W171 MediaSpendDaily", "W172 BusinessRevenueDaily", "W172 MediaSpendDaily", "W175 Client", "W184 Client"], "{}", j);
    let w171 = j["still_open"].as_array().unwrap().iter().find(|d| d["code"] == "W171").unwrap();
    assert!(w171["fix"].as_str().unwrap().contains("set_key"), "{}", w171);
    let w172 = j["still_open"].as_array().unwrap().iter().find(|d| d["code"] == "W172").unwrap();
    assert!(w172["fix"].as_str().unwrap().contains("set_relationship_via"), "{}", w172);
    let fix = j["fix_first"].as_str().unwrap();
    assert!(fix.starts_with("6 warnings were already in what you changed and still there (`still_open`)."), "{}", fix);
    assert!(j["note"].as_str().unwrap().contains("6 already in these files are still there (`still_open`): fix them before you tell the user it is done"), "{}", j["note"]);
    // the one it didn't touch is named in a line, to fix only if asked
    assert!(j["elsewhere"].as_str().unwrap().starts_with("1 more in definitions you didn't change: MarketingTableMapping (W173). Fix it only if the user asked you to change it."), "{}", j);
    // the link's fix says to drop a link no row names, first, and never to add a field
    let w172_fix = w172["fix"].as_str().unwrap();
    assert!(w172_fix.starts_with("If no row of one names a row of the other") && w172_fix.contains("Never add a field to make a link fit."), "{}", w172_fix);
    assert!(fix.contains(&format!("`replaces: \"{}\"`", j["queued"].as_str().unwrap())), "{}", fix);
    // the mapping it never touched is no `still_open` of this bundle
    assert!(!j["still_open"].to_string().contains("MarketingTableMapping"), "{}", j);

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
    assert!(d["open_warnings"][0]["message"].as_str().unwrap().starts_with("entity `MediaSpendDaily` has fields and no key"));
    assert!(d["open_warnings"][0]["fix"].as_str().unwrap().contains("set_key"));
    let w = answer(&r[1]);
    assert_eq!(w["open_warnings"][0]["code"], "W173", "{}", w);
    let s = text(&r[2]);
    assert!(s.contains("Still wrong in how this space is modelled: 2 entities with no key (W171), 2 links that don't say which rows go together (W172), 1 entity that writes where its data lives in text fields (W173), 1 other modelling warning (W175). `describe` or `where_is` each for how to fix it: "), "{}", s);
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
    assert!(j["fix_first"].as_str().unwrap().starts_with("2 warnings were already in what you changed and still there"), "{}", j);
    // the key, through the queue: the suggestion no longer has W171, and W172 is still open
    let k = answer(&r[1]);
    assert_eq!(k["ok"], true, "{}", k);
    assert_eq!(codes(&k["still_open"]), ["W172 MediaSpendDaily"], "{}", k);
    let queued = k["queued"].as_str().unwrap();
    let p: Value = serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", queued))).unwrap()).unwrap();
    let content = p["content"].as_str().unwrap();
    let y: serde_yaml::Value = serde_yaml::from_str(content).unwrap();
    for f in ["date", "location", "campaign_id"] {
        assert_eq!(y["properties"][f]["key"], serde_yaml::Value::Bool(true), "{} is part of the key: {}", f, content);
    }
    assert!(y["properties"]["spend"].get("key").is_none(), "{}", content);
    assert_eq!(r[2]["result"]["isError"], true, "{}", r[2]);
    assert!(text(&r[2]).contains("MediaSpendDaily has no field `day`"), "{}", text(&r[2]));
    let _ = fs::remove_dir_all(&dir);
}

/// A link fix touches the link only: the entity's own old warning is no warning it adds, and is said in
/// `elsewhere`. The whole-file route (`propose_change`) hears what is still there in the file it sent.
#[test]
fn a_link_fix_and_a_whole_file_each_hear_their_own() {
    let dir = accepted_space("link");
    let r = talk(
        &dir,
        &[
            call(1, "propose_patch", json!({ "op": "set_relationship_via", "type": "MediaSpendDaily", "relationship": "defined_by_contract", "resolved": "elsewhere", "reason": "r" })),
            call(2, "propose_change", json!({ "file": "types/business_revenue_daily.yaml", "content": fs::read_to_string(dir.join("types/business_revenue_daily.yaml")).unwrap().replace("Marketing Data v1 business outcome input.", "The revenue input."), "reason": "r" })),
        ],
    );
    let j = answer(&r[0]);
    assert!(!codes(&j["diagnostics"]).iter().any(|c| c.starts_with("W171")), "the key it didn't touch isn't what it adds: {}", j);
    assert!(j.get("still_open").is_none(), "{}", j);
    // MediaSpendDaily's own W171 is among them (the first three are named; from 0.4.18 the client's W175 is one)
    assert!(j["elsewhere"].as_str().unwrap().starts_with("5 more in definitions you didn't change: ") && j["elsewhere"].as_str().unwrap().contains("Client (W175)"), "{}", j);
    let c = answer(&r[1]);
    assert_eq!(codes(&c["still_open"]), ["W171 BusinessRevenueDaily", "W172 BusinessRevenueDaily"], "{}", c);
    let _ = fs::remove_dir_all(&dir);
}

/// A bound entity with no key: `where_is` says so (W103), and `set_key` refuses a key its binding doesn't name.
#[test]
fn where_is_of_a_bound_entity_and_a_binding_key_that_disagrees() {
    let dir = accepted_space("bound");
    fs::create_dir_all(dir.join("sources")).unwrap();
    fs::write(dir.join("sources/wh.yaml"), "connection: wh\nkind: bigquery\nstatus: proposed\ndescription: The warehouse.\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One order.\nproperties:\n  order_number: string\n  id: string\nsource: { connection: wh, table: shop.orders, key: order_number }\n").unwrap();
    let r = talk(&dir, &[call(1, "where_is", json!({ "type": "Order" })), call(2, "propose_patch", json!({ "op": "set_key", "type": "Order", "key": "id", "reason": "r" })), call(3, "propose_patch", json!({ "op": "set_key", "type": "Order", "key": "order_number", "reason": "r" }))]);
    let w = answer(&r[0]);
    assert_eq!(w["open_warnings"][0]["code"], "W103", "{}", w);
    assert!(w["open_warnings"][0]["fix"].as_str().unwrap().contains("set_key"), "{}", w);
    assert_eq!(r[1]["result"]["isError"], true, "{}", r[1]);
    assert!(text(&r[1]).contains("Order's source says `key: order_number`"), "{}", text(&r[1]));
    assert_eq!(answer(&r[2])["ok"], true, "{}", r[2]);
    let _ = fs::remove_dir_all(&dir);
}

/// A caller who may not see private definitions (stdio without include_private): a private key field is
/// still a key, so no false "no key"; `set_key` names no field it may not see and never takes a private key off.
#[test]
fn a_private_key_is_still_a_key_and_set_key_says_no_private_name() {
    let dir = accepted_space("private");
    fs::write(dir.join("types/engagement.yaml"), "entity: Engagement\ndescription: One engagement.\nproperties:\n  engagement_ref: { type: string, key: true, private: true, description: Internal ref. }\n  quokkarate: { type: number, private: true, description: Internal rate. }\n  name: { type: string, description: What it is called. }\n").unwrap();
    let r = talk(&dir, &[call(1, "describe", json!({ "name": "Engagement" })), call(2, "summary", json!({})), call(3, "propose_patch", json!({ "op": "set_key", "type": "Engagement", "key": ["name"], "reason": "r" })), call(4, "propose_patch", json!({ "op": "set_key", "type": "MediaSpendDaily", "key": ["q"], "reason": "r" }))]);
    let d = answer(&r[0]);
    assert!(d.get("open_warnings").is_none(), "a private key is a key: {}", d);
    let s = text(&r[1]);
    let line = s.split("Still wrong in how this space is modelled:").nth(1).map(|l| l.split('\n').next().unwrap_or("")).unwrap_or("");
    assert!(!line.is_empty() && !line.contains("Engagement") && line.starts_with(" 2 entities with no key (W171)"), "no false \"no key\" from the public view: {}", line);
    assert_eq!(r[2]["result"]["isError"], true, "it would take the private key off: {}", r[2]);
    assert!(!text(&r[2]).contains("engagement_ref"), "{}", text(&r[2]));
    assert!(!text(&r[3]).contains("nearest") && !text(&r[3]).contains("quokkarate"), "{}", text(&r[3]));
    let _ = fs::remove_dir_all(&dir);
}
