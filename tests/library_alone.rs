//! The library alone (`lorefile = { version = "0.4", default-features = false }`): what needs no
//! program to check, so CI runs it built without the `cli` feature too. Private definitions reach
//! no answer unless asked for; `plan` holds back a file that names one and never shows a secret
//! (W130); `validate()` holds back a private file's words; what `propose` refuses, and that its
//! author is always an agent; a check's notes and RT-005's cases. tests/library.rs compares the
//! same answers with the program's.

#[path = "support/library_common.rs"]
mod common;

use common::*;
use lorefile::{Change, Error, Inputs, Level, Note, Space, SummaryAsk, Verdict};
use serde_json::{json, Value as Json};
use std::fs;

#[test]
fn summary_has_no_history_line_and_refuses_what_mcp_refuses() {
    let space = Space::load(root().join("examples/ecommerce")).unwrap();
    let plain = space.summary(&SummaryAsk::new()).unwrap();
    assert!(plain.starts_with("# ") && !plain.contains("History: "), "{}", plain);
    let task = space.summary(&SummaryAsk::new().task("refund an order").max_words(300)).unwrap();
    assert!(task.contains("refund_order") && task.contains("RT-005"), "{}", task);
    for (ask, word) in [(SummaryAsk::new().max_words(50), "max_words"), (SummaryAsk::new().area("Nowhere"), "Nowhere"), (SummaryAsk::new().task("  "), "task")] {
        match space.summary(&ask) {
            Err(Error::Refused { message }) => assert!(message.contains(word), "{}", message),
            other => panic!("{}: {:?}", word, other),
        }
    }
}

#[test]
fn a_note_names_a_rule_only_for_the_row_it_reads() {
    // RT-005 reads `customer.customer_id` and `order.customer_id`, never the card's: a card row without
    // `customer_id` (the README's) gets no note, and the rows RT-005 does read still do
    let space = Space::load(root().join("examples/ecommerce")).unwrap();
    let card = json!({ "payment_method_id": "PM-88213", "status": "active" });
    let check = space.check("refund_order", &Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card.clone()).set("customer", "CUS-0107")).unwrap();
    assert_eq!(check.verdict, Verdict::Pass);
    assert!(check.notes.is_empty(), "{:?}", check.notes);
    // `Approval::entry` counts from 1, as `lorefile check` says it: "approval: nobody (entry 4 of 4: otherwise)"
    let a = check.approval.as_ref().expect("refund_order has approvals");
    assert_eq!((a.entry, a.of, a.by.is_empty()), (Some(4), 4, true), "{:?}", a);
    let neither = space.check("refund_order", &Inputs::new().set("order", json!({ "order_id": "ORD-1007", "status": "delivered", "payment_status": "paid", "total_usd": 189.0, "is_first_order": false, "payment_method_id": "PM-88213" })).set("rma", "RET-501").set("payment_method", card).set("customer", json!({ "fraud_flag": false }))).unwrap();
    assert_eq!(neither.verdict, Verdict::Fail, "two rows that both leave out customer_id don't match");
    assert_eq!(neither.results.iter().filter(|r| !r.passed).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["RT-005"]);
    for input in ["order", "customer"] {
        assert!(neither.notes.iter().any(|n| n == &format!("`customer_id` is not in the row passed as `{}`; read as null (RT-005 reads it)", input)), "{}: {:?}", input, neither.notes);
    }
    assert!(!neither.notes.iter().any(|n| n.contains("payment_method")), "{:?}", neither.notes);
    // and two rows that both say `customer_id: ""` (or only spaces) don't match either: `filled()`
    for blank in ["", "  "] {
        let order = json!({ "order_id": "ORD-1007", "customer_id": blank, "status": "delivered", "payment_status": "paid", "total_usd": 189.0, "is_first_order": false, "payment_method_id": "PM-88213" });
        let check = space.check("refund_order", &Inputs::new().set("order", order).set("rma", "RET-501").set("payment_method", common::card()).set("customer", json!({ "customer_id": blank, "fraud_flag": false }))).unwrap();
        assert_eq!(check.verdict, Verdict::Fail, "{:?}: {}", blank, check.summary);
        assert_eq!(check.results.iter().filter(|r| !r.passed).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["RT-005"]);
    }
}

#[test]
fn plan_holds_back_what_every_other_answer_holds_back() {
    let (_s, dir) = private_with_sources("plan-private");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let private_here = ["Patron", "Hideout", "vault"];
    let named = |text: &str| private_here.iter().copied().filter(|n| text.contains(n)).collect::<Vec<_>>();

    // a file that only names a private definition (ontology.yaml's comment, log_hours's input type)
    // shows no text; asked with include_private, it does
    for op in [json!({ "op": "add_area", "name": "Admin", "description": "Paperwork." }), json!({ "op": "set_callers", "action": "log_hours", "may_be_called_by": ["support-agent"] })] {
        let change = Change::ops([op.clone()]);
        let p = space.plan(&change).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        assert!(named(&text).is_empty() && leaks(&text).is_empty(), "{} -> {:?} {:?} in {}", op, named(&text), leaks(&text), text);
        assert!(p.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{} -> {:?}", op, p.files);
        let shown = owner.plan(&change).unwrap();
        assert!(shown.files.iter().all(|f| !f.held_back && f.before.contains("Patron")), "{} -> {:?}", op, shown.files);
    }

    // a source file's secrets never show, to either caller, and its W130 still says so
    let info = Change::ops([json!({ "op": "set_source_info", "connection": "wh", "owner": "Sam" })]);
    for (who, s) in [("agent", &space), ("owner", &owner)] {
        let p = s.plan(&info).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        for secret in ["MADEUP-PW-4417", "MADEUP-TOKEN-5528", "MADEUP-URLPW-6639"] {
            assert!(!text.contains(secret), "{} sees {} in {}", who, secret, text);
        }
        let f = &p.files[0];
        assert!(!f.held_back && f.after.contains("owner: Sam") && f.after.contains("password: (not shown)") && f.before.contains("token: (not shown)"), "{}: {:?}", who, f);
        assert!(f.after.contains("url: (not shown)") && f.after.contains("host: db.example.invalid"), "{}: {}", who, f.after);
        assert!(p.diagnostics.iter().any(|d| d.code == "W130"), "{}: {:?}", who, p.diagnostics);
    }

    // a refusal names nothing private: `plan` says what `propose` says
    for op in [json!({ "op": "order_areas", "order": ["Work"] }), json!({ "op": "delete_area", "area": "Work" }), json!({ "op": "set_source_info", "connection": "nosuch", "owner": "Sam" })] {
        let change = Change::ops([op.clone()]);
        let planned = match space.plan(&change) {
            Err(Error::Refused { message }) => message,
            other => panic!("{} -> {:?}", op, other.map(|p| p.summary)),
        };
        assert!(named(&planned).is_empty(), "{} -> {}", op, planned);
        assert!(planned.contains("(private)"), "{} -> {}", op, planned);
        let proposed = match space.propose(&change, &Note::new("r")) {
            Err(Error::Refused { message }) => message,
            other => panic!("{} -> {:?}", op, other.map(|q| q.summary)),
        };
        assert_eq!(planned.trim_end_matches(" (nothing was written)"), proposed.trim_end_matches(" (nothing was written)"), "{}", op);
        // asked with include_private, the names are there
        match owner.plan(&change) {
            Err(Error::Refused { message }) => assert!(!named(&message).is_empty(), "{} -> {}", op, message),
            other => panic!("{} -> {:?}", op, other.map(|p| p.summary)),
        }
    }
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().next().is_none(), "a refused proposal was queued");
}

#[test]
fn plan_shows_no_part_of_a_secret_that_is_a_list_or_a_map_and_an_addresss_host() {
    // re-check of PR #30, 1: a flagged setting that is a map says its secret in a key
    // (`pages: { "LEAKPAGENAME31?x=1": /x }` on the repository's own leak fixture)
    let (_s, leak) = Scratch::copy("plan-leak", "tests/fixtures/website-leak", "shop");
    let space = Space::load(&leak).unwrap();
    let info = Change::ops([json!({ "op": "set_source_info", "connection": "social", "owner": "Sam" })]);
    for (who, s) in [("agent", space.clone()), ("owner", space.include_private())] {
        let p = s.plan(&info).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        let planted: Vec<&str> = text.match_indices("LEAK").map(|(i, _)| &text[i..(i + 16).min(text.len())]).filter(|t| !t.starts_with("LEAKDESC")).collect();
        assert!(planted.is_empty(), "{} sees {:?}", who, planted);
        assert!(p.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{}: {:?}", who, p.files);
    }
    // the same for a plain source: `password: { MADEUP-ZZ9: 1 }`
    let s = Scratch::new("plan-map");
    fs::create_dir_all(s.0.join("sources")).unwrap();
    fs::create_dir_all(s.0.join("types")).unwrap();
    fs::write(s.0.join("ontology.yaml"), "name: shop\nformat: 5\ndescription: A shop.\n").unwrap();
    fs::write(s.0.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n").unwrap();
    fs::write(s.0.join("sources/wh.yaml"), "connection: wh\nkind: postgres\ndescription: The warehouse.\npassword:\n  MADEUP-ZZ9: 1\n").unwrap();
    fs::write(s.0.join("sources/db.yaml"), "connection: db\nkind: postgres\ndescription: The database.\nserver: postgres://app:MADEUP-ZZ8@db.example.invalid:5432/prod\n").unwrap();
    let space = Space::load(&s.0).unwrap();
    for (who, s) in [("agent", space.clone()), ("owner", space.include_private())] {
        let p = s.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "wh", "owner": "Sam" })])).unwrap();
        assert!(!serde_json::to_string(&p).unwrap().contains("MADEUP"), "{}: {:?}", who, p.files);
        assert!(p.files.iter().all(|f| f.held_back), "{}: {:?}", who, p.files);
        // re-check of PR #30, 2: an address written with its scheme keeps its host, with `***` for its password
        let p = s.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "db", "owner": "Sam" })])).unwrap();
        let f = &p.files[0];
        assert!(!f.held_back && f.after.contains("server: postgres://app:***@db.example.invalid:5432/prod") && f.after.contains("owner: Sam"), "{}: {:?}", who, f);
        assert!(!serde_json::to_string(&p).unwrap().contains("MADEUP"), "{}", who);
    }
}

#[test]
fn validate_holds_back_a_private_files_words_and_says_no_change() {
    let (_s, dir) = Scratch::copy("validate-private", "tests/fixtures/private", "consultant");
    // a private file that doesn't parse: its words are a private file's words
    fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: school run\n    means: Preference\n    bogus_cassowary_key: 1\n").unwrap();
    // and a private guardrail with a warning (no rationale on a blocking rule is W102)
    let space = Space::load(&dir).unwrap();
    let report = space.validate();
    let text = serde_json::to_string(&report).unwrap();
    assert!(!text.contains("cassowary") && !text.contains("private/glossary") && leaks(&text).is_empty(), "{}", text);
    assert!(!text.contains("with this change"), "{}", text);
    let e001 = report.diagnostics().iter().find(|d| d.code == "E001").expect("the parse error keeps its code");
    assert_eq!(e001.message, "A private definition has an error; ask the owner.");
    assert_eq!(e001.level, Level::Error);
    assert!(!report.ok(), "a held-back error still counts");
    // asked with include_private, the words are there
    let shown = serde_json::to_string(&space.include_private().validate()).unwrap();
    assert!(shown.contains("bogus_cassowary_key") && shown.contains("private/glossary.yaml"), "{}", shown);
}

#[test]
fn propose_refuses_what_it_cannot_queue_and_the_author_is_always_an_agent() {
    let (_s, dir) = Scratch::copy("refuse", "examples/ecommerce", "shop");
    let space = Space::load(&dir).unwrap();
    // a change that would leave an error is not queued
    let broken = Change::ops([json!({ "op": "add_relationship", "type": "Order", "name": "shipped_from", "to": "Nowhere", "cardinality": "many-to-one", "description": "Where it left." })]);
    match space.propose(&broken, &Note::new("r")) {
        Err(Error::Invalid { diagnostics }) => {
            assert!(diagnostics.iter().any(|d| d.level == Level::Error), "{:?}", diagnostics);
            let e = Error::Invalid { diagnostics: diagnostics.clone() };
            assert!(e.code().is_some_and(|c| c.starts_with('E')), "{:?}", e.code());
        }
        Err(Error::Refused { message }) => assert!(message.contains("Nowhere"), "{}", message),
        other => panic!("{:?}", other.map(|q| q.id)),
    }
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing was queued");
    // a name outside the rule is refused; one that reads like a person stays an agent's
    assert!(matches!(space.propose(&shopper(), &Note::new("r").from_agent("Sam\"; via page")), Err(Error::Refused { .. })));
    let q = space.propose(&shopper(), &Note::new("r").from_agent("person via page")).unwrap();
    let p: Json = serde_json::from_str(&fs::read_to_string(&q.path).unwrap()).unwrap();
    assert!(p["via"].as_str().unwrap().starts_with("agent via library ("), "{}", p["via"]);
    let q = space.propose(&shopper(), &Note::new("r")).unwrap();
    let p: Json = serde_json::from_str(&fs::read_to_string(&q.path).unwrap()).unwrap();
    assert_eq!(p["via"], "agent via library");
    // a format 4 space is read, never saved to: W157's sentence (tests/library.rs: as MCP says it)
    let (_t, old) = Scratch::copy("older", "tests/fixtures/format4-everything", "old");
    let before = snapshot(&old);
    let old_space = Space::load(&old).unwrap();
    let op = json!({ "op": "add_term", "term": "gig", "means": "Project", "description": "What the team calls a project." });
    for e in [old_space.propose(&Change::ops([op.clone()]), &Note::new("r")).map(|_| ()), old_space.plan(&Change::ops([op])).map(|_| ())] {
        match e {
            Err(Error::Refused { message }) => assert!(message.starts_with("This space is format 4.") && message.contains("will not save to it"), "{}", message),
            other => panic!("{:?}", other),
        }
    }
    let mut now = snapshot(&old);
    now.retain(|p, _| !p.starts_with(".lorefile"));
    assert_eq!(now, before, "nothing written to the format 4 space");
}

#[test]
fn private_definitions_reach_no_answer_unless_asked_for() {
    let (_s, dir) = Scratch::copy("private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();

    // summary: MCP's footer; with include_private, its "Private here" line (word for word: tests/library.rs)
    let summary = space.summary(&SummaryAsk::new()).unwrap();
    assert!(leaks(&summary).is_empty(), "{:?}\n{}", leaks(&summary), summary);
    assert!(summary.contains("Not shown: "), "{}", summary);
    let full = owner.summary(&SummaryAsk::new()).unwrap();
    assert!(full.contains("Patron") && full.contains("Private here"), "{}", full);

    // check: the same verdict and lines either way; a private guardrail's line holds back its words
    let inputs = Inputs::new().set("engagement", "E-1").set("payer", "P-1");
    let held = space.check("log_hours", &inputs).unwrap();
    let shown = owner.check("log_hours", &inputs).unwrap();
    assert_eq!(held.verdict, Verdict::Fail);
    assert_eq!(held.verdict, shown.verdict, "private never changes a verdict");
    let ids = |c: &lorefile::Check| c.results.iter().map(|r| (r.id.clone(), r.passed)).collect::<Vec<_>>();
    assert_eq!(ids(&held), ids(&shown));
    let line = held.results.iter().find(|r| r.id == "EN-009").unwrap();
    assert!(line.private && line.name.is_empty() && line.rule.is_empty(), "{:?}", line);
    assert!(shown.results.iter().find(|r| r.id == "EN-009").is_some_and(|r| !r.private && r.name == "rate stays under the cap"));

    // a private action, a private entity: refused in MCP's words; answered when asked
    let not_shown = |n: &str| format!("{} is private here. Ask with include_private: true on a local connection.", n);
    match space.check("bill_quietly", &Inputs::new().set("engagement", "E-1")) {
        Err(Error::Refused { message }) => assert_eq!(message, not_shown("bill_quietly")),
        other => panic!("{:?}", other.map(|c| c.verdict)),
    }
    assert!(owner.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).is_ok());
    match space.where_is("Patron") {
        Err(Error::Refused { message }) => assert_eq!(message, not_shown("Patron")),
        other => panic!("{:?}", other.map(|w| w.entity)),
    }
    assert_eq!(owner.where_is("Patron").unwrap().entity, "Patron");

    // a change that touches a private definition is refused before anything is planned or queued
    let before = snapshot(&dir);
    let touch = Change::ops([json!({ "op": "add_term", "term": "sponsor", "means": "Patron", "description": "Who pays." })]);
    assert!(matches!(space.plan(&touch), Err(Error::Refused { .. })));
    assert!(matches!(space.propose(&touch, &Note::new("r")), Err(Error::Refused { .. })));
    assert_eq!(snapshot(&dir), before, "nothing written");
    assert!(owner.plan(&touch).is_ok_and(|p| p.ok));

    // and no answer to a caller who didn't ask names a private definition
    let fine = Change::ops([json!({ "op": "add_term", "term": "assignment", "means": "Engagement", "description": "What the consultant calls a piece of work." })]);
    let answers = [
        serde_json::to_string(&held).unwrap(),
        serde_json::to_string(&space.where_is("Engagement").unwrap()).unwrap(),
        serde_json::to_string(&space.validate()).unwrap(),
        serde_json::to_string(&space.plan(&fine).unwrap()).unwrap(),
        space.summary(&SummaryAsk::new().task("log hours").max_words(200)).unwrap(),
    ];
    for text in &answers {
        assert!(leaks(text).is_empty(), "{:?} in {}", leaks(text), text);
    }
    // a planned file that holds a private definition shows no text
    let engagement = Change::ops([json!({ "op": "set_type_description", "type": "Engagement", "text": "One piece of paid work, by the hour." })]);
    let p = space.plan(&engagement).unwrap();
    assert!(p.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{:?}", p.files);
    assert!(owner.plan(&engagement).unwrap().files.iter().all(|f| !f.held_back && f.after.contains("hourly_secret")));
}

// ---------------------------------------------------------------------------------------------
// McpSession (#38, experimental): MCP over a reader and a writer, inside an app, with no port.
// It needs no feature, so it is tested here, with the library alone.
// ---------------------------------------------------------------------------------------------

use lorefile::{McpOptions, McpSession};

/// One `tools/call` through a session: whether it is an error, and the text of each part.
fn session_tool(s: &mut McpSession, name: &str, args: Json) -> (bool, Vec<String>) {
    let reply: Json = serde_json::from_str(&s.handle(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string()).unwrap()).unwrap();
    let r = &reply["result"];
    (r["isError"].as_bool().unwrap_or(false), r["content"].as_array().unwrap_or_else(|| panic!("{}", reply)).iter().map(|c| c["text"].as_str().unwrap_or("").to_string()).collect())
}

fn session_initialize(s: &mut McpSession) -> Json {
    serde_json::from_str(&s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "Test Client", "version": "1" }, "capabilities": {} } }).to_string()).unwrap()).unwrap()
}

fn session_tools(s: &mut McpSession) -> Vec<Json> {
    let reply: Json = serde_json::from_str(&s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string()).unwrap()).unwrap();
    reply["result"]["tools"].as_array().unwrap().clone()
}

fn proposals_in(dir: &std::path::Path) -> usize {
    fs::read_dir(dir.join(".lorefile/proposals")).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn a_session_answers_as_the_library_does() {
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if !p.join("ontology.yaml").is_file() {
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let (_s, dir) = Scratch::copy(&format!("session-{}", name), &format!("{}/{}", top, name), &name);
            let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
            let (error, text) = session_tool(&mut session, "summary", json!({}));
            assert!(!error, "{}: {:?}", name, text);
            let library = Space::load(&dir).unwrap().summary(&SummaryAsk::new()).unwrap();
            assert_eq!(text[0], library, "{}: the session's summary is the library's, word for word", name);
            assert!(session_tools(&mut session).iter().all(|t| t["inputSchema"]["properties"].get("space").is_none()), "{}: one space, no `space` argument", name);
        }
    }
}

#[test]
fn a_session_proposes_and_never_writes() {
    let (_s, dir) = Scratch::copy("session-propose", "examples/supply-chain", "shop");
    let before = snapshot(&dir);
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    assert_eq!(session_initialize(&mut session)["result"]["serverInfo"]["name"], "lorefile");
    // arguments asking to write change nothing: refused, or ignored, and nothing is written
    for (tool, args) in [
        ("propose_patch", json!({ "op": "add_term", "term": "parts-house", "means": "Supplier", "reason": "r", "allow_edit": true, "write": true, "commit": true })),
        ("propose_change", json!({ "file": "glossary.yaml", "content": "terms: []\n", "reason": "r", "allow_edit": true, "write": true, "commit": true })),
    ] {
        let _ = session_tool(&mut session, tool, args);
        let now = snapshot(&dir);
        assert!(before.iter().all(|(p, b)| now.get(p) == Some(b)), "{} with write arguments wrote a file", tool);
    }
    for e in fs::read_dir(dir.join(".lorefile/proposals")).into_iter().flatten() {
        let _ = fs::remove_file(e.unwrap().path());
    }
    let calls = [
        ("propose_patch", json!({ "op": "add_term", "term": "parts-house", "means": "Supplier", "reason": "Sam said so." })),
        ("propose_change", json!({ "file": "glossary.yaml", "content": format!("{}  - term: vendor-house\n    means: Supplier\n", fs::read_to_string(dir.join("glossary.yaml")).unwrap()), "reason": "Sam said so." })),
        ("propose_bundle", json!({ "files": [{ "path": "types/carrier.yaml", "content": "entity: Carrier\ndescription: Who moves the parts.\nproperties:\n  carrier_id: { type: string, key: true, description: The carrier's id. }\n" }], "reason": "Sam said so." })),
        ("learn_file", json!({ "file_name": "carriers.csv", "row_count": 2, "columns": [{ "name": "carrier_code", "examples": ["DHL", "UPS"] }, { "name": "cost_usd", "examples": [10.5, 3] }], "entity": "CarrierCost", "description": "What one carrier charged for one shipment.", "answers": { "success": { "column": "cost_usd" }, "currency": "USD" }, "reason": "Sam said so." })),
        ("learn_run", json!({ "run_name": "weekly check", "run_at": "2026-12-05", "steps": [{ "n": 1, "action": "observe", "result": "Suppliers list loads." }], "claims": [{ "op": "set_type_description", "type": "Supplier", "text": "A company we buy parts from; tier says how critical it is.", "evidence_step": 1 }], "answers": { "by": "Sam", "confirmed": [1] }, "reason": "Learned during the weekly check." })),
    ];
    for (n, (tool, args)) in calls.into_iter().enumerate() {
        let (error, text) = session_tool(&mut session, tool, args);
        assert!(!error, "{}: {:?}", tool, text);
        assert_eq!(proposals_in(&dir), n + 1, "{} queued one proposal: {:?}", tool, text);
    }
    let after = snapshot(&dir);
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{} is unchanged", path.display());
    }
    assert!(after.keys().filter(|p| !before.contains_key(*p)).all(|p| p.starts_with(".lorefile")), "only proposals were written: {:?}", after.keys().filter(|p| !before.contains_key(*p)).collect::<Vec<_>>());
    for e in fs::read_dir(dir.join(".lorefile/proposals")).unwrap() {
        let p: Json = serde_json::from_str(&fs::read_to_string(e.unwrap().path()).unwrap()).unwrap();
        assert_eq!(p["via"], "agent via MCP (Test Client)", "{}", p);
    }
}

#[test]
fn a_session_runs_no_git_that_writes() {
    let git_here = std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !git_here {
        return;
    }
    let (_s, dir) = Scratch::copy("session-git", "examples/supply-chain", "shop");
    let git = |args: &[&str]| -> String {
        let o = std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "start"]);
    let (head, branches) = (git(&["rev-parse", "HEAD"]), git(&["branch", "--list"]));
    assert!(!head.trim().is_empty());
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    assert!(!session_tool(&mut session, "propose_patch", json!({ "op": "add_term", "term": "parts-house", "means": "Supplier", "reason": "r" })).0);
    assert!(!session_tool(&mut session, "propose_bundle", json!({ "files": [{ "path": "types/carrier.yaml", "content": "entity: Carrier\ndescription: Who moves parts.\nproperties:\n  carrier_id: { type: string, key: true, description: The id. }\n" }], "reason": "r" })).0);
    assert_eq!(proposals_in(&dir), 2);
    assert_eq!((git(&["rev-parse", "HEAD"]), git(&["branch", "--list"])), (head, branches), "no branch opened, no commit made");
    let (_, summary) = session_tool(&mut session, "summary", json!({}));
    assert!(!summary[0].contains("History: "), "no History line");
}

#[test]
fn a_session_keeps_private_definitions_back_unless_the_app_allows() {
    let (_s, dir) = Scratch::copy("session-private", "tests/fixtures/private", "consultant");
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    let (_, got) = session_tool(&mut session, "summary", json!({ "include_private": true }));
    assert!(leaks(&got[0]).is_empty(), "{:?}", got);
    assert_eq!(got.last().unwrap(), "include_private is not allowed here: the app that runs this server did not allow it. This is the answer without private definitions.");
    for (tool, args) in [("summary", json!({})), ("search", json!({ "query": "patron" })), ("list", json!({ "kind": "entity" })), ("describe", json!({ "name": "Engagement" })), ("neighbors", json!({ "name": "Engagement" }))] {
        let (_, text) = session_tool(&mut session, tool, args);
        assert!(leaks(&text.join("\n")).is_empty(), "{}: {:?}", tool, text);
    }
    let resource: Json = serde_json::from_str(&session.handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": "ontology://summary" } }).to_string()).unwrap()).unwrap();
    assert!(leaks(&resource.to_string()).is_empty(), "{}", resource);
    let before = snapshot(&dir);
    let (error, text) = session_tool(&mut session, "propose_patch", json!({ "op": "add_term", "term": "sponsor", "means": "Patron", "reason": "r" }));
    assert!(error, "a propose that touches a private definition is refused: {:?}", text);
    assert_eq!(snapshot(&dir), before);
    // the app allows it
    let mut open = McpSession::open(&dir, &McpOptions::new().allow_private()).unwrap();
    let (_, got) = session_tool(&mut open, "summary", json!({ "include_private": true }));
    assert!(got[0].contains("Patron") && got.len() == 1, "{:?}", got);
}

#[test]
fn a_read_only_session_lists_and_takes_no_propose_tool() {
    let (_s, dir) = Scratch::copy("session-read", "examples/supply-chain", "shop");
    let mut session = McpSession::open(&dir, &McpOptions::new().read_only()).unwrap();
    let names: Vec<String> = session_tools(&mut session).iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    for p in ["propose_patch", "propose_change", "learn_file", "learn_run", "propose_bundle"] {
        assert!(!names.contains(&p.to_string()), "{} is listed: {:?}", p, names);
    }
    assert!(names.contains(&"validate".to_string()));
    let (error, text) = session_tool(&mut session, "propose_patch", json!({ "op": "add_term", "term": "x", "means": "Supplier" }));
    assert!(error);
    assert_eq!(text, ["this server only reads: the app that runs it turned suggestions off"]);
    assert_eq!(proposals_in(&dir), 0);
}

#[test]
fn run_answers_line_by_line_and_ends_with_its_input() {
    let (_s, dir) = Scratch::copy("session-run", "examples/supply-chain", "shop");
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    let input = format!(
        "{}\n{}\n\nnot json\n{}\n",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })
    );
    let mut out = Vec::new();
    session.run(std::io::Cursor::new(input), &mut out).unwrap();
    let lines: Vec<Json> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3, "initialize, the parse error and tools/list; the notification gets nothing: {:?}", lines);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert!(lines[2]["result"]["tools"].as_array().is_some_and(|t| !t.is_empty()));
    // a notification alone, through `handle`, answers nothing
    assert!(session.handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string()).is_none());
}

#[test]
fn open_refuses_what_load_refuses_and_makes_no_folder() {
    let s = Scratch::new("session-open");
    let gone = s.0.join("nowhere");
    assert!(matches!(McpSession::open(&gone, &McpOptions::new()), Err(Error::NotFound { .. })));
    assert!(!gone.exists(), "no folder is made");
    assert!(matches!(McpSession::open(&s.0, &McpOptions::new()), Err(Error::NotFound { .. })), "a folder with no ontology.yaml");
    let (_n, dir) = Scratch::copy("session-newer", "examples/ecommerce", "shop");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap().replace("format: 5", "format: 6");
    fs::write(dir.join("ontology.yaml"), manifest).unwrap();
    let load = Space::load(&dir).unwrap_err().to_string();
    match McpSession::open(&dir, &McpOptions::new()) {
        Err(Error::NewerFormat { message }) => assert_eq!(message, load),
        other => panic!("{:?}", other.map(|_| ())),
    }
}
