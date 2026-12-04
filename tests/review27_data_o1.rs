//! The review of #27 (file format 5, released as 0.4.0), O1 (blocker): a shipped pack's approvals, split
//! by their inputs, turn a pass into an unknown when a row leaves out a field a `when` reads, also in a
//! format 4 space that uses the pack (a pack is the release's). The behaviour stays (a lesser approver
//! is never named) and is announced: change 0.4-pack-approvals in stability/verdict-changes.toml, W156
//! for a format 4 space on a pack, the move's dry run, and a pin per split pack, per example with
//! `when` entries, and on a format 4 space. No server, no port.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

/// A folder in the temp dir, removed when dropped.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-review27-data-o1-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A command's exit code, its JSON answer (null when it printed none) and its text.
fn run(dir: &Path, args: &[&str]) -> (i32, Json, String) {
    let out = bin().env("LOREFILE_NOW", "2026-12-04T12:00:00Z").args(["--json"]).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Json::Null), text)
}

/// `run` with `check <action> <inputs>`.
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (i32, Json, String) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    run(dir, &args)
}

/// The text answer of a command (no `--json`).
fn text(dir: &Path, args: &[&str]) -> String {
    let out = bin().env("LOREFILE_NOW", "2026-12-04T12:00:00Z").args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// `validate`'s lines with this code, as (subject name, message).
fn coded(dir: &Path, code: &str) -> Vec<(String, String)> {
    let (_, j, t) = run(dir, &["validate"]);
    let all = j["diagnostics"].as_array().cloned().unwrap_or_else(|| panic!("validate: {}", t));
    all.iter().filter(|d| d["code"] == code).map(|d| (d["subject"]["name"].as_str().or(d["subject"].as_str()).unwrap_or("").to_string(), d["message"].as_str().unwrap_or("").to_string())).collect()
}

fn approver(j: &Json) -> String {
    j["requires_approval_from"].as_str().unwrap_or("?").to_string()
}

// ---------------- O1: the split pack approvals, announced ----------------

const FORMAT4: &str = "tests/fixtures/verdicts/spaces/format4-shopify";
/// shopify's `cancel_order` with a row that leaves out `financial_status`, the reviewer's row.
const NO_STATUS: &str = r#"order={"order_id":"1","test":false,"cancelled_at":null,"fulfillment_status":null,"created_at":"2026-11-01T10:00:00Z"}"#;
const PAID: &str = r#"order={"order_id":"1","test":false,"cancelled_at":null,"fulfillment_status":null,"created_at":"2026-11-01T10:00:00Z","financial_status":"paid"}"#;

#[test]
fn o1_a_format_4_space_on_a_split_pack_answers_unknown_and_names_the_field() {
    let dir = root().join(FORMAT4);
    let (code, j, t) = check(&dir, "cancel_order", &[NO_STATUS]);
    assert_eq!((code, j["verdict"].as_str()), (3, Some("unknown")), "{}", t);
    assert!(t.contains("cancel_order's approver could not be worked out") && t.contains("`order.financial_status`"), "{}", t);
    // with the field: the pack's entry that applies, and the check passes
    let (code, j, t) = check(&dir, "cancel_order", &[PAID]);
    assert_eq!((code, j["verdict"].as_str(), approver(&j).as_str()), (0, Some("pass"), "Store manager and Finance"), "{}", t);
}

#[test]
fn o1_w156_tells_a_format_4_space_which_pack_actions_now_read_a_field() {
    let w = coded(&root().join(FORMAT4), "W156");
    let names: Vec<&str> = w.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["cancel_order", "create_discount_code", "refund_order"], "{:?}", w);
    assert_eq!(
        w[0].1,
        "Since Lorefile 0.4.0, cancel_order (from the shopify pack) chooses its approver by `order.financial_status`. A check whose row leaves one of them out now answers unknown and names the field, where 0.3.x answered the pack's sentence. Pass each of them in the row. (change 0.4-pack-approvals; CHANGELOG 0.4.0, \"Checks whose answer changes\")"
    );
    assert!(w[1].1.contains("by `code.value_type`"), "{}", w[1].1);
    // a field the `when` guards with has() is not one an agent must pass
    assert!(w[2].1.contains("by `refund.amount` and `order.current_total_price`") && !w[2].1.contains("order_adjustments"), "{}", w[2].1);
}

#[test]
fn o1_a_format_5_space_is_not_told_again_and_the_move_shows_each_place() {
    // format 5 on disk: moved by a copy that carries the change (which wrote checked_with) or written for one
    let five = Space::new("five", &[("ontology.yaml", "name: shop\nformat: 5\nuses:\n  - pack: shopify\n")]);
    assert!(coded(&five.0, "W156").is_empty(), "{:?}", coded(&five.0, "W156"));
    // the move's dry run names each place, once the space is as it will be
    let four = Space::new("four", &[("ontology.yaml", &fs::read_to_string(root().join(FORMAT4).join("ontology.yaml")).unwrap())]);
    let dry = text(&four.0, &["migrate", "--dry-run"]);
    assert!(dry.contains("Checks that may answer differently"), "{}", dry);
    assert!(dry.contains("stricter  cancel_order (from the shopify pack) chooses its approver by `order.financial_status`. A check whose row leaves one of them out answers unknown."), "{}", dry);
}

/// Every split pack action whose approver reads a field, with the fields an agent must now pass.
const FIELDS: &[(&str, &str)] = &[
    ("cancel_order", "`order.financial_status`"),
    ("refund_order", "`refund.amount` and `order.current_total_price`"),
    ("create_discount_code", "`code.value_type`"),
    ("stripe_refund_charge", "`refund.reason`, `refund.amount`, `charge.amount_captured` and `charge.amount_refunded`"),
    ("crm_move_deal_stage", "`to_stage.is_won`, `deal.is_closed` and `to_stage.is_closed`"),
    ("google_change_budget", "`campaign.in_active_experiment`, `change.new_amount_micros` and `change.current_amount_micros`"),
    ("google_pause_campaign", "`campaign.in_active_experiment`"),
    ("meta_change_budget", "`campaign.in_active_experiment`, `change.new_amount` and `change.current_amount`"),
    ("meta_pause_campaign", "`campaign.in_active_experiment`"),
];

#[test]
fn o1_w156_names_every_split_action_of_every_pack_with_its_fields() {
    let sp = Space::new(
        "packs",
        &[("ontology.yaml", "name: client\nformat: 4\nuses:\n  - pack: shopify\n  - pack: stripe\n  - pack: crm\n  - { pack: google-ads, prefix: Google }\n  - { pack: meta-ads, prefix: Meta }\n")],
    );
    let w = coded(&sp.0, "W156");
    let mut got: Vec<(String, String)> = w.iter().map(|(n, m)| (n.clone(), m.split(" chooses its approver by ").nth(1).unwrap_or("").split(". ").next().unwrap_or("").to_string())).collect();
    got.sort();
    let mut want: Vec<(String, String)> = FIELDS.iter().map(|(n, f)| (n.to_string(), f.to_string())).collect();
    want.sort();
    assert_eq!(got, want, "{:?}", w);
}

/// The `[[change]]` lines of stability/verdict-changes.toml, as key → value.
fn toml_changes() -> Vec<std::collections::HashMap<String, String>> {
    let text = fs::read_to_string(root().join("stability/verdict-changes.toml")).unwrap();
    let mut out: Vec<std::collections::HashMap<String, String>> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line == "[[change]]" {
            out.push(Default::default());
        } else if let (Some((k, v)), Some(c)) = (line.split_once('='), out.last_mut()) {
            c.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn pins_of(change: &std::collections::HashMap<String, String>) -> Vec<String> {
    change.get("pins").map(|v| v.trim_matches(|c| c == '[' || c == ']').split(',').map(|p| p.trim().trim_matches('"').to_string()).filter(|p| !p.is_empty()).collect()).unwrap_or_default()
}

/// Every pin in tests/fixtures/verdicts/: its name, its space, action and inputs, and its verdict.
fn all_pins() -> Vec<(String, String, String, Vec<String>, String)> {
    let mut out = Vec::new();
    for e in fs::read_dir(root().join("tests/fixtures/verdicts")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) != Some("yaml") {
            continue;
        }
        let f: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        let space = f["space"].as_str().unwrap().to_string();
        for c in f["checks"].as_sequence().unwrap() {
            let inputs = c["inputs"].as_sequence().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
            out.push((c["pin"].as_str().unwrap().to_string(), space.clone(), c["action"].as_str().unwrap().to_string(), inputs, c["verdict"].as_str().unwrap().to_string()));
        }
    }
    out
}

#[test]
fn o1_the_change_is_announced_stricter_with_a_pin_per_split_pack_and_a_format_4_space() {
    let changes = toml_changes();
    let c = changes.iter().find(|c| c.get("id").map(String::as_str) == Some("\"0.4-pack-approvals\"")).expect("a [[change]] for the split pack approvals");
    assert_eq!(c.get("since").map(String::as_str), Some("\"0.4.0\""));
    assert_eq!(c.get("direction").map(String::as_str), Some("\"stricter\""));
    assert_eq!(c.get("warning").map(String::as_str), Some("\"W156\""));
    assert_eq!(
        c.get("changelog").map(String::as_str),
        Some("\"A shipped pack's or example's approver is chosen by its inputs: a check answers unknown when a row leaves out a field the choice reads, also in a format 4 space that uses the pack.\"")
    );
    let named = pins_of(c);
    let pins = all_pins();
    // one per split pack, one on the format 4 space, and the examples' own
    for space in ["packs/crm", "packs/google-ads", "packs/meta-ads", "packs/shopify", "packs/stripe", FORMAT4, "examples/b2b-sales", "examples/ecommerce", "examples/saas-pricing"] {
        assert!(pins.iter().any(|(n, s, ..)| s == space && named.contains(n)), "{} has no pin in 0.4-pack-approvals: {:?}", space, named);
    }
    // each named pin's row leaves out a field its approver reads: an unknown says so and names it;
    // google-ads and meta-ads freeze a campaign in an experiment with a guardrail that reads the same
    // field, so there the check fails, as 0.3.6's did
    for name in &named {
        let (_, space, action, inputs, verdict) = pins.iter().find(|(n, ..)| n == name).unwrap_or_else(|| panic!("{} is no pin", name));
        let args: Vec<&str> = inputs.iter().map(String::as_str).collect();
        let (_, j, t) = check(&root().join(space), action, &args);
        assert_eq!(j["verdict"].as_str(), Some(verdict.as_str()), "{}: {}", name, t);
        match verdict.as_str() {
            "unknown" => assert!(j["summary"].as_str().unwrap_or("").contains("approver could not be worked out"), "{}: {}", name, j["summary"]),
            _ => {
                assert!(name.starts_with("google-ads/") || name.starts_with("meta-ads/"), "{}", name);
                assert!(j["notes"].to_string().contains("`in_active_experiment` is not in the row passed as `campaign`"), "{}: {}", name, j["notes"]);
            }
        }
    }
}
