//! The review of #27 (file format 5, released as 0.4.0), ontology N4: google-ads `change_budget` read
//! `has(change.scope)`, so a change that left out its scope named nobody where the old sentence named
//! the Paid search lead ("on a shared budget"). It asks the lead unless the change says it is the
//! campaign's own budget; its pinned pass holds. No server, no port.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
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

fn approver(j: &Json) -> String {
    j["requires_approval_from"].as_str().unwrap_or("?").to_string()
}

// ---------------- N4: google-ads `change_budget` and a change without its scope ----------------

#[test]
fn n4_change_budget_asks_the_paid_search_lead_unless_the_change_says_it_is_the_campaigns_own_budget() {
    let dir = root().join("packs/google-ads");
    let campaign = r#"campaign={"campaign_id":"1","status":"ENABLED","in_active_experiment":false,"experiment_type":"BASE","bidding_strategy_system_status":"ENABLED","serving_status":"SERVING","positive_geo_target_type":"PRESENCE"}"#;
    let change = |scope: &str| format!(r#"change={{"change_id":"b1","campaign_id":"1","current_amount_micros":100000000,"new_amount_micros":110000000,"changed_by":"Analyst","reason":"Steady growth."{}}}"#, scope);
    // "Paid search lead for changes above 20% or on a shared budget": a row that doesn't say its scope may be on one
    for (scope, want) in [("", "Paid search lead"), (r#","scope":null"#, "Paid search lead"), (r#","scope":"shared_budget""#, "Paid search lead"), (r#","scope":"campaign_budget""#, "")] {
        let c = change(scope);
        let (_, j, t) = check(&dir, "change_budget", &[campaign, &c]);
        assert_eq!((j["verdict"].as_str(), approver(&j).as_str()), (Some("pass"), want), "scope {:?}: {}", scope, t);
    }
}
