//! The 0.3.5 reviews' follow-ups, fixed before 0.3.6's tag, through the real binary:
//! - a file whose lines end in CRLF keeps CRLF on every save that writes it again, and every file
//!   `lorefile migrate` moves keeps its line ends, the manifest included (0.4.0: a save no longer
//!   raises `format:`);
//! - a guardrail's `sql:` that reads a field whose conversion is refused (E035) through a column
//!   pattern (`columns('am.*')`), or through a kind's or a parent's view, answers unknown.
//!
//! The format guard's own two (a bad release tag, a pinned space edited) are in tests/format_guard.rs.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-hardening-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

fn said(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// MCP over stdio with edits allowed and no history: each call's text and whether it was an error.
fn mcp(dir: &Path, calls: &[(&str, Json)]) -> Vec<(String, bool)> {
    use std::io::Write;
    let mut child = bin().args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| {
            let j: Json = serde_json::from_str(l).unwrap();
            (j["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), j["result"]["isError"].as_bool().unwrap_or(false))
        })
        .collect()
}

/// Every line of the file ends in CRLF (and there is at least one).
fn all_crlf(dir: &Path, rel: &str) -> String {
    let text = fs::read_to_string(dir.join(rel)).unwrap();
    assert!(text.contains("\r\n") && text.matches('\n').count() == text.matches("\r\n").count(), "{} should end every line in CRLF: {:?}", rel, text);
    text
}

/// A space written on Windows: every file's lines end in CRLF. Format 3 to be moved by `migrate`,
/// format 5 to be saved to (0.4.0 saves nothing to an older space, W157).
fn crlf_space(dir: &Path, format: u32) {
    let (manifest, entity) = if format >= 5 { ("# The shop, written on Windows.\nname: shop\nversion: 0.1.0\nformat: 5\n", "entity") } else { ("# The shop, written on Windows.\nname: shop\nversion: 0.1.0\nformat: 3\n", "type") };
    let order = format!("# one checkout\n{}: Order\ndescription: One checkout.\nsource: {{ connection: shop, table: orders, key: order_id }}\nproperties:\n  order_id: {{ type: string, key: true, description: The id. }}\n  total: {{ type: number, description: The total. }}\n", entity);
    let files = [
        ("ontology.yaml", manifest),
        ("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\ndescription: The shop's files.\n"),
        ("types/order.yaml", order.as_str()),
        ("actions/refund.yaml", "action: refund_order\ndescription: Give the money back.\ninputs: { order: Order }\n"),
        ("data/orders.csv", "order_id,total\nO1,10\n"),
    ];
    for (rel, text) in files {
        write(dir, &[(rel, &text.replace('\n', "\r\n"))]);
    }
}

fn migrate(dir: &Path) -> String {
    let o = bin().args(["migrate", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    assert!(o.status.success(), "{}", said(&o));
    said(&o)
}

#[test]
fn a_crlf_space_keeps_crlf_when_migrate_moves_it() {
    // 0.3.6 kept CRLF when a save raised `format:`; in 0.4.0 only `lorefile migrate` writes the number
    let dir = scratch("crlf-migrate");
    crlf_space(&dir, 3);
    migrate(&dir);
    let manifest = all_crlf(&dir, "ontology.yaml");
    assert!(manifest.starts_with("# The shop, written on Windows.\r\nname: shop\r\nversion: 0.1.0\r\nformat: 5\r\n"), "{:?}", manifest);
    let order = all_crlf(&dir, "types/order.yaml");
    assert!(order.starts_with("# one checkout\r\nentity: Order\r\n"), "{:?}", order);
    let _ = fs::remove_dir_all(&dir);

    // a manifest with no `format:` key gets the line added, with CRLF
    let dir = scratch("crlf-migrate-add");
    crlf_space(&dir, 3);
    fs::write(dir.join("ontology.yaml"), "name: shop\r\nversion: 0.1.0\r\n").unwrap();
    migrate(&dir);
    let manifest = all_crlf(&dir, "ontology.yaml");
    assert!(manifest.starts_with("name: shop\r\nformat: 5\r\n") && manifest.contains("version: 0.1.0\r\n"), "{:?}", manifest);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_crlf_file_keeps_crlf_on_every_save_that_writes_it_again() {
    let dir = scratch("crlf-saves");
    crlf_space(&dir, 5);
    // an op that edits the file's text
    let r = mcp(&dir, &[("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    let order = all_crlf(&dir, "types/order.yaml");
    assert!(order.starts_with("# one checkout\r\n") && order.contains("An order placed."), "{:?}", order);
    // the whole file sent again with LF
    let lf = order.replace("\r\n", "\n").replace("The total.", "What the customer paid.");
    let r = mcp(&dir, &[("propose_change", json!({ "file": "types/order.yaml", "content": lf, "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    assert!(all_crlf(&dir, "types/order.yaml").contains("What the customer paid."));
    // and a file with LF keeps LF when a save sends CRLF
    fs::write(dir.join("actions/refund.yaml"), "action: refund_order\ndescription: Give the money back.\ninputs: { order: Order }\n").unwrap();
    let sent = "action: refund_order\r\ndescription: Refund it.\r\ninputs: { order: Order }\r\n";
    let r = mcp(&dir, &[("propose_change", json!({ "file": "actions/refund.yaml", "content": sent, "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    let refund = fs::read_to_string(dir.join("actions/refund.yaml")).unwrap();
    assert!(!refund.contains('\r') && refund.contains("Refund it."), "{:?}", refund);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_keeps_whether_its_last_line_ends_in_a_newline() {
    // the release review of #63: 28 of 29 ops that changed a file added a last newline it never had
    let dir = scratch("last-newline");
    crlf_space(&dir, 5);
    for rel in ["ontology.yaml", "sources/shop.yaml", "types/order.yaml", "actions/refund.yaml"] {
        let t = fs::read_to_string(dir.join(rel)).unwrap().replace("\r\n", "\n");
        // every file LF; the refund action keeps its last newline, the others end without one
        fs::write(dir.join(rel), if rel == "actions/refund.yaml" { t } else { t.trim_end_matches('\n').to_string() }).unwrap();
    }
    write(&dir, &[("glossary.yaml", "terms:\n  - term: purchase\n    means: Order")]);
    let read = |rel: &str| fs::read_to_string(dir.join(rel)).unwrap();
    let ops = [
        json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }),
        json!({ "op": "set_property_description", "type": "Order", "property": "total", "text": "What the customer paid.", "reason": "r" }),
        json!({ "op": "add_term", "term": "checkout", "means": "Order", "reason": "r" }),
    ];
    for op in ops {
        let r = mcp(&dir, &[("propose_patch", op)]);
        assert!(!r[0].1, "{:?}", r);
    }
    let order = read("types/order.yaml");
    assert!(order.contains("An order placed.") && order.contains("What the customer paid.") && !order.ends_with('\n'), "{:?}", order);
    let glossary = read("glossary.yaml");
    assert!(glossary.contains("term: checkout") && glossary.ends_with("means: Order"), "{:?}", glossary);
    // a whole file sent without its last newline keeps the one the file had
    let r = mcp(&dir, &[("propose_change", json!({ "file": "actions/refund.yaml", "content": "action: refund_order\ndescription: Refund it.\ninputs: { order: Order }", "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    assert!(read("actions/refund.yaml").ends_with("Refund it.\ninputs: { order: Order }\n"), "{:?}", read("actions/refund.yaml"));
    // and CRLF with no last line end keeps both
    fs::write(dir.join("types/order.yaml"), order.replace('\n', "\r\n")).unwrap();
    let r = mcp(&dir, &[("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "One checkout.", "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    let order = read("types/order.yaml");
    assert!(order.contains("One checkout.\r\n") && !order.replace("\r\n", "").contains('\n') && !order.ends_with('\n'), "{:?}", order);
    let _ = fs::remove_dir_all(&dir);
}

// ---------------- a refused field read through a pattern, or a kind's or parent's view ----------------

/// A check's results by rule id.
fn check(dir: &Path, action: &str, input: &str) -> (String, Vec<(String, bool, String)>) {
    let o = bin().args(["--json", "check", action, input, "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", said(&o)));
    let results = j["results"].as_array().unwrap().iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["passed"] == true, r["error"].as_str().unwrap_or("").to_string())).collect();
    (j["verdict"].as_str().unwrap().to_string(), results)
}

#[cfg(feature = "duckdb")]
fn rules(dir: &Path, items: &[(&str, &str)]) {
    let mut text = String::from("constraints:\n");
    for (id, sql) in items {
        text.push_str(&format!("  - id: {}\n    name: Rule {}\n    applies_to: Claim\n    rule: 'true'\n    severity: block\n    rationale: Finance.\n    sql: \"{}\"\n", id, id, sql));
    }
    write(dir, &[("constraints/claims.yaml", &text)]);
}

/// Payouts are their kinds' rows (`rows: kinds`); the kind BankPayout's binding divides `amount`
/// by `by`. A Claim's guardrails read the parent's view, Payout.
#[cfg(feature = "duckdb")]
fn parent_space(dir: &Path, by: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: payouts\nversion: 0.1.0\nformat: 4\n"),
            ("sources/pay.yaml", "connection: pay\nkind: csv\npath: data\ndescription: The export.\n"),
            ("types/payout.yaml", "type: Payout\ndescription: Money paid out.\nrows: kinds\nproperties:\n  payout_id: { type: string, key: true, description: The id. }\n  amount: { type: number, description: Pounds. }\n"),
            ("types/bank.yaml", &format!("type: BankPayout\ndescription: To a bank.\nextends: Payout\nsource: {{ connection: pay, table: payouts, key: payout_id, convert: {{ amount: {{ divide_by: {} }} }} }}\n", by)),
            ("types/claim.yaml", "type: Claim\ndescription: A claim against a payout.\nsource: { connection: pay, table: claims, key: claim_id }\nproperties:\n  claim_id: { type: string, key: true, description: The id. }\n  payout_id: { type: string, description: Its payout. }\n"),
            ("data/payouts.csv", "payout_id,amount\nPO-1,500000\n"),
            ("data/claims.csv", "claim_id,payout_id\nC-1,PO-1\n"),
            ("actions/settle.yaml", "action: settle_claim\ndescription: Settle.\ninputs: { claim: Claim }\n"),
        ],
    );
    rules(
        dir,
        &[
            // the parent's view, the field picked by a pattern and never spelled (the follow-up's case)
            ("CL-001", "select payout_id from Payout where payout_id = {{claim.payout_id}} and columns('am.*') < 0"),
            // the parent's view, the field never picked at all
            ("CL-002", "select payout_id from Payout where payout_id = {{claim.payout_id}}"),
            // the claim's own view, a pattern that picks only its own id: as before
            ("CL-003", "select claim_id from Claim where claim_id = {{claim.claim_id}} and columns('^claim_i') = 'no such claim'"),
        ],
    );
}

/// Payments with the binding that divides `amount` by `by`, and CardPayment, the `where` kind
/// that shows the card ones. A Claim's guardrails read the kind's view.
#[cfg(feature = "duckdb")]
fn kind_space(dir: &Path, by: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: cards\nversion: 0.1.0\nformat: 4\n"),
            ("sources/pay.yaml", "connection: pay\nkind: csv\npath: data\ndescription: The export.\n"),
            ("types/payment.yaml", &format!("type: Payment\ndescription: Money.\nsource: {{ connection: pay, table: payments, key: payment_id, convert: {{ amount: {{ divide_by: {} }} }} }}\nproperties:\n  payment_id: {{ type: string, key: true, description: The id. }}\n  amount: {{ type: number, description: Pounds. }}\n  kind: {{ type: string, description: How it was paid. }}\n", by)),
            ("types/card.yaml", "type: CardPayment\ndescription: By card.\nextends: Payment\nwhere: { kind: card }\n"),
            ("types/claim.yaml", "type: Claim\ndescription: A claim against a payment.\nsource: { connection: pay, table: claims, key: claim_id }\nproperties:\n  claim_id: { type: string, key: true, description: The id. }\n  payment_id: { type: string, description: Its payment. }\n"),
            ("data/payments.csv", "payment_id,amount,kind\nP1,500000,card\n"),
            ("data/claims.csv", "claim_id,payment_id\nC-1,P1\n"),
            ("actions/settle.yaml", "action: settle_claim\ndescription: Settle.\ninputs: { claim: Claim }\n"),
        ],
    );
    rules(
        dir,
        &[
            // the kind's view, the field picked by a pattern
            ("KD-001", "select payment_id from CardPayment where payment_id = {{claim.payment_id}} and columns('am.*') > 1000"),
            // the kind's view, the field read by its place and never named
            ("KD-002", "select a from CardPayment t(a, b, c) where a = {{claim.payment_id}} and c > 1000"),
        ],
    );
}

// a rule's `sql:` runs in DuckDB, which also reads which columns it picks (tests/README.md)
#[cfg(feature = "duckdb")]
#[test]
fn a_sql_reading_a_refused_field_through_a_pattern_or_a_parents_view_answers_unknown() {
    let dir = scratch("parent");
    parent_space(&dir, "-1");
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert_eq!(verdict, "unknown", "{:?}", results);
    for id in ["CL-001", "CL-002"] {
        let (_, _, err) = results.iter().find(|r| r.0 == id).unwrap();
        assert!(err.contains("`amount` can't be read: BankPayout's binding divides it by -1"), "{}: {:?}", id, results);
    }
    // a pattern that picks only other columns leaves the rule as it was
    let cl3 = results.iter().find(|r| r.0 == "CL-003").unwrap();
    assert!(cl3.1 && cl3.2.is_empty(), "{:?}", results);
    let _ = fs::remove_dir_all(&dir);

    // a divisor Lorefile reads: the same rules answer from the rows (5000 is not below 0)
    let dir = scratch("parent-ok");
    parent_space(&dir, "100");
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert!(results.iter().all(|r| r.2.is_empty()), "{:?}", results);
    assert_eq!(verdict, "fail", "CL-002 finds the payout: {:?}", results);
    assert!(results.iter().find(|r| r.0 == "CL-001").unwrap().1, "{:?}", results);
    let _ = fs::remove_dir_all(&dir);
}

// a rule's `sql:` runs in DuckDB, which also reads which columns it picks (tests/README.md)
#[cfg(feature = "duckdb")]
#[test]
fn a_sql_reading_a_refused_field_through_a_kinds_view_answers_unknown() {
    let dir = scratch("kind");
    kind_space(&dir, "-1");
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert_eq!(verdict, "unknown", "{:?}", results);
    for (id, _, err) in &results {
        assert!(err.contains("`amount` can't be read: Payment's binding divides it by -1"), "{}: {:?}", id, results);
    }
    let _ = fs::remove_dir_all(&dir);

    // with a divisor Lorefile reads, both queries run and find the payment (5000 is above 1000)
    let dir = scratch("kind-ok");
    kind_space(&dir, "100");
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert_eq!(verdict, "fail", "{:?}", results);
    assert!(results.iter().all(|r| !r.1 && r.2.is_empty()), "{:?}", results);
    let _ = fs::remove_dir_all(&dir);
}

/// Payouts are their kinds' rows: BankPayout's binding divides `amount` by `by`, CardPayout's by
/// 100. A Claim's rules read a payout over a link to the parent, to each kind, or (a control) to
/// the kind whose divisor Lorefile reads.
fn link_space(dir: &Path, by: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: links\nversion: 0.1.0\nformat: 4\n"),
            ("sources/pay.yaml", "connection: pay\nkind: csv\npath: data\ndescription: The export.\n"),
            ("types/payout.yaml", "type: Payout\ndescription: Money paid out.\nrows: kinds\nproperties:\n  payout_id: { type: string, key: true, description: The id. }\n  amount: { type: number, description: Pounds. }\n"),
            ("types/bank.yaml", &format!("type: BankPayout\ndescription: To a bank.\nextends: Payout\nsource: {{ connection: pay, table: payouts, key: payout_id, convert: {{ amount: {{ divide_by: {} }} }} }}\n", by)),
            ("types/card.yaml", "type: CardPayout\ndescription: To a card.\nextends: Payout\nsource: { connection: pay, table: card_payouts, key: payout_id, convert: { amount: { divide_by: 100 } } }\n"),
            (
                "types/claim.yaml",
                "type: Claim\ndescription: A claim against a payout.\nsource: { connection: pay, table: claims, key: claim_id }\nproperties:\n  claim_id: { type: string, key: true, description: The id. }\n  payout_id: { type: string, description: Its payout. }\nrelationships:\n  about: { to: Payout, cardinality: many-to-one, via: payout_id, description: Its payout of any kind. }\n  about_bank: { to: BankPayout, cardinality: many-to-one, via: payout_id, description: Its payout to a bank. }\n  about_card: { to: CardPayout, cardinality: many-to-one, via: payout_id, description: Its payout to a card. }\n",
            ),
            ("data/payouts.csv", "payout_id,amount\nPO-1,500000\n"),
            ("data/card_payouts.csv", "payout_id,amount\nPO-2,70000\n"),
            ("data/claims.csv", "claim_id,payout_id\nC-1,PO-1\nC-2,PO-2\n"),
            ("actions/settle.yaml", "action: settle_claim\ndescription: Settle.\ninputs: { claim: Claim }\n"),
            (
                "constraints/claims.yaml",
                "constraints:\n  - { id: LK-001, name: Over the parent link, applies_to: Claim, rule: \"all(rows(claim, 'Claim.about'), p, p.amount == null || p.amount >= 0.0)\", severity: block, rationale: Finance. }\n  - { id: LK-002, name: Over the kind link, applies_to: Claim, rule: \"all(rows(claim, 'Claim.about_bank'), p, p.amount == null || p.amount >= 0.0)\", severity: block, rationale: Finance. }\n  - { id: LK-003, name: Over the other kind's link, applies_to: Claim, rule: \"all(rows(claim, 'Claim.about_card'), p, p.amount < 1000.0)\", severity: block, rationale: Finance. }\n",
            ),
        ],
    );
}

#[test]
fn a_rule_reading_a_refused_field_over_a_link_to_the_parent_answers_unknown() {
    let dir = scratch("link");
    link_space(&dir, "-1");
    // the parent's rows are the bank payouts' too: over that link, as over the kind's, the rule
    // can't say (0.3.5 passed LK-001: the payout read null, and the rule lets null through)
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert_eq!(verdict, "unknown", "{:?}", results);
    for id in ["LK-001", "LK-002"] {
        let (_, passed, err) = results.iter().find(|r| r.0 == id).unwrap();
        assert!(!passed && err.contains("`amount` can't be read: BankPayout's binding divides it by -1"), "{}: {:?}", id, results);
    }
    // the other kind's link reads only its own rows, whose divisor Lorefile reads: 700 is below 1000
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-2");
    let lk3 = results.iter().find(|r| r.0 == "LK-003").unwrap();
    assert!(lk3.1 && lk3.2.is_empty(), "LK-003 answers from the card payout's row: {:?}", results);
    assert_eq!(verdict, "unknown", "LK-001 still can't say over the parent: {:?}", results);
    let _ = fs::remove_dir_all(&dir);

    // a divisor Lorefile reads: every rule answers from the rows (5000 is not below 0)
    let dir = scratch("link-ok");
    link_space(&dir, "100");
    let (verdict, results) = check(&dir, "settle_claim", "claim=C-1");
    assert!(results.iter().all(|r| r.1 && r.2.is_empty()), "{:?}", results);
    assert_eq!(verdict, "pass", "{:?}", results);
    let _ = fs::remove_dir_all(&dir);
}
