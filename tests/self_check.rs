//! 0.4.18: an agent hears what its suggestion leaves out of date or says twice, and sends the corrected
//! one in its place. Live, on 0.4.17, a chat agent asked to record an agency's new client sent one
//! suggestion that Lorefile passed with no warning, and that a person had to correct by hand: open
//! questions as text, optional columns as text in a contract, an open question it answered left open,
//! a source still saying "suggested, not confirmed", one pull request cited as the proof for five facts
//! (some from an email thread). The space is tests/fixtures/agency-handoff/before, every name made up.
#![cfg(feature = "cli")]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agency-handoff/before")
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

fn space(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-self-check-{}-{}-{}", tag, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&fixture(), &dir);
    dir
}

/// One MCP session: `initialize`, then each request; the replies after the first.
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

fn answer(reply: &Value) -> Value {
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {}", reply))
}

/// The codes in a list of diagnostics, each with what it is about: "W177 Client".
fn codes(list: &Value) -> Vec<String> {
    let mut out: Vec<String> = list.as_array().into_iter().flatten().map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["subject"]["name"].as_str().unwrap_or(""))).collect();
    out.sort();
    out
}

fn said(list: &Value, code: &str) -> String {
    list.as_array().into_iter().flatten().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join(" | ")
}

const PR: &str = "https://github.com/example-agency/sales/pull/5";

fn pr(statement: &str) -> Value {
    json!({ "by": "Robin Park", "at": "2026-12-14", "source": { "kind": "document", "ref": "Fennel onboarding package, merged pull request #5", "link": PR }, "statement": statement, "status": "decided" })
}

fn email(by: &str, at: &str, statement: &str) -> Value {
    json!({ "by": by, "at": at, "source": { "kind": "gmail", "ref": "Supplied email thread: Fennel Outdoor and the agency, Dec 8 to 12" }, "statement": statement, "status": "decided" })
}

/// The suggestion as the agent sent it live, in this space's shape.
fn live_ops() -> Value {
    json!([
        { "op": "set_row", "type": "Brand", "key": "fennel-outdoor", "set": { "client_id": "fennel-outdoor", "name": "Fennel Outdoor" }, "decided": pr("Record Fennel Outdoor as the measured brand and its own contracting client.") },
        { "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "organization_role_status": "Agency and data partner for Fennel Outdoor.", "lifecycle_stage": "partner" }, "decided": email("Sam Lee", "2026-12-08", "Confirmed Harbor & Pine is the agency and data partner for Fennel Outdoor, which signs directly.") },
        { "op": "set_row", "type": "Client", "key": "fennel-outdoor", "set": { "name": "Fennel Outdoor", "lifecycle_stage": "onboarding", "warehouse_status": "Agreed route: the agency's BigQuery, not verified." }, "decided": pr("Use a dedicated input dataset and a separate output path.") },
        { "op": "set_row", "type": "MeasurementDiscovery", "key": "fennel-onboarding", "set": { "client_id": "fennel-outdoor", "requested_service": "First model for 2027 planning.", "budget_decision_status": "Open: Robin and Sam to pick the first budget decision.", "pilot_channel_status": "Open: no test channel selected." }, "decided": pr("Capture the initial measurement plan.") },
        { "op": "set_row", "type": "MarketingDataContract", "key": "marketing-data-v1", "set": { "requirements": "Marketing Data v1 defines MediaSpendDaily. Use one brand, one geography level and one platform per bound table. Optional paid delivery at the same grain: impressions and reach as INT64 and frequency as FLOAT64. Keep access secrets out of Lorefile." }, "decided": pr("Keep v1 and document optional delivery metrics, not new mandatory columns.") },
        { "op": "add_decision", "kind": "source", "name": "harbor_bigquery", "decided": pr("The agency's BigQuery is the agreed route; no project, dataset or table verified.") }
    ])
}

/// The same, corrected as each warning's fix says: the email cited for what came from it, the question of
/// 12 Dec closed by its day, the open questions as open decisions, the delivery columns as fields of the
/// daily spend entity, the source's words and status said again.
fn corrected_ops() -> Value {
    let open = |q: &str| json!({ "by": "Robin Park", "at": "2026-12-14", "source": { "kind": "gmail", "ref": "Supplied email thread: Fennel Outdoor and the agency, Dec 8 to 12" }, "statement": q, "status": "open" });
    let mut closes = email("Sam Lee", "2026-12-08", "Confirmed Harbor & Pine is the agency and data partner for Fennel Outdoor, which signs directly.");
    closes["supersedes"] = json!("2026-12-12");
    json!([
        { "op": "set_row", "type": "Brand", "key": "fennel-outdoor", "set": { "client_id": "fennel-outdoor", "name": "Fennel Outdoor" }, "decided": email("Sam Lee", "2026-12-08", "Record Fennel Outdoor as the measured brand and its own contracting client.") },
        // two roles, each a field holding the other's key and a link (the client that signs, the agency that supplies its data)
        { "op": "add_property", "type": "Client", "property": "data_partner_id", "datatype": "string", "description": "The client_id of the agency that supplies this client's data, when one does." },
        { "op": "add_relationship", "type": "Client", "name": "data_partner", "to": "Client", "cardinality": "many-to-one", "via": "data_partner_id", "description": "The agency that supplies this client's data; the client itself signs." },
        { "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "organization_role_status": "Agency and data partner for Fennel Outdoor.", "warehouse_status": "See the source harbor_bigquery." }, "decided": [closes, open("Which project, dataset and tables will Harbor & Pine use, and with what access?")] },
        { "op": "set_row", "type": "Client", "key": "fennel-outdoor", "set": { "name": "Fennel Outdoor", "lifecycle_stage": "onboarding", "data_partner_id": "harbor-pine", "warehouse_status": "See the source harbor_bigquery." }, "decided": pr("Use a dedicated input dataset and a separate output path.") },
        { "op": "set_row", "type": "MeasurementDiscovery", "key": "fennel-onboarding", "set": { "client_id": "fennel-outdoor", "requested_service": "First model for 2027 planning." }, "decided": [open("Which budget decision should the first model inform?"), open("Which channel does the first test hold out?")] },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "impressions", "datatype": "integer", "description": "Only when the platform reports it at this grain; empty otherwise." },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "reach", "datatype": "integer", "description": "Unique reach at this row's grain, only when reported; never add it across rows." },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "frequency", "datatype": "number", "description": "Impressions over reach for this same row, only when both are reported; never average it across rows." },
        { "op": "set_row", "type": "MarketingDataContract", "key": "marketing-data-v1", "set": { "requirements": "Marketing Data v1 defines MediaSpendDaily. Use one brand, one geography level and one platform per bound table. Delivery columns are optional fields of MediaSpendDaily. Keep access secrets out of Lorefile." }, "decided": pr("Keep v1 and add optional delivery fields to the daily spend shape.") },
        { "op": "set_source_info", "connection": "harbor_bigquery", "status": "planned", "description": "The agency's BigQuery is the agreed route for Fennel Outdoor. Project, dataset and tables are not confirmed yet." },
        { "op": "add_decision", "kind": "source", "name": "harbor_bigquery", "decided": pr("The agency's BigQuery is the agreed route; no project, dataset or table verified.") }
    ])
}

#[test]
fn the_live_suggestion_hears_each_weak_spot_with_its_fix() {
    let dir = space("live");
    let replies = talk(&dir, &[call(1, "propose_patch", json!({ "ops": live_ops(), "reason": "Record the agency's new client" }))]);
    let a = answer(&replies[0]);
    assert!(a["queued"].as_str().is_some_and(|q| q.starts_with("p-")), "{}", a);
    let got = codes(&a["diagnostics"]);
    for want in ["W175 MeasurementDiscovery", "W176 MarketingDataContract", "W177 Client", "W178 harbor_bigquery"] {
        assert!(got.iter().any(|g| g == want), "{} missing from {:?}", want, got);
    }
    assert!(got.iter().any(|g| g.starts_with("W179 ")), "{:?}", got);
    // each says what it is about, in the agent's own words, and how to fix it
    assert!(said(&a["diagnostics"], "W175").contains("budget_decision_status") && said(&a["diagnostics"], "W175").contains("pilot_channel_status"), "{}", a);
    assert!(said(&a["diagnostics"], "W176").contains("`reach` (INT64)") && said(&a["diagnostics"], "W176").contains("MediaSpendDaily"), "{}", a);
    assert!(said(&a["diagnostics"], "W177").contains("supersedes: 2026-12-12"), "{}", a);
    assert!(said(&a["diagnostics"], "W178").contains("status proposed") && said(&a["diagnostics"], "W178").contains("BigQuery was suggested"), "{}", a);
    assert!(said(&a["diagnostics"], "W179").contains("5 different facts") && said(&a["diagnostics"], "W179").contains(PR), "{}", a);
    for d in a["diagnostics"].as_array().unwrap().iter().filter(|d| ["W175", "W176", "W177", "W178", "W179"].contains(&d["code"].as_str().unwrap_or(""))) {
        assert!(d["fix"].as_str().is_some_and(|f| !f.is_empty()), "no fix: {}", d);
    }
    // and how to send the fix in its place
    let note = a["note"].as_str().unwrap();
    assert!(note.contains(&format!("`replaces: \"{}\"`", a["queued"].as_str().unwrap())), "{}", note);
}

#[test]
fn the_corrected_suggestion_takes_the_first_ones_place_and_leaves_only_questions() {
    let dir = space("corrected");
    let first = answer(&talk(&dir, &[call(1, "propose_patch", json!({ "ops": live_ops(), "reason": "Record the agency's new client" }))])[0]);
    let id = first["queued"].as_str().unwrap().to_string();
    let second = answer(&talk(&dir, &[call(2, "propose_patch", json!({ "ops": corrected_ops(), "reason": "The same, corrected", "replaces": id }))])[0]);
    assert_eq!(second["replaced"], json!(id), "{}", second);
    let got = codes(&second["diagnostics"]);
    for gone in ["W175", "W176", "W177", "W178", "W180"] {
        assert!(!got.iter().any(|g| g.starts_with(gone)), "{} still there: {:?}", gone, got);
    }
    // one pull request still proves three facts: a question asked once, never a reason to send it again
    assert!(got.iter().any(|g| g.starts_with("W179")), "{:?}", got);
    let note = second["note"].as_str().unwrap();
    assert!(note.contains("don't send it again") && !note.contains("replaces:"), "{}", note);
    // the first waits no more: replaced by the second
    let p: Value = serde_json::from_str(&walk_find(&dir, &format!("{}.json", id))).unwrap();
    assert_eq!(p["status"], "replaced", "{}", p);
}

/// A file's text anywhere under `dir`, found by its name.
fn walk_find(dir: &Path, name: &str) -> String {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            let t = walk_find(&p, name);
            if !t.is_empty() {
                return t;
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return fs::read_to_string(p).unwrap();
        }
    }
    String::new()
}

#[test]
fn replaces_names_only_a_waiting_suggestion_of_the_same_connection() {
    let dir = space("replaces");
    let a = talk(&dir, &[call(1, "propose_patch", json!({ "op": "set_type_description", "type": "Brand", "text": "A measured brand.", "replaces": "p-20260101-000000-1" }))]);
    let text = a[0]["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert_eq!(a[0]["result"]["isError"], json!(true), "{}", a[0]);
    assert!(text.contains("`replaces` must name a suggestion of yours") && !text.contains("p-20260101-000000-1"), "{}", text);
}

#[test]
fn a_decision_that_supersedes_by_the_day_closes_the_question_asked_then() {
    let dir = space("settle");
    let file = dir.join("types/client.yaml");
    let text = fs::read_to_string(&file).unwrap();
    let closed = text.replace(
        "        status: open\n",
        "        status: open\n      - by: Sam Lee\n        at: 2026-12-14\n        source:\n          kind: gmail\n          ref: Supplied email thread\n        statement: Harbor & Pine is the agency and data partner.\n        status: decided\n        supersedes: 2026-12-12\n",
    );
    assert_ne!(text, closed);
    fs::write(&file, closed).unwrap();
    let replies = talk(&dir, &[call(1, "list", json!({ "kind": "decision", "status": "open" }))]);
    let open = replies[0]["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(!open.contains("leaving the company's role"), "the question of 12 Dec is answered: {}", open);
    // and `supersedes` written as a day is no warning
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(!out.contains("W139"), "{}", out);
}

#[test]
fn a_new_entity_or_link_like_one_already_there_is_asked_about() {
    let dir = space("twice");
    let a = answer(&talk(&dir, &[call(1, "propose_patch", json!({ "ops": [
        { "op": "add_type", "name": "MediaSpend", "domain": "Marketing Data Contracts", "description": "Spend by day.", "properties": { "date": "date", "location": "string", "campaign_id": { "type": "string", "key": true }, "spend": "number" } },
        { "op": "add_relationship", "type": "Brand", "name": "owned_by", "to": "Client", "cardinality": "many-to-one", "via": "client_id", "description": "Who owns the brand." }
    ], "reason": "Spend and ownership" }))])[0]);
    let w = said(&a["diagnostics"], "W180");
    assert!(w.contains("`MediaSpend` looks like `MediaSpendDaily`"), "{}", a);
    assert!(w.contains("which `Brand.belongs_to` already joins"), "{}", a);
}

#[test]
fn a_space_with_open_questions_or_columns_as_text_says_so() {
    let dir = space("static");
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(!out.contains("W175") && !out.contains("W176"), "the fixture has neither: {}", out);
    let file = dir.join("types/marketing_data_contract.yaml");
    let text = fs::read_to_string(&file).unwrap().replace("Keep access secrets out of Lorefile.", "Optional reach as INT64 and frequency as FLOAT64. Keep access secrets out of Lorefile.");
    fs::write(&file, text).unwrap();
    let file = dir.join("types/client.yaml");
    let text = fs::read_to_string(&file).unwrap().replace("organization_role_status: Role not confirmed yet.", "organization_role_status: 'TBD: agency or brand?'");
    fs::write(&file, text).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(out.contains("W175") && out.contains("W176"), "{}", out);
}

/// Only questions about what it means (here W177): the agent is told to look, never to change something to
/// silence one, nor to send it round again for that alone.
#[test]
fn a_suggestion_that_only_asks_says_look_and_never_silence_it() {
    let dir = space("asks");
    let a = answer(&talk(&dir, &[call(1, "propose_patch", json!({ "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "onboarding_context": "Kickoff call booked." }, "decided": email("Sam Lee", "2026-12-14", "Booked the kickoff call for next week."), "reason": "Kickoff booked" }))])[0]);
    assert_eq!(codes(&a["diagnostics"]), vec!["W177 Client".to_string()], "{}", a);
    let note = a["note"].as_str().unwrap();
    assert!(note.contains("Never change something only to make a question go away") && note.contains(&format!("`replaces: \"{}\"`", a["queued"].as_str().unwrap())), "{}", note);
}

/// A caller who may not see private definitions never reads them in these warnings: a private open question
/// is not quoted by W177, a private field's value not by W175, a private entity not named by W180.
#[test]
fn the_new_warnings_never_quote_what_is_private() {
    let dir = space("private");
    let file = dir.join("types/client.yaml");
    let text = fs::read_to_string(&file).unwrap()
        .replace("  organization_role_status: string\n", "  organization_role_status: string\n  internal_note:\n    type: string\n    private: true\n")
        .replace("    organization_role_status: Role not confirmed yet.\n", "    organization_role_status: Role not confirmed yet.\n    internal_note: 'TBD: secret margin plan'\n")
        .replace("        status: open\n", "        status: open\n      - by: Priya Shah\n        at: 2026-12-13\n        source:\n          kind: slack\n          ref: Leadership thread\n        statement: Decide whether to share the secret margin plan.\n        status: open\n        private: true\n");
    fs::write(&file, text).unwrap();
    fs::write(dir.join("types/hidden_spend.yaml"), "entity: MediaSpendDaily2\nprivate: true\ndescription: Hidden.\nproperties:\n  date: { type: date, key: true }\n  location: string\n  spend: number\n").unwrap();
    let a = answer(&talk(&dir, &[call(1, "propose_patch", json!({ "ops": [
        { "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "onboarding_context": "Kickoff call booked." }, "decided": email("Sam Lee", "2026-12-14", "Booked the kickoff call for next week.") },
        { "op": "add_type", "name": "MediaSpendDaily3", "domain": "Marketing Data Contracts", "description": "Spend.", "properties": { "date": "date", "location": "string", "spend": "number", "campaign_id": { "type": "string", "key": true } } }
    ], "reason": "Kickoff" }))])[0]);
    let all = a.to_string();
    assert!(!all.contains("secret margin plan") && !all.contains("Decide whether to share") && !all.contains("MediaSpendDaily2"), "{}", all);
}

/// With edits on, a change that answers an open question (so it leaves To settle) still waits for a person.
#[test]
fn closing_a_question_waits_for_a_person_even_with_edits_on() {
    let dir = space("edit");
    let mut closes = email("Sam Lee", "2026-12-08", "Confirmed Harbor & Pine is the agency and data partner.");
    closes["supersedes"] = json!("2026-12-12");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"chat"}}})).unwrap();
        writeln!(stdin, "{}", call(1, "propose_patch", json!({ "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "organization_role_status": "Agency and data partner." }, "decided": closes, "reason": "Role confirmed" }))).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().nth(1).unwrap()).unwrap();
    let a = answer(&reply);
    assert_eq!(a["written"], false, "{}", a);
    assert!(a["queued"].as_str().is_some() && a["note"].as_str().unwrap().contains("leaves To settle"), "{}", a);
    assert!(fs::read_to_string(dir.join("types/client.yaml")).unwrap().contains("Role not confirmed yet."), "nothing written");
}

/// Every waiting suggestion in the space, by id and status.
fn proposals_now(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(d: &Path, out: &mut Vec<(String, String)>) {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("p-") && n.ends_with(".json")) {
                if let Ok(v) = serde_json::from_str::<Value>(&fs::read_to_string(&p).unwrap_or_default()) {
                    out.push((v["id"].as_str().unwrap_or("").to_string(), v["status"].as_str().unwrap_or("").to_string()));
                }
            }
        }
    }
    walk(&dir.join(".lorefile"), &mut out);
    out
}

/// learn_file hears the same checks (0.4.18): an open question and typed columns written in what it saves
/// (W175, W176), each with its fix, and the note says how to send the corrected one in its place. Sent
/// again, corrected, the earlier one is replaced: one suggestion waits. (learn_file cites no links, so W179
/// can't come from it.)
#[test]
fn learn_file_hears_the_checks_and_its_correction_replaces_it() {
    let dir = space("learn-file");
    let columns = json!([
        { "name": "day", "examples": ["2026-12-01", "2026-12-02"] },
        { "name": "dma", "examples": ["501", "803"] },
        { "name": "ad_cost", "examples": ["120.5", "88"] }
    ]);
    let first = answer(&talk(&dir, &[call(1, "learn_file", json!({
        "file_name": "partner_delivery.csv", "columns": columns, "entity": "PartnerDelivery",
        "description": "Open: which grain this is. Delivery as the partner reports it: impressions as INT64 and reach as INT64.",
        "answers": {}, "skip_because": "just keep the shape for now", "reason": "The partner's delivery file"
    }))])[0]);
    assert_eq!(first["saved"], true, "{}", first);
    let id = first["queued"].as_str().unwrap().to_string();
    let got = codes(&first["diagnostics"]);
    assert!(got.contains(&"W175 PartnerDelivery".to_string()) && got.contains(&"W176 PartnerDelivery".to_string()), "{:?} {}", got, first);
    for d in first["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W175" || d["code"] == "W176") {
        assert!(d["fix"].as_str().is_some_and(|f| !f.is_empty()), "no fix: {}", d);
    }
    assert!(first["note"].as_str().unwrap().contains(&format!("`replaces: \"{}\"`", id)), "{}", first["note"]);
    let second = answer(&talk(&dir, &[call(2, "learn_file", json!({
        "file_name": "partner_delivery.csv", "columns": columns, "entity": "PartnerDelivery",
        "description": "One day of one DMA's paid delivery, as the partner reports it.",
        "answers": {}, "skip_because": "just keep the shape for now", "reason": "The same, corrected", "replaces": id
    }))])[0]);
    assert_eq!(second["replaced"], json!(id), "{}", second);
    assert!(!codes(&second["diagnostics"]).iter().any(|c| c.starts_with("W175") || c.starts_with("W176")), "{}", second);
    let waiting: Vec<_> = proposals_now(&dir).into_iter().filter(|(_, s)| s == "pending").collect();
    assert_eq!(waiting.len(), 1, "{:?}", waiting);
}

/// learn_run hears them too: a claim that writes an open question and typed columns into a description, with
/// fixes, and the corrected run, sent again, takes the first one's place. (A run's proof is its own steps,
/// never a link, so W179 can't come from it.)
#[test]
fn learn_run_hears_the_checks_and_its_correction_replaces_it() {
    let dir = space("learn-run");
    let run = |text: &str, replaces: Option<&str>| {
        let mut a = json!({
            "run_name": "partner handoff check, 14 Dec", "run_at": "2026-12-14",
            "steps": [{ "n": 1, "action": "read the brand list", "result": "Fennel Outdoor listed as a brand" }],
            "claims": [{ "op": "set_type_description", "type": "Brand", "text": text, "evidence_step": 1 }],
            "answers": { "by": "Robin Park", "confirmed": [] },
            "reason": "What the handoff check showed"
        });
        if let Some(r) = replaces {
            a["replaces"] = json!(r);
        }
        answer(&talk(&dir, &[call(1, "learn_run", a)])[0])
    };
    let first = run("TBD: who owns each brand. Delivery columns: impressions as INT64 and reach as INT64.", None);
    assert_eq!(first["saved"], true, "{}", first);
    let id = first["queued"].as_str().unwrap().to_string();
    let got = codes(&first["diagnostics"]);
    assert!(got.contains(&"W175 Brand".to_string()) && got.contains(&"W176 Brand".to_string()), "{:?} {}", got, first);
    assert!(first["diagnostics"].as_array().unwrap().iter().all(|d| d.get("fix").is_some()), "{}", first);
    assert!(first["fix_first"].as_str().unwrap().contains(&format!("`replaces: \"{}\"`", id)), "{}", first);
    let second = run("The business or brand whose spend and revenue are measured.", Some(&id));
    assert_eq!(second["replaced"], json!(id), "{}", second);
    assert!(second.get("diagnostics").is_none(), "{}", second);
    let waiting: Vec<_> = proposals_now(&dir).into_iter().filter(|(_, s)| s == "pending").collect();
    assert_eq!(waiting.len(), 1, "{:?}", waiting);
}

/// `replaces` on learn_file and learn_run names the one to replace even when the corrected one is another file
/// shape or another run name: set aside at once (the call holds the decision lock already, and never waits on
/// it twice), and one suggestion waits.
#[test]
fn learn_replaces_names_the_one_to_replace_when_the_shape_or_run_changed() {
    let dir = space("learn-replaces");
    let first = answer(&talk(&dir, &[call(1, "learn_file", json!({
        "file_name": "partner_delivery.csv", "entity": "PartnerDelivery",
        "columns": [{ "name": "day", "examples": ["2026-12-01"] }, { "name": "dma", "examples": ["501"] }, { "name": "ad_cost", "examples": ["120.5"] }],
        "description": "Delivery as the partner reports it: impressions as INT64 and reach as INT64.",
        "answers": {}, "skip_because": "just keep the shape for now"
    }))])[0]);
    let id = first["queued"].as_str().unwrap().to_string();
    let started = std::time::Instant::now();
    let second = answer(&talk(&dir, &[call(2, "learn_file", json!({
        "file_name": "partner_delivery.csv", "entity": "PartnerDelivery",
        "columns": [{ "name": "day", "examples": ["2026-12-01"] }, { "name": "dma", "examples": ["501"] }, { "name": "ad_cost", "examples": ["120.5"] }, { "name": "impressions", "examples": ["1000"] }, { "name": "reach", "examples": ["800"] }],
        "description": "One day of one DMA's paid delivery, as the partner reports it.",
        "answers": {}, "skip_because": "just keep the shape for now", "replaces": id
    }))])[0]);
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "it never waits on the lock it holds");
    assert_eq!(second["replaced"], json!(id), "{}", second);
    assert_eq!(proposals_now(&dir).into_iter().filter(|(_, s)| s == "pending").count(), 1);

    let run = |name: &str, text: &str, replaces: Option<&str>| {
        let mut a = json!({
            "run_name": name, "run_at": "2026-12-14",
            "steps": [{ "n": 1, "action": "read the brand list", "result": "Fennel Outdoor listed as a brand" }],
            "claims": [{ "op": "set_type_description", "type": "Brand", "text": text, "evidence_step": 1 }],
            "answers": { "by": "Robin Park", "confirmed": [] }
        });
        if let Some(r) = replaces {
            a["replaces"] = json!(r);
        }
        answer(&talk(&dir, &[call(1, "learn_run", a)])[0])
    };
    let r1 = run("handoff check, 14 Dec", "TBD: who owns each brand.", None);
    let rid = r1["queued"].as_str().unwrap().to_string();
    let r2 = run("handoff check, corrected", "The business or brand whose spend and revenue are measured.", Some(&rid));
    assert_eq!(r2["replaced"], json!(rid), "{}", r2);
    assert_eq!(proposals_now(&dir).into_iter().filter(|(_, s)| s == "pending").count(), 2, "the file's and the run's");
}

/// Ordinary descriptions are not open questions: "Open questions asked in the survey", a field `open`
/// described "Open: true while the ticket waits".
#[test]
fn ordinary_descriptions_are_not_open_questions() {
    let dir = space("ordinary");
    fs::write(dir.join("types/ticket.yaml"), "entity: Ticket\ndescription: Open questions asked in the survey, as free text.\nproperties:\n  ticket_id: { type: string, key: true }\n  open: { type: boolean, description: 'Open: true while the ticket waits for a reply.' }\n  note: { type: string, description: 'To confirm a booking, the customer replies YES.' }\n").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(!out.contains("W175"), "{}", out);
}
