//! The review of #27 (file format 5, released as 0.4.0), O2 (decided by the owner): two hand-split
//! approvals named a lesser approver than their old sentence. Each keeps it through an input that
//! carries the condition, as `expedite_order` got `premium`: stripe `stripe_refund_charge` takes
//! `invoice_reported` (Finance for a refund on an invoice already reported) and ecommerce
//! `refund_order` takes `customer` (Risk for a fraud-flagged customer). A call without it is refused.
//! No server, no port.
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

// ---------------- O2: the old approvers, through an input ----------------

const CHARGE: &str = r#"charge={"charge_id":"ch_1","amount_captured":5000,"amount_refunded":0,"status":"succeeded","captured":true}"#;

fn refund(amount: i64, reason: &str) -> String {
    let reason = if reason == "null" { "null".to_string() } else { format!("\"{}\"", reason) };
    format!(r#"refund={{"refund_id":"re_1","charge_id":"ch_1","amount":{},"reason":{}}}"#, amount, reason)
}

#[test]
fn o2_stripe_refund_charge_asks_finance_for_a_refund_on_an_invoice_already_reported() {
    let dir = root().join("packs/stripe");
    // "Support lead up to the charge amount for requested_by_customer; Finance for fraudulent,
    // duplicate or anything on an invoice already reported": Support lead in that one case only
    for reported in ["true", "false"] {
        for reason in ["requested_by_customer", "fraudulent", "duplicate", "expired_uncaptured_charge", "null"] {
            for amount in [1000, 5000] {
                let r = refund(amount, reason);
                let flag = format!("invoice_reported={}", reported);
                let (_, j, t) = check(&dir, "stripe_refund_charge", &[CHARGE, &r, &flag]);
                let want = if reported == "false" && reason == "requested_by_customer" { "Support lead" } else { "Finance" };
                assert_eq!(approver(&j), want, "{} {} {}: {}", reported, reason, amount, t);
            }
        }
    }
    // a call without the input is refused, as one without `premium` is for expedite_order
    let r = refund(1000, "requested_by_customer");
    let (code, _, t) = check(&dir, "stripe_refund_charge", &[CHARGE, &r]);
    assert_eq!(code, 1, "{}", t);
    assert!(t.contains("missing input `invoice_reported`"), "{}", t);
    // the condition is the input's now, not only the description's
    let d = run(&dir, &["describe", "stripe_refund_charge"]).1;
    assert!(!d["description"].as_str().unwrap().contains("goes to Finance"), "{}", d["description"]);
}

#[test]
fn o2_ecommerce_refund_order_asks_risk_for_a_fraud_flagged_customer() {
    let dir = root().join("examples/ecommerce");
    let base = ["order=ORD-1007", "rma=RET-501", "payment_method=PM-88213"];
    let with = |customer: &str, amount: Option<f64>| -> (i32, Json, String) {
        let mut args: Vec<String> = base.iter().map(|s| s.to_string()).collect();
        if let Some(a) = amount {
            args[1] = format!(r#"rma={{"return_id":"RET-501","order_id":"ORD-1007","requested_on":"2026-03-26","delivered_on":"2026-03-14","reason":"changed_mind","condition":"unopened","status":"received","refund_amount_usd":{}}}"#, a);
        }
        args.push(customer.to_string());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        check(&dir, "refund_order", &refs)
    };
    // "Support Lead above $500; Risk if the customer is fraud-flagged"
    let flagged = r#"customer={"customer_id":"CUS-0107","fraud_flag":true}"#;
    let clean = r#"customer={"customer_id":"CUS-0107","fraud_flag":false}"#;
    assert_eq!(approver(&with(clean, None).1), "", "189 dollars, not flagged: nobody");
    assert_eq!(approver(&with("customer=CUS-0107", None).1), "", "the customer's row from the data");
    assert_eq!(approver(&with(flagged, None).1), "Risk");
    assert_eq!(approver(&with(clean, Some(800.0)).1), "Support Lead");
    assert_eq!(approver(&with(flagged, Some(800.0)).1), "Support Lead and Risk");
    // a flagged customer in the data
    assert_eq!(approver(&with("customer=CUS-0106", None).1), "Risk");
    // a customer row that leaves out the flag: unknown, never a lesser approver
    let (code, j, t) = with(r#"customer={"customer_id":"CUS-0107"}"#, None);
    assert_eq!((code, j["verdict"].as_str()), (3, Some("unknown")), "{}", t);
    assert!(t.contains("`customer.fraud_flag`"), "{}", t);
    // without the input: refused
    let refs: Vec<&str> = base.to_vec();
    let (code, _, t) = check(&dir, "refund_order", &refs);
    assert_eq!(code, 1, "{}", t);
    assert!(t.contains("missing input `customer`"), "{}", t);
    let d = run(&dir, &["describe", "refund_order"]).1;
    assert!(!d["description"].as_str().unwrap().contains("Risk approves"), "{}", d["description"]);
}
