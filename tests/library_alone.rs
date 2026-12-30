//! The library alone (`lorefile = { version = "0.4", default-features = false }`): what needs no
//! program to check, so CI runs it built without the `cli` feature too. Private definitions reach
//! no answer unless asked for; `plan` holds back a file that names one and never shows a secret
//! (W130); `validate()` holds back a private file's words; what `propose` refuses, and that its
//! author is always an agent; a check's notes and RT-005's cases. tests/library.rs compares the
//! same answers with the program's.

#[path = "support/library_common.rs"]
mod common;

use common::*;
use lorefile::{Change, Decider, Error, Inputs, Level, Note, Run, Space, SummaryAsk, Verdict, Verified};
use serde_json::{json, Value as Json};
use std::fs;

#[test]
fn accepted_says_1_of_2_under_a_two_approver_policy_and_a_denied_one_is_refused_in_its_words() {
    // preview origin-policy (#76): the library's accept, as an app gives it two people
    let dir = std::env::temp_dir().join(format!("lorefile-alone-policy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Supplier }\n    approvers: 2\n  - when: { entity: Order }\n    deny: true\n").unwrap();
    fs::write(dir.join("types/supplier.yaml"), "entity: Supplier\ndescription: Someone Acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: The id. }\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One purchase.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n").unwrap();
    let space = Space::load(&dir).unwrap();
    space.propose(&Change::ops([json!({ "op": "set_type_description", "type": "Supplier", "text": "Someone Acme buys parts from." })]), &Note::new("clearer").from_agent("restock")).unwrap();
    let w = space.proposals().unwrap();
    let first = space.accept(&w[0], &Decider::person("Sam")).unwrap();
    let a = first.approvers.unwrap();
    assert!(!first.written && first.commit.is_none() && (a.have, a.need) == (1, 2), "{:?}", first);
    let w = space.proposals().unwrap();
    let second = space.accept(&w[0], &Decider::person("Priya")).unwrap();
    assert!(second.written && second.approvers.is_some_and(|a| (a.have, a.need) == (2, 2)), "{:?}", second);
    assert!(fs::read_to_string(dir.join("types/supplier.yaml")).unwrap().contains("parts"));
    // one an entry denies: refused in its words, and it waits
    space.propose(&Change::ops([json!({ "op": "set_type_description", "type": "Order", "text": "One purchase from a supplier." })]), &Note::new("clearer").from_agent("restock")).unwrap();
    let w = space.proposals().unwrap();
    match space.accept(&w[0], &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert_eq!(message, "Policy 2: a change to Order or its fields and links may not land in this space by Accept. A person can make it their own decision by editing it on the page."),
        other => panic!("{:?}", other),
    }
    assert_eq!(space.proposals().unwrap().len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn summary_has_no_history_line_and_refuses_what_mcp_refuses() {
    let space = Space::load(root().join("examples/ecommerce")).unwrap();
    let plain = space.summary(&SummaryAsk::new()).unwrap();
    assert!(plain.starts_with("# ") && !plain.contains("History: "), "{}", plain);
    let task = space.summary(&SummaryAsk::new().task("refund an order").max_words(300)).unwrap();
    assert!(task.contains("refund_order") && task.contains("RT-005"), "{}", task);
    // under 100 words answers, compact (#37)
    let small = space.summary(&SummaryAsk::new().max_words(50)).unwrap();
    assert!(small.lines().next().unwrap().ends_with(" of 50 words)"), "{}", small);
    for (ask, word) in [(SummaryAsk::new().area("Nowhere"), "Nowhere"), (SummaryAsk::new().task("  "), "task")] {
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

    // a private action, a private entity: answered as ones that aren't there (#36), with MCP's
    // words and its hint; answered when asked
    let refused = |r: Result<(), Error>| match r {
        Err(Error::Refused { message }) => message,
        Err(other) => panic!("{:?}", other),
        Ok(()) => panic!("answered"),
    };
    let quietly = refused(space.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).map(|_| ()));
    assert_eq!(quietly, refused(space.check("bill_loudly", &Inputs::new().set("engagement", "E-1")).map(|_| ())).replace("bill_loudly", "bill_quietly"));
    assert!(quietly.starts_with("unknown action `bill_quietly`. Known actions: ") && quietly.ends_with(MAYBE_PRIVATE) && quietly.matches("bill_quietly").count() == 1, "{}", quietly);
    assert!(owner.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).is_ok());
    let patron = refused(space.where_is("Patron").map(|_| ()));
    assert_eq!(patron, refused(space.where_is("Matron").map(|_| ())).replace("Matron", "Patron"));
    assert!(patron.ends_with(MAYBE_PRIVATE) && !patron.contains("is private here"), "{}", patron);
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
    for p in ["propose_patch", "propose_change", "learn_file", "learn_run", "propose_bundle", "learn_schema"] {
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

/// Spec #38 and the combined 0.4.2 (eng S7.4): a session keeps #39's "files changed" across
/// calls, as stdio does for its one client, so the first answer after an outside edit says so,
/// once; its own proposals are no outside change.
#[test]
fn a_session_says_once_that_the_files_changed_outside() {
    const CHANGED_OUTSIDE: &str = "Note: this space's files changed on disk since your last call (they were edited outside this session). This answer reads the files as they are now. What you read earlier, such as a summary or a description, may be out of date: call `summary` again if you rely on it.";
    let (_s, dir) = Scratch::copy("session-changed", "examples/supply-chain", "shop");
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    session_initialize(&mut session);
    let (error, first) = session_tool(&mut session, "summary", json!({}));
    assert!(!error && first.len() == 1, "a first read is no change: {:?}", first);
    let (error, own) = session_tool(&mut session, "propose_patch", json!({ "op": "add_term", "term": "parts-house", "means": "Supplier", "description": "A supplier of parts.", "reason": "r" }));
    assert!(!error && own.len() == 1, "{:?}", own);
    assert_eq!(session_tool(&mut session, "summary", json!({})).1.len(), 1, "the session's own proposal is not outside");
    // an edit from outside: the next answer reads it and says so, once
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    fs::write(dir.join("ontology.yaml"), format!("{}\n# edited outside the session\n", manifest.trim_end())).unwrap();
    let (error, next) = session_tool(&mut session, "summary", json!({}));
    assert!(!error, "{:?}", next);
    assert_eq!(next.len(), 2, "{:?}", next);
    assert_eq!(next[1], CHANGED_OUTSIDE);
    assert_eq!(session_tool(&mut session, "summary", json!({})).1.len(), 1, "said once");
    // `run` keeps the same flag: an edit between two calls is said by the next one
    fs::write(dir.join("ontology.yaml"), &manifest).unwrap();
    let mut out = Vec::new();
    let input = format!("{}\n", json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "summary", "arguments": {} } }));
    session.run(std::io::Cursor::new(input), &mut out).unwrap();
    let reply: Json = serde_json::from_str(String::from_utf8(out).unwrap().trim()).unwrap();
    let items = reply["result"]["content"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{}", reply);
    assert_eq!(items[1]["text"], json!(CHANGED_OUTSIDE));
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

// ---------------- the tool set and the caller of a session (#55) ----------------

use lorefile::ToolSet;

fn names_of(tools: &[Json]) -> Vec<String> {
    tools.iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

fn refusal<T>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Refused { message }) => message,
        Err(other) => panic!("{:?}", other),
        Ok(_) => panic!("not refused"),
    }
}

#[test]
fn a_core_session_offers_the_five_and_refuses_the_rest_by_name() {
    let (_s, dir) = Scratch::copy("session-core", "examples/ecommerce", "shop");
    let mut session = McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Core)).unwrap();
    let init = session_initialize(&mut session);
    let text = init["result"]["instructions"].as_str().unwrap();
    assert!(text.starts_with("This Lorefile server holds one ontology space, 'shop'. Call `summary` first: it says what"), "the core text: {}", text);
    assert!(!text.contains("shipped example") && !text.contains("propose_bundle"), "{}", text);
    let tools = session_tools(&mut session);
    assert_eq!(names_of(&tools), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    assert_eq!(names_of(&tools), ToolSet::Core.names());
    assert!(tools.iter().all(|t| t["inputSchema"]["properties"].get("space").is_none()), "one space, no `space`");
    let (error, text) = session_tool(&mut session, "describe", json!({ "name": "Order" }));
    assert!(error);
    assert_eq!(text, ["`describe` is not offered here: this session was opened with --tools core. It offers: summary, where_is, constraints_for, validate, propose_patch."]);
    let (error, _) = session_tool(&mut session, "where_is", json!({ "type": "Order" }));
    assert!(!error);
    // a list sends exactly those, in its order
    let mut two = McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Only(vec!["validate".into(), "summary".into()]))).unwrap();
    assert_eq!(names_of(&session_tools(&mut two)), ["validate", "summary"]);
    // read only still leaves out propose_patch
    let mut read = McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Core).read_only()).unwrap();
    assert_eq!(names_of(&session_tools(&mut read)), ["summary", "where_is", "constraints_for", "validate"]);
    // and the default is every tool
    let mut all = McpSession::open(&dir, &McpOptions::new()).unwrap();
    assert!(session_tools(&mut all).len() > 15);
}

#[test]
fn tool_set_takes_the_words_tools_takes_and_refuses_in_a_librarys_words() {
    assert_eq!(ToolSet::default(), ToolSet::All);
    assert_eq!(ToolSet::parse("all").unwrap(), ToolSet::All);
    assert_eq!(ToolSet::parse(" stable ").unwrap(), ToolSet::Stable);
    assert_eq!(ToolSet::parse("core").unwrap(), ToolSet::Core);
    assert_eq!(ToolSet::parse(" summary , validate,summary").unwrap(), ToolSet::Only(vec!["summary".into(), "validate".into()]));
    assert_eq!(refusal(ToolSet::parse("core,summary")), "tools: `core` is a whole set. Give it alone, or give tool names only.");
    let unknown = refusal(ToolSet::parse("summaryy"));
    assert!(unknown.starts_with("tools: no tool is called `summaryy`. The tools are: spaces, make_space, search, list, ") && unknown.ends_with(". The sets are: all, stable, core."), "{}", unknown);
    assert_eq!(refusal(ToolSet::parse("  ")), "tools needs a set: all, stable, core, or tool names with commas between them (summary,validate)");
    // it serializes as --tools writes it
    for (set, word) in [(ToolSet::All, "all"), (ToolSet::Stable, "stable"), (ToolSet::Core, "core"), (ToolSet::Only(vec!["summary".into(), "validate".into()]), "summary,validate")] {
        assert_eq!(serde_json::to_value(&set).unwrap(), json!(word));
        assert_eq!(ToolSet::parse(word).unwrap(), set);
    }
    let all = ToolSet::All.names();
    assert_eq!(all[0], "spaces");
    assert!(all.contains(&"propose_bundle".to_string()) && all.contains(&"learn_run".to_string()));
    assert_eq!(ToolSet::Stable.names(), ["spaces", "search", "list", "describe", "constraints_for", "validate", "where_is", "summary", "match_file", "learn_file", "propose_patch"]);
    // a list made by hand is checked when a session opens
    let (_s, dir) = Scratch::copy("session-badset", "examples/ecommerce", "shop");
    assert!(refusal(McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Only(vec!["nope".into()])))).starts_with("tools: no tool is called `nope`."));
    assert!(refusal(McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Only(Vec::new())))).starts_with("tools needs a set"));
    assert!(ToolSet::Only(vec!["nope".into()]).names().is_empty());
}

/// `validate(send_report)` through a session, with or without the agent's own `caller`.
fn send_report(s: &mut McpSession, caller: Option<&str>) -> Json {
    let mut args = json!({ "action": "send_report", "inputs": { "report": { "report_id": "R-1", "status": "final" } } });
    if let Some(c) = caller {
        args["caller"] = json!(c);
    }
    let (error, text) = session_tool(s, "validate", args);
    assert!(!error, "{:?}", text);
    serde_json::from_str(&text[0]).unwrap()
}

#[test]
fn acts_as_binds_the_caller_of_every_check() {
    let (_s, dir) = Scratch::copy("session-as", "tests/fixtures/verdicts/spaces/callers", "callers");
    let mut session = McpSession::open(&dir, &McpOptions::new().acts_as("reporting-agent")).unwrap();
    let j = send_report(&mut session, None);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["caller"], json!({ "name": "reporting-agent", "known_by": "connection", "allowed": true }));
    let j = send_report(&mut session, Some("marketing-agent"));
    assert_eq!((j["verdict"].as_str(), j["caller"]["name"].as_str()), (Some("pass"), Some("reporting-agent")), "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n == "caller \"marketing-agent\" ignored: this connection is reporting-agent"), "{}", j);
    // bound to another name, it fails whatever the agent says
    let mut other = McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Core).acts_as("marketing-agent")).unwrap();
    let j = send_report(&mut other, Some("reporting-agent"));
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert_eq!(j["caller"], json!({ "name": "marketing-agent", "known_by": "connection", "allowed": false }));
    // without acts_as the caller is taken as said
    let mut plain = McpSession::open(&dir, &McpOptions::new()).unwrap();
    assert_eq!(send_report(&mut plain, Some("marketing-agent"))["caller"]["known_by"], "said");
    // a name `--as` refuses is refused at open, in its words, about acts_as
    assert_eq!(refusal(McpSession::open(&dir, &McpOptions::new().acts_as("nobody"))), "`nobody` means no agent at all. Leave out acts_as to act as no caller.");
    assert_eq!(refusal(McpSession::open(&dir, &McpOptions::new().acts_as("  "))), "acts_as needs a name, like support-agent");
    assert!(refusal(McpSession::open(&dir, &McpOptions::new().acts_as("ops@acme.example"))).contains("is an address"));
    assert!(refusal(McpSession::open(&dir, &McpOptions::new().acts_as(&"a".repeat(61)))).contains("at most 60 characters"));
    assert!(refusal(McpSession::open(&dir, &McpOptions::new().acts_as("bot<script>"))).contains("letters, digits, spaces"));
    // refused before the folder is read: nothing is made
    let gone = dir.join("nowhere");
    assert!(matches!(McpSession::open(&gone, &McpOptions::new().acts_as("nobody")), Err(Error::Refused { .. })));
    assert!(!gone.exists());
}

/// #68: a session's bound caller is in what it proposes: `via`'s tail and `Waiting::caller`.
#[test]
fn a_sessions_bound_caller_names_what_it_proposes() {
    let (_s, dir) = Scratch::copy("session-as-propose", "examples/ecommerce", "shop");
    let mut session = McpSession::open(&dir, &McpOptions::new().acts_as("support-agent")).unwrap();
    session_initialize(&mut session);
    let (error, text) = session_tool(&mut session, "propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "The shop floor says patron." }));
    assert!(!error, "{:?}", text);
    let mut plain = McpSession::open(&dir, &McpOptions::new()).unwrap();
    session_initialize(&mut plain);
    let (error, text) = session_tool(&mut plain, "propose_patch", json!({ "op": "add_term", "term": "guest", "means": "Customer", "reason": "The café says guest." }));
    assert!(!error, "{:?}", text);
    let waiting = Space::load(&dir).unwrap().proposals().unwrap();
    assert_eq!(waiting.len(), 2);
    let bound = waiting.iter().find(|w| w.caller.is_some()).expect("the bound session's proposal");
    assert_eq!((bound.via.as_str(), bound.caller.as_deref()), ("agent via MCP (Test Client) as support-agent", Some("support-agent")));
    let other = waiting.iter().find(|w| w.caller.is_none()).unwrap();
    assert_eq!(other.via, "agent via MCP (Test Client)");
    assert_eq!(serde_json::to_value(bound).unwrap()["caller"], "support-agent");
}

// ---------------- is_stale and refresh (#39) ----------------

fn hours_ago(h: u64) -> std::time::SystemTime {
    std::time::SystemTime::now() - std::time::Duration::from_secs(h * 3600)
}

/// Write a file and set its modified time, as a sync tool that keeps times does.
fn write_at(path: &std::path::Path, text: &str, t: std::time::SystemTime) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, text).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

fn product(text: &str) -> String {
    format!("entity: Product\ndescription: {}\nproperties:\n  product_id: {{ type: string, key: true, description: The product's code. }}\n", text)
}

/// Acme Shop beside its base: `shop` uses the space `base`, whose file is older than the manifest.
fn shop_on_a_base(tag: &str) -> (Scratch, std::path::PathBuf) {
    let s = Scratch::new(tag);
    write_at(&s.0.join("base/ontology.yaml"), "name: base\nformat: 5\n", hours_ago(40));
    write_at(&s.0.join("base/types/supplier.yaml"), "entity: Supplier\ndescription: Who sends the stock.\nproperties:\n  supplier_id: { type: string, key: true, description: The supplier's code. }\n", hours_ago(40));
    let dir = s.0.join("shop");
    write_at(&dir.join("types/product.yaml"), &product("A drop is a product launch."), hours_ago(30));
    write_at(&dir.join("ontology.yaml"), "name: shop\nformat: 5\ndescription: Acme Shop.\nuses:\n  - space: base\n", hours_ago(1));
    (s, dir)
}

#[test]
fn is_stale_sees_an_outside_edit_and_refresh_reads_it() {
    let (_s, dir) = shop_on_a_base("stale");
    let space = Space::load(&dir).unwrap();
    assert!(!space.is_stale());
    let same = space.refresh().unwrap();
    assert_eq!(same.summary(&SummaryAsk::new()).unwrap(), space.summary(&SummaryAsk::new()).unwrap());
    // the same number of bytes, yesterday's time, another file still the newest
    write_at(&dir.join("types/product.yaml"), &product("A drop is a timed discount."), hours_ago(24));
    assert!(space.is_stale(), "an edit that keeps the size, with an older time");
    let old = space.summary(&SummaryAsk::new()).unwrap();
    assert!(old.contains("a product launch") && !old.contains("a timed discount"), "a snapshot keeps what it read: {}", old);
    let fresh = space.refresh().unwrap();
    assert!(!fresh.is_stale());
    let new = fresh.summary(&SummaryAsk::new()).unwrap();
    assert!(new.contains("a timed discount") && !new.contains("a product launch"), "{}", new);
    assert!(space.summary(&SummaryAsk::new()).unwrap().contains("a product launch"), "the old space is not changed");
}

#[test]
fn refresh_keeps_the_private_view_it_came_from() {
    let (_s, dir) = Scratch::copy("stale-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let path = dir.join("private/glossary.yaml");
    let text = fs::read_to_string(&path).unwrap().replace("No calls on Mondays before 9:30.", "No calls on Fridays after 16:00.");
    write_at(&path, &text, hours_ago(48));
    assert!(space.is_stale() && owner.is_stale());
    let public = space.refresh().unwrap();
    assert!(!public.includes_private(), "a refresh never widens what is shown");
    let summary = public.summary(&SummaryAsk::new()).unwrap();
    assert!(leaks(&summary).is_empty() && !summary.contains("school run") && !summary.contains("Fridays"), "{:?}\n{}", leaks(&summary), summary);
    let shown = owner.refresh().unwrap();
    assert!(shown.includes_private());
    let full = shown.summary(&SummaryAsk::new()).unwrap();
    assert!(full.contains("Patron"), "{}", full);
}

#[test]
fn is_stale_ignores_rows_and_proposals_and_sees_a_used_space() {
    let (_s, dir) = shop_on_a_base("stale-ignores");
    let space = Space::load(&dir).unwrap();
    space.propose(&Change::ops([json!({ "op": "add_term", "term": "drop", "means": "Product", "description": "A product launch." })]), &Note::new("What the team calls it.")).unwrap();
    assert!(dir.join(".lorefile/proposals").is_dir());
    write_at(&dir.join("data/products.csv"), "product_id\nP-1\n", hours_ago(0));
    write_at(&dir.join("data/more.yaml"), "rows: 1\n", hours_ago(0));
    assert!(!space.is_stale(), "a proposal and rows are no change to the definitions");
    write_at(&dir.parent().unwrap().join("base/types/supplier.yaml"), "entity: Supplier\ndescription: Who ships the stock.\nproperties:\n  supplier_id: { type: string, key: true, description: The supplier's code. }\n", hours_ago(50));
    assert!(space.is_stale(), "a file of a used space changed");
    assert!(space.refresh().unwrap().summary(&SummaryAsk::new()).unwrap().contains("Who ships the stock."));
}

#[test]
fn refresh_of_a_folder_that_is_gone_is_not_found_and_the_old_space_still_answers() {
    let (s, dir) = shop_on_a_base("stale-gone");
    let space = Space::load(&dir).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(space.is_stale());
    assert!(matches!(space.refresh(), Err(Error::NotFound { .. })), "{:?}", space.refresh().map(|_| ()));
    assert!(space.summary(&SummaryAsk::new()).unwrap().contains("a product launch"));
    drop(s);
}

// ---------------- learn_run (#32) ----------------

/// A newsletter space (tests/learn_run.rs): a Draft, and the action that sends it.
fn newsletter(tag: &str) -> (Scratch, std::path::PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("newsletter");
    for (rel, text) in [
        ("ontology.yaml", "name: newsletter\nversion: 0.1.0\nformat: 5\ndescription: A weekly newsletter.\n"),
        ("types/draft.yaml", "entity: Draft\ndescription: A newsletter being written.\nproperties:\n  draft_id: { type: string, key: true }\n  list_size: integer\n"),
        ("actions/send_newsletter.yaml", "# who may send, and when\naction: send_newsletter\ndescription: Send the week's newsletter.\ninputs:\n  draft: Draft\napprovals: [{ by: Editor }]\n"),
        ("actions/publish_post.yaml", "action: publish_post\ndescription: Publish a post.\ninputs:\n  draft: Draft\n"),
    ] {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    (s, dir)
}

/// tests/learn_run.rs's example call, as a `Run`: a blocking guardrail (step 14) and a description
/// (step 22); step 30 is cited by nothing.
fn weekly_run() -> Run {
    Run::new("weekly newsletter, 5 Dec", "2026-11-28")
        .step(14, "send_newsletter", "Refused: lists over 500 need approval")
        .step(22, "observe", "Draft saved automatically (every 30s)")
        .step(30, "observe", "Nothing cites this step, so it is never kept")
        .claim(json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "draft.list_size <= 500", "severity": "block", "rationale": "Big sends go to the manager first.", "evidence_step": 14 }))
        .claim(json!({ "op": "set_type_description", "type": "Draft", "text": "A newsletter being written. It autosaves every 30 seconds.", "evidence_step": 22 }))
        .reason("Learned during the weekly newsletter run.")
        .from_agent("shop-assistant")
}

fn json_proposals_in(dir: &std::path::Path) -> usize {
    fs::read_dir(dir.join(".lorefile/proposals")).map(|d| d.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()).unwrap_or(0)
}

#[test]
fn learn_run_asks_first_and_writes_nothing() {
    let (_s, dir) = newsletter("learn-ask");
    let before = snapshot(&dir);
    let space = Space::load(&dir).unwrap();
    let asked = space.learn_run(&weekly_run()).unwrap();
    assert!(!asked.saved && asked.queued.is_none() && asked.path.is_none(), "{:?}", asked);
    assert_eq!(asked.questions.first().map(String::as_str), Some("Who was this run for? (a name or a role)"), "{:?}", asked.questions);
    assert!(asked.questions.iter().any(|q| q.contains("Large lists need approval")), "the blocking guardrail's question: {:?}", asked.questions);
    assert_eq!(asked.would_save.len(), 2, "{:?}", asked.would_save);
    assert!(asked.would_save[0].needs_yes && !asked.would_save[1].needs_yes, "{:?}", asked.would_save);
    assert_eq!((asked.would_save[0].steps.as_slice(), asked.would_save[1].steps.as_slice()), (&[14][..], &[22][..]));
    assert!(asked.say.starts_with("Nothing was saved"), "{}", asked.say);
    assert_eq!(asked.detail["saved"], json!(false));
    assert_eq!(snapshot(&dir), before, "the folder is byte for byte the same");
    assert!(!dir.join(".lorefile").exists(), "no .lorefile/ appears");
}

#[test]
fn learn_run_queues_one_proposal_and_never_writes_yaml() {
    let (_s, dir) = newsletter("learn-queue");
    let before = snapshot(&dir);
    let space = Space::load(&dir).unwrap();
    let learned = space.learn_run(&weekly_run().answers("Dana", [1])).unwrap();
    assert!(learned.saved && learned.questions.is_empty(), "{:?}", learned);
    let id = learned.queued.clone().expect("queued");
    let path = learned.path.clone().expect("a path");
    assert_eq!(path, dir.join(".lorefile/proposals").join(format!("{}.json", id)));
    assert!(path.is_file());
    assert_eq!(learned.claims.iter().map(|c| (c.n, c.steps.clone())).collect::<Vec<_>>(), [(1, vec![14]), (2, vec![22])]);
    assert!(learned.say.starts_with("Saved 2 things from the run as one change."), "{}", learned.say);
    // no YAML file changed: only .lorefile/ is new
    let after = snapshot(&dir);
    for (p, bytes) in &before {
        assert_eq!(after.get(p), Some(bytes), "{} changed", p.display());
    }
    assert!(after.keys().filter(|p| !before.contains_key(*p)).all(|p| p.starts_with(".lorefile")), "{:?}", after.keys().collect::<Vec<_>>());
    let p: Json = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(p["status"], "pending");
    assert_eq!(p["via"], "agent via library (shop-assistant)");
    assert_eq!(p["run"]["by"], "Dana", "{}", p["run"]);
    let run = p["run"].to_string();
    assert!(run.contains("Refused: lists over 500 need approval") && run.contains("Draft saved automatically (every 30s)"), "steps 14 and 22 are kept: {}", run);
    assert!(!run.contains("Nothing cites this step"), "step 30 is not: {}", run);
}

#[test]
fn learn_run_refuses_what_the_tool_refuses() {
    let (_s, dir) = newsletter("learn-refuse");
    let space = Space::load(&dir).unwrap();
    let nothing_new = |what: &str| assert_eq!(json_proposals_in(&dir), 0, "{}: something was queued", what);

    // a claim with an op a run may not teach: refused with the tool's reason, the other saves
    let mut metric = Run::new("weekly newsletter, 5 Dec", "2026-11-28").step(22, "observe", "Draft saved automatically (every 30s)");
    metric = metric.claim(json!({ "op": "add_metric", "metric": "opens", "evidence_step": 22 })).answers("Dana", []);
    let r = space.learn_run(&metric).unwrap();
    assert!(!r.saved && r.refused.len() == 1 && r.refused[0].n == 1 && r.refused[0].why.contains("propose_patch"), "{:?}", r);
    nothing_new("an op outside the list");

    // an agent is not who the run was for
    let r = space.learn_run(&weekly_run().answers("Claude", [1])).unwrap();
    assert!(!r.saved && r.questions.iter().any(|q| q.starts_with("Who was this run for")), "{:?}", r);
    nothing_new("an agent as the person");

    // a run day after today, and 21 claims: the whole call is refused
    let future = Run::new("tomorrow's run", "2099-01-01").step(1, "observe", "Orders list loads.").claim(json!({ "op": "set_type_description", "type": "Draft", "text": "A draft.", "evidence_step": 1 })).answers("Dana", []);
    match space.learn_run(&future) {
        Err(Error::Refused { message }) => assert!(message.ends_with("(nothing was saved)"), "{}", message),
        other => panic!("{:?}", other),
    }
    let mut many = Run::new("a long run", "2026-11-28").step(1, "observe", "Orders list loads.");
    for i in 0..21 {
        many = many.claim(json!({ "op": "add_term", "term": format!("word{}", i), "means": "Draft", "description": "A word for a draft.", "evidence_step": 1 }));
    }
    assert!(matches!(space.learn_run(&many.answers("Dana", [])), Err(Error::Refused { .. })));
    nothing_new("a refused call");

    // a name `from_agent` can't take: `propose`'s sentence, word for word
    let bad = "Sam\"; via page";
    let said = match space.propose(&shopper_on_draft(), &Note::new("r").from_agent(bad)) {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other.map(|q| q.id)),
    };
    match space.learn_run(&weekly_run().from_agent(bad).answers("Dana", [1])) {
        Err(Error::Refused { message }) => assert_eq!(message, said),
        other => panic!("{:?}", other),
    }
    nothing_new("a bad agent name");

    // a claim that would leave the space with an error: Invalid, nothing queued
    // (a rule that doesn't parse plans, and the compiled space has E009)
    let broken = Run::new("broken run", "2026-11-28").step(5, "observe", "Sends over 500 wait for the manager").claim(json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Needs a size", "rule": "draft.list_size >>> 5", "severity": "warn", "evidence_step": 5 })).answers("Dana", []);
    match space.learn_run(&broken) {
        Err(Error::Invalid { diagnostics }) => assert!(diagnostics.iter().any(|d| d.level == Level::Error && d.code == "E009"), "{:?}", diagnostics),
        other => panic!("{:?}", other),
    }
    nothing_new("a change with an error");
}

fn shopper_on_draft() -> Change {
    Change::ops([json!({ "op": "add_term", "term": "issue", "means": "Draft", "description": "What the team calls a draft." })])
}

#[test]
fn learn_run_never_shows_or_takes_a_private_definition_unasked() {
    let (_s, dir) = Scratch::copy("learn-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let private_op = json!({ "op": "set_type_description", "type": "Patron", "text": "Who pays for the quiet work." });
    let run_with = |op: &Json| {
        let mut claim = op.clone();
        claim["evidence_step"] = json!(3);
        Run::new("billing, 1 Dec", "2026-12-01").step(3, "observe", "The invoice screen lists who pays").claim(claim).answers("Sam", [])
    };
    let said = match space.propose(&Change::ops([private_op.clone()]), &Note::new("r")) {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other.map(|q| q.id)),
    };
    match space.learn_run(&run_with(&private_op)) {
        Err(Error::Refused { message }) => assert_eq!(message, said, "propose's sentence, word for word"),
        other => panic!("{:?}", other),
    }
    assert_eq!(json_proposals_in(&dir), 0, "nothing queued");
    // a claim on a public entity is queued, and nothing in the answer names a private definition
    let public = space.learn_run(&run_with(&json!({ "op": "set_type_description", "type": "Engagement", "text": "One piece of paid work, billed by the hour." }))).unwrap();
    assert!(public.saved, "{:?}", public);
    let all = serde_json::to_string(&public).unwrap();
    assert!(leaks(&all).is_empty() && !all.contains("school run"), "{:?} in {}", leaks(&all), all);
    // asked with include_private, the private claim is queued
    let owner = space.include_private().learn_run(&run_with(&private_op)).unwrap();
    assert!(owner.saved && owner.queued.is_some(), "{:?}", owner);
}

#[test]
fn learn_run_twice_is_one_proposal_and_a_changed_run_replaces_it() {
    let (_s, dir) = newsletter("learn-twice");
    let space = Space::load(&dir).unwrap();
    let run = weekly_run().answers("Dana", [1]);
    let first = space.learn_run(&run).unwrap();
    let again = space.learn_run(&run).unwrap();
    assert!(first.saved && !again.saved, "{:?}", again);
    assert_eq!(again.queued, first.queued, "the one already waiting");
    assert_eq!(json_proposals_in(&dir), 1);
    let changed = Run::new("weekly newsletter, 5 Dec", "2026-11-28")
        .step(22, "observe", "Draft saved automatically (every 30s)")
        .claim(json!({ "op": "set_type_description", "type": "Draft", "text": "A newsletter being written; it autosaves.", "evidence_step": 22 }))
        .answers("Dana", []);
    let third = space.learn_run(&changed).unwrap();
    assert!(third.saved && third.queued.is_some() && third.queued != first.queued, "{:?}", third);
    assert_eq!(third.replaced, first.queued, "{:?}", third);
}

// ---------------- which packs a build carries (#33) ----------------

fn pack_folders() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(root().join("packs")).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    out.sort();
    out
}

#[test]
fn every_pack_folder_has_a_cargo_feature_and_no_feature_is_left_over() {
    let manifest = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    let features = manifest.split("\n[features]\n").nth(1).expect("Cargo.toml has [features]").split("\n[").next().unwrap();
    let mut packs: Vec<String> = features.lines().filter_map(|l| l.trim().strip_prefix("pack-")).filter_map(|l| l.split_once(" = ").map(|(n, _)| n.trim().to_string())).collect();
    packs.sort();
    assert_eq!(packs, pack_folders(), "each folder in packs/ has its `pack-<name>` feature in Cargo.toml, and each feature its folder");
    assert!(features.lines().any(|l| l.trim().starts_with("choose-packs = ")), "{}", features);
}

#[test]
fn without_choose_packs_every_pack_resolves() {
    // the documented dependency line (`default-features = false`) still carries every pack
    let s = Scratch::new("every-pack");
    for pack in pack_folders() {
        let dir = s.0.join(format!("on-{}", pack));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ontology.yaml"), format!("name: on-{}\nformat: 5\nuses:\n  - pack: {}\n", pack, pack)).unwrap();
        let space = Space::load(&dir).unwrap_or_else(|e| panic!("pack {}: {}", pack, e));
        let errors: Vec<String> = space.validate().errors().map(|d| format!("{} {}", d.code, d.message)).collect();
        assert!(errors.is_empty(), "pack {}: {:?}", pack, errors);
    }
}

// ---------------- accept and dismiss (#31) ----------------

fn git_here() -> bool {
    std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Acme Shop: an Order and a Customer, and the word `purchase` proposed by an agent.
fn shop_with_a_proposal(tag: &str) -> (Scratch, std::path::PathBuf) {
    shop_proposing(tag, json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." }))
}

/// Acme Shop, with this op proposed by an agent.
fn shop_proposing(tag: &str, op: Json) -> (Scratch, std::path::PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("shop");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    fs::write(dir.join("types/customer.yaml"), "entity: Customer\ndescription: Who buys.\nproperties:\n  customer_id: { type: string, key: true, description: The customer's id. }\n").unwrap();
    let space = Space::load(&dir).unwrap();
    space.propose(&Change::ops([op]), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
    (s, dir)
}

fn record(dir: &std::path::Path, id: &str) -> Json {
    serde_json::from_str(&fs::read_to_string(dir.join(".lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap()
}

/// Every file of a space but `.lorefile/` and `.git/`, with its bytes; and each proposal's (id, status).
type FilesAndDecisions = (std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>, Vec<(String, String)>);

/// The space's YAML files and each proposal's status: what a refused decision must leave as it was.
fn decisions_and_yaml(dir: &std::path::Path) -> FilesAndDecisions {
    let mut yaml = snapshot(dir);
    yaml.retain(|p, _| !p.starts_with(".lorefile") && !p.starts_with(".git"));
    let mut status: Vec<(String, String)> = fs::read_dir(dir.join(".lorefile/proposals")).map(|d| d.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| { let j: Json = serde_json::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap(); (text(&j, "id"), text(&j, "status")) }).collect()).unwrap_or_default();
    status.sort();
    (yaml, status)
}

fn text(j: &Json, k: &str) -> String {
    j[k].as_str().unwrap_or("").to_string()
}

#[test]
fn accept_writes_what_was_proposed_and_records_who() {
    let (_s, dir) = shop_with_a_proposal("accept");
    let space = Space::load(&dir).unwrap();
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 1, "{:?}", waiting);
    let w = &waiting[0];
    assert!(w.acceptable && w.blocked.is_none(), "{:?}", w);
    assert_eq!(w.via, "agent via library (shop-assistant)");
    assert_eq!(w.reason, "Support says purchase");
    assert_eq!(w.files.len(), 1);
    assert!(w.files[0].path == "glossary.yaml" && w.files[0].after.contains("purchase") && !w.files[0].held_back, "{:?}", w.files);
    let accepted = space.accept(w, &Decider::person("Sam")).unwrap();
    assert_eq!(accepted.by, "Sam via library");
    assert_eq!(accepted.files, ["glossary.yaml"]);
    assert!(accepted.summary.starts_with("Accepted: "), "{}", accepted.summary);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("purchase"));
    let r = record(&dir, &w.id);
    assert_eq!((text(&r, "status"), text(&r, "accepted_by")), ("accepted".to_string(), "Sam via library".to_string()), "{}", r);
    let activity = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    assert!(activity.lines().any(|l| l.contains("Sam accepted") && l.contains("Sam via library")), "{}", activity);
    assert!(space.is_stale(), "the Space the app holds read the files before the accept");
    assert!(space.proposals().unwrap().is_empty(), "nothing waits now");
}

#[test]
fn accept_commits_once_when_the_space_has_its_own_history() {
    if !git_here() {
        return;
    }
    let (_s, dir) = shop_with_a_proposal("accept-history");
    git(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let before = git(&dir, &["rev-list", "--count", "HEAD"]);
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"]).parse::<u32>().unwrap(), before.parse::<u32>().unwrap() + 1, "exactly one new commit");
    assert_eq!(accepted.commit.as_deref(), Some(git(&dir, &["rev-parse", "--short", "HEAD"]).as_str()));
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "the working tree is clean");
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%cn"]), "agent via library (shop-assistant)|Sam via library", "the agent is the author, the person the committer");
}

#[test]
fn a_space_inside_another_repository_is_written_and_not_committed() {
    if !git_here() {
        return;
    }
    let (s, dir) = shop_with_a_proposal("accept-inside");
    // the app's own repository holds the space's folder: the library never commits into it
    git(&s.0, &["init", "-q"]);
    git(&s.0, &["add", "-A"]);
    git(&s.0, &["commit", "-q", "-m", "the app"]);
    let before = git(&s.0, &["rev-parse", "HEAD"]);
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(accepted.commit, None);
    assert_eq!(git(&s.0, &["rev-parse", "HEAD"]), before, "no new commit");
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("purchase"), "written");
    assert!(record(&dir, &w.id)["snapshot"].is_object(), "the record keeps what Take it back needs");
}

#[test]
fn accept_refuses_and_writes_nothing() {
    let (_s, dir) = shop_with_a_proposal("accept-refuse");
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let before = decisions_and_yaml(&dir);
    let refused = |r: Result<lorefile::Accepted, Error>| match r {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other),
    };
    // a name that is not a person's
    for name in ["Claude", "admin", "the user", "", "my agent", "Sam via page"] {
        let said = refused(space.accept(&w, &Decider::person(name)));
        assert!(said.ends_with("Nothing was changed."), "{:?}: {}", name, said);
        assert_eq!(decisions_and_yaml(&dir), before, "{:?}", name);
    }
    // the space changed since the list, in the proposal's own file: list again
    fs::write(dir.join("glossary.yaml"), "terms:\n  - { term: basket, means: Order, description: What the shop calls an open order. }\n").unwrap();
    let changed = decisions_and_yaml(&dir);
    let said = refused(space.accept(&w, &Decider::person("Sam")));
    assert!(said.contains("Review it again"), "{}", said);
    assert_eq!(decisions_and_yaml(&dir), changed);
    fs::remove_file(dir.join("glossary.yaml")).unwrap();
    // the change would leave an error: Invalid (a link to an entity removed since: E003)
    let (_t, other) = shop_proposing("accept-invalid", json!({ "op": "add_relationship", "type": "Order", "name": "placed_by", "to": "Customer", "cardinality": "many-to-one", "description": "Who placed it." }));
    let space2 = Space::load(&other).unwrap();
    let w2 = space2.proposals().unwrap().remove(0);
    fs::remove_file(other.join("types/customer.yaml")).unwrap();
    let left = decisions_and_yaml(&other);
    match space2.accept(&w2, &Decider::person("Sam")) {
        Err(Error::Invalid { diagnostics }) => assert!(diagnostics.iter().any(|d| d.level == Level::Error && d.code == "E003"), "{:?}", diagnostics),
        other => panic!("{:?}", other),
    }
    assert_eq!(decisions_and_yaml(&other), left);
    // already accepted, set aside, or gone
    space.accept(&w, &Decider::person("Sam")).unwrap();
    let said = refused(space.accept(&w, &Decider::person("Sam")));
    assert!(said.contains("accepted"), "{}", said);
    let (_u, third) = shop_with_a_proposal("accept-aside");
    let s3 = Space::load(&third).unwrap();
    let w3 = s3.proposals().unwrap().remove(0);
    s3.dismiss(&w3, &Decider::person("Sam")).unwrap();
    assert!(refused(s3.accept(&w3, &Decider::person("Sam"))).contains("set aside"));
    fs::remove_file(third.join(".lorefile/proposals").join(format!("{}.json", w3.id))).unwrap();
    assert_eq!(refused(s3.accept(&w3, &Decider::person("Sam"))), format!("There is no proposal {} in this space.", w3.id));
    // a space in an older format: W157's sentence; in a newer one: NewerFormat
    let (_v, old) = shop_with_a_proposal("accept-older");
    let s4 = Space::load(&old).unwrap();
    let w4 = s4.proposals().unwrap().remove(0);
    fs::write(old.join("ontology.yaml"), "name: shop\nformat: 4\n").unwrap();
    let at_four = decisions_and_yaml(&old);
    let said = refused(s4.accept(&w4, &Decider::person("Sam")));
    assert!(said.starts_with("This space is format 4.") && said.contains("will not save to it"), "{}", said);
    assert_eq!(decisions_and_yaml(&old), at_four);
    fs::write(old.join("ontology.yaml"), "name: shop\nformat: 99\n").unwrap();
    assert!(matches!(s4.accept(&w4, &Decider::person("Sam")), Err(Error::NewerFormat { .. })));
}

#[test]
fn a_person_cannot_accept_what_they_were_not_shown() {
    let (_s, dir) = Scratch::copy("accept-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let touch = Change::ops([json!({ "op": "add_term", "term": "sponsor", "means": "Patron", "description": "Who pays for the quiet work." })]);
    owner.propose(&touch, &Note::new("Who pays")).unwrap();
    let listed = space.proposals().unwrap();
    assert_eq!(listed.len(), 1);
    let w = &listed[0];
    assert!(!w.files.is_empty() && w.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{:?}", w.files);
    assert!(!w.acceptable && w.blocked.as_deref().is_some_and(|b| b.contains("private")), "{:?}", w);
    let all = serde_json::to_string(w).unwrap();
    assert!(leaks(&all).is_empty(), "{:?} in {}", leaks(&all), all);
    let before = decisions_and_yaml(&dir);
    match space.accept(w, &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.contains("touches a private definition"), "{}", message),
        other => panic!("{:?}", other),
    }
    assert_eq!(decisions_and_yaml(&dir), before, "nothing written");
    // the same held-back Waiting, given to a Space that shows private: still refused, since the
    // person was shown none of it (review of #45, eng S4)
    match owner.accept(w, &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.contains("was listed without private definitions") && message.contains("List it again through include_private()"), "{}", message),
        other => panic!("{:?}", other),
    }
    assert_eq!(decisions_and_yaml(&dir), before, "nothing written");
    space.dismiss(w, &Decider::person("Sam").reason("not now")).unwrap();
    // through include_private: shown in full, and accepted
    owner.propose(&touch, &Note::new("Who pays")).unwrap();
    let shown = owner.proposals().unwrap().remove(0);
    assert!(shown.acceptable && shown.files.iter().all(|f| !f.held_back) && shown.files.iter().any(|f| f.after.contains("Patron")), "{:?}", shown);
    owner.accept(&shown, &Decider::person("Sam")).unwrap();
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("sponsor"));
}

#[test]
fn dismiss_sets_aside_with_a_reason_and_it_can_no_longer_be_accepted() {
    let (_s, dir) = shop_with_a_proposal("dismiss");
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    space.dismiss(&w, &Decider::person("Sam").app("assistant").reason("we say order")).unwrap();
    let r = record(&dir, &w.id);
    assert_eq!((text(&r, "status"), text(&r, "decided_by"), text(&r, "why")), ("set_aside".to_string(), "Sam via library (assistant)".to_string(), "we say order".to_string()), "{}", r);
    assert!(!dir.join("glossary.yaml").exists(), "no file written");
    assert!(space.proposals().unwrap().is_empty());
    assert!(matches!(space.accept(&w, &Decider::person("Sam")), Err(Error::Refused { .. })));
    assert!(matches!(space.dismiss(&w, &Decider::person("Sam")), Err(Error::Refused { .. })), "decided once");
}

#[test]
fn accepting_a_run_signs_each_thing_with_the_person() {
    let (_s, dir) = newsletter("accept-run");
    let space = Space::load(&dir).unwrap();
    space.learn_run(&weekly_run().answers("Dana", [1])).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert!(w.acceptable, "{:?}", w);
    assert_eq!(w.detail["run"]["by"], json!("Dana"), "{}", w.detail);
    space.accept(&w, &Decider::person("Sam")).unwrap();
    let mut yaml = String::new();
    for (p, bytes) in snapshot(&dir) {
        if p.extension().is_some_and(|x| x == "yaml") && !p.starts_with(".lorefile") {
            yaml.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(yaml.contains("Large lists need approval") && yaml.contains("weekly newsletter, 5 Dec#14"), "{}", yaml);
    assert!(yaml.contains("by: Sam"), "each thing the run taught is signed by the person who accepted it: {}", yaml);
    assert!(!yaml.contains("Refused: lists over 500"), "no step text in a YAML file");
}

#[test]
fn two_accepts_at_once_write_once() {
    let (_s, dir) = shop_with_a_proposal("accept-twice");
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let results: Vec<Result<lorefile::Accepted, Error>> = std::thread::scope(|t| {
        let a = t.spawn(|| space.accept(&w, &Decider::person("Sam")));
        let b = t.spawn(|| space.accept(&w, &Decider::person("Priya")));
        vec![a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{:?}", results);
    assert!(results.iter().any(|r| matches!(r, Err(Error::Refused { .. }))), "{:?}", results);
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().matches("purchase").count(), 1, "written once");
}

#[test]
fn no_secret_in_what_is_listed() {
    let (_s, dir) = private_with_sources("accept-secret");
    let space = Space::load(&dir).unwrap();
    space.propose(&Change::ops([json!({ "op": "set_source_info", "connection": "wh", "owner": "Sam" })]), &Note::new("Sam owns the warehouse")).unwrap();
    for view in [space.clone(), space.include_private()] {
        let w = view.proposals().unwrap().remove(0);
        let all = serde_json::to_string(&w).unwrap();
        assert!(!all.contains("MADEUP-"), "a W130 value in {}", all);
        assert!(w.files.iter().any(|f| f.after.contains("(not shown)")), "{:?}", w.files);
    }
}

/// What a proposal on a private definition must never show a caller who didn't ask for private:
/// the private names, and the words of the fixture's private definitions and of the proposals.
fn private_words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = leaks(text).into_iter().map(str::to_string).collect();
    for w in ["vetted", "never quote", "Checked out before", "patron.yaml", "WHISPERWORD", "GOSSIPWORD", "MURMURWORD"] {
        if text.contains(w) {
            found.push(w.to_string());
        }
    }
    found
}

#[test]
fn a_private_proposal_is_listed_with_none_of_its_words() {
    // review of #45, sec B3: a field description, and a stale proposal's sentence, named private text
    let (_s, dir) = Scratch::copy("held-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    owner.propose(&Change::ops([json!({ "op": "set_property_description", "type": "Engagement", "property": "hourly_secret", "text": "Quoted only to the partner WHISPERWORD." })]), &Note::new("Say who sees the rate GOSSIPWORD")).unwrap();
    owner.propose(&Change::ops([json!({ "op": "set_property_description", "type": "Patron", "property": "vetted", "text": "Checked by the partner MURMURWORD." })]), &Note::new("Sharper wording")).unwrap();
    let held = |listed: &[lorefile::Waiting]| {
        for w in listed {
            let (json, debug) = (serde_json::to_string(w).unwrap(), format!("{:?}", w));
            assert!(private_words(&json).is_empty(), "{:?} in {}", private_words(&json), json);
            assert!(private_words(&debug).is_empty(), "{:?} in {}", private_words(&debug), debug);
            assert!(!w.acceptable, "{:?}", w);
            assert_eq!(w.blocked.as_deref(), Some(format!("{} touches a private definition. Show it to the person through include_private() and accept it there.", w.id).as_str()));
            assert!(w.reason.is_empty() && w.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{:?}", w);
        }
    };
    let listed = space.proposals().unwrap();
    assert_eq!(listed.len(), 2);
    held(&listed);
    // the owner sees both in full
    let shown = owner.proposals().unwrap();
    assert!(shown.iter().all(|w| w.acceptable), "{:?}", shown);
    assert!(serde_json::to_string(&shown).unwrap().contains("WHISPERWORD"));
    // stale: the private field is gone since, so the second can't be made again, and the sentence
    // that says so names it; a caller who may not see private still reads only the private sentence
    let patron = fs::read_to_string(dir.join("types/patron.yaml")).unwrap();
    fs::write(dir.join("types/patron.yaml"), patron.lines().filter(|l| !l.contains("vetted")).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    let stale = owner.proposals().unwrap().into_iter().find(|w| w.blocked.as_deref().is_some_and(|b| b.contains("vetted"))).unwrap_or_else(|| panic!("{:?}", owner.proposals().unwrap()));
    assert!(!stale.acceptable);
    let listed = space.proposals().unwrap();
    assert_eq!(listed.len(), 2);
    held(&listed);
    // and it can still be set aside from there
    space.dismiss(&listed[0], &Decider::person("Sam")).unwrap();
}

/// Which history backend this build runs: the git program runs a folder's hooks, the built-in
/// (`git-builtin`, #54) none.
fn shell_history() -> bool {
    history_backend() == "shell"
}

/// Which history backend the library runs in this test build (#54): the built-in with the
/// `git-builtin` feature, unless the test-only `test-history` build was told `LOREFILE_HISTORY=shell`.
fn history_backend() -> &'static str {
    let shell = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell");
    if cfg!(feature = "git-builtin") && !shell { "builtin" } else { "shell" }
}


/// What the docs of `Space::accept` say (review of #45, sec S4): an accept that commits runs the
/// folder's git hooks; listing, and the rest of the library's reads, run none. The git program's
/// history only: the built-in runs no hook (its twin below).
#[cfg(unix)]
#[test]
fn an_accept_runs_the_folders_git_hooks_and_listing_runs_none() {
    use std::os::unix::fs::PermissionsExt;
    if !git_here() || !shell_history() {
        return;
    }
    let (s, dir) = shop_with_a_proposal("accept-hooks");
    git(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let marker = s.0.join("hook-ran");
    let hook = dir.join(".git/hooks/post-commit");
    fs::write(&hook, format!("#!/bin/sh\necho ran > '{}'\n", marker.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let _ = (space.is_stale(), space.summary(&SummaryAsk::default()), space.validate());
    assert!(!marker.exists(), "listing and reading run no git hook");
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert!(accepted.commit.is_some(), "{:?}", accepted);
    assert!(marker.exists(), "an accept that commits runs the folder's hooks, as the docs say");
}

/// The built-in's twin (#54, decision 4): an accept that commits runs none of the folder's hooks,
/// and a hook that would refuse the commit refuses nothing.
#[cfg(all(unix, feature = "git-builtin"))]
#[test]
fn with_the_built_in_an_accept_runs_no_hook() {
    use std::os::unix::fs::PermissionsExt;
    if shell_history() {
        return;
    }
    let (s, dir) = shop_with_a_proposal("accept-no-hooks");
    // the folder's own history, started with no git program
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    let repo = git2::Repository::init(&dir).unwrap();
    let mut index = repo.index().unwrap();
    index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let me = git2::Signature::now("Test", "test@example.invalid").unwrap();
    repo.commit(Some("HEAD"), &me, &me, "first", &tree, &[]).unwrap();
    let marker = s.0.join("hook-ran");
    for name in ["pre-commit", "post-commit", "commit-msg", "reference-transaction", "post-index-change"] {
        let hook = dir.join(".git/hooks").join(name);
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, format!("#!/bin/sh\necho {} >> '{}'\nexit 1\n", name, marker.display())).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert!(accepted.commit.is_some() && accepted.commit_error.is_none(), "{:?}", accepted);
    assert!(!marker.exists(), "the built-in ran a hook: {}", fs::read_to_string(&marker).unwrap_or_default());
}

/// The re-check of 0.4.2 (R5): when git refuses the commit (a `pre-commit` hook says no), the
/// accept is written and staged, and its answer says git didn't commit it, as the page's does.
/// The git program's history only: the built-in runs no hook (its twin above).
#[cfg(unix)]
#[test]
fn an_accept_says_when_git_refused_the_commit() {
    use std::os::unix::fs::PermissionsExt;
    if !git_here() || !shell_history() {
        return;
    }
    let (s, dir) = shop_with_a_proposal("accept-refused");
    git(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let marker = s.0.join("hook-said-no");
    let hook = dir.join(".git/hooks/pre-commit");
    fs::write(&hook, format!("#!/bin/sh\necho no > '{}'\necho 'not on a Friday' >&2\nexit 1\n", marker.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert!(marker.exists(), "the hook ran");
    assert!(accepted.commit.is_none(), "{:?}", accepted);
    let why = accepted.commit_error.clone().unwrap_or_else(|| panic!("no commit_error: {:?}", accepted));
    assert!(why.contains("not on a Friday"), "{}", why);
    assert!(accepted.notes.iter().any(|n| n.starts_with("saved, but git did not commit it: ") && n.contains("not on a Friday")), "{:?}", accepted.notes);
    assert!(!accepted.files.is_empty(), "{:?}", accepted);
    assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"]), "1", "nothing was committed");
    // and an accept git commits has no commit_error
    fs::remove_file(&hook).unwrap();
    let (_s2, dir2) = shop_with_a_proposal("accept-committed");
    git(&dir2, &["init", "-q"]);
    fs::write(dir2.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir2, &["add", "-A"]);
    git(&dir2, &["commit", "-q", "-m", "first"]);
    let space2 = Space::load(&dir2).unwrap();
    let w2 = space2.proposals().unwrap().remove(0);
    let done = space2.accept(&w2, &Decider::person("Sam")).unwrap();
    assert!(done.commit.is_some() && done.commit_error.is_none(), "{:?}", done);
}

/// What an unknown-name answer ends with, in a space that keeps private definitions (#36).
const MAYBE_PRIVATE: &str = "If it may be private, ask with include_private: true on a local connection.";

/// Sam's space for the twin test (#36): A has the private entity Client and the private action
/// bill_client, B has neither; both keep the private word "school run", so both keep private
/// definitions.
fn twin(s: &Scratch, name: &str, with_private: bool) -> std::path::PathBuf {
    let dir = s.0.join(name);
    let mut files: Vec<(&str, &str)> = vec![
        ("ontology.yaml", "name: sam\nversion: 0.1.0\nformat: 5\ndescription: A consultant's space.\n"),
        ("types/engagement.yaml", "entity: Engagement\ndescription: A piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: The engagement. }\ninstances:\n  - { engagement_id: E-1 }\n"),
        ("actions/log_hours.yaml", "action: log_hours\ndescription: Log hours on an engagement.\ninputs:\n  engagement: Engagement\n"),
        ("private/glossary.yaml", "terms:\n  - { term: school run, means: Engagement, description: The afternoon pick-up. }\n"),
    ];
    if with_private {
        files.push(("private/types/client.yaml", "entity: Client\ndescription: Who pays.\nproperties:\n  client_id: { type: string, key: true, description: The client. }\ninstances:\n  - { client_id: C-1 }\n"));
        files.push(("private/actions/bill_client.yaml", "action: bill_client\ndescription: Bill a client.\ninputs:\n  client: Client\n"));
    }
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    dir
}

#[test]
fn the_library_gives_a_private_name_the_unknown_answer() {
    let s = Scratch::new("twin");
    let (a, b) = (Space::load(twin(&s, "a", true)).unwrap(), Space::load(twin(&s, "b", false)).unwrap());
    let refused = |r: Result<(), Error>| match r {
        Err(Error::Refused { message }) => message,
        Err(other) => panic!("{:?}", other),
        Ok(()) => panic!("answered"),
    };
    let inputs = Inputs::new().set("client", "C-1");
    let (x, y) = (refused(a.check("bill_client", &inputs).map(|_| ())), refused(b.check("bill_client", &inputs).map(|_| ())));
    assert_eq!(x, y);
    assert_eq!(x, format!("unknown action `bill_client`. Known actions: log_hours. {}", MAYBE_PRIVATE));
    let (x, y) = (refused(a.where_is("Client").map(|_| ())), refused(b.where_is("Client").map(|_| ())));
    assert_eq!(x, y);
    assert!(x.ends_with(MAYBE_PRIVATE) && !x.contains("is private here"), "{}", x);
    // asked with include_private(), A answers
    assert!(a.include_private().check("bill_client", &inputs).is_ok());
    assert_eq!(a.include_private().where_is("Client").unwrap().entity, "Client");
}

// ---------------- an import or a bundle, accepted whole (#58) ----------------

/// Acme Shop in two areas: Order and Customer in Sales, nothing yet in Delivery.
fn two_area_shop(tag: &str) -> (Scratch, std::path::PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("shop");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\nareas:\n  - name: Sales\n    description: Selling.\n  - name: Delivery\n    description: Getting it there.\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\narea: Sales\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    fs::write(dir.join("types/customer.yaml"), "entity: Customer\ndescription: Who buys.\narea: Sales\nproperties:\n  customer_id: { type: string, key: true, description: The customer's id. }\n").unwrap();
    (s, dir)
}

/// Three new entities from the warehouse sheet: two in Delivery, one in Sales.
fn warehouse_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("types/carrier.yaml", "entity: Carrier\ndescription: Who moves the parcels.\narea: Delivery\nproperties:\n  carrier_id: { type: string, key: true, description: The carrier's id. }\n"),
        ("types/invoice.yaml", "entity: Invoice\ndescription: What the customer pays.\narea: Sales\nproperties:\n  invoice_id: { type: string, key: true, description: The invoice number. }\n"),
        ("types/shipment.yaml", "entity: Shipment\ndescription: One parcel on its way.\narea: Delivery\nproperties:\n  shipment_id: { type: string, key: true, description: The tracking number. }\n"),
    ]
}

/// One bundle, proposed through an in-app MCP session (`propose_bundle`): its id.
fn bundle(dir: &std::path::Path, files: &[(&str, &str)], private: bool) -> String {
    let options = if private { McpOptions::new().allow_private() } else { McpOptions::new() };
    let mut s = McpSession::open(dir, &options).unwrap();
    let mut args = json!({ "files": files.iter().map(|(p, c)| json!({ "path": p, "content": c })).collect::<Vec<_>>(), "reason": "From the warehouse sheet." });
    if private {
        args["include_private"] = json!(true);
    }
    let (error, text) = session_tool(&mut s, "propose_bundle", args);
    assert!(!error, "{:?}", text);
    let j: Json = serde_json::from_str(&text[0]).unwrap();
    j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn a_bundle_is_accepted_whole_without_history() {
    let (_s, dir) = two_area_shop("bundle-whole");
    let files = warehouse_files();
    let id = bundle(&dir, &files, false);
    let space = Space::load(&dir).unwrap();
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 1);
    let w = &waiting[0];
    assert_eq!(w.id, id);
    assert!(w.acceptable && w.blocked.is_none(), "a bundle is accepted here now: {:?}", w.blocked);
    let areas: Vec<(String, usize)> = w.areas.clone().unwrap().into_iter().map(|a| (a.name, a.definitions)).collect();
    assert_eq!(areas.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Delivery", "Sales"], "most new entities first: {:?}", areas);
    // no sub-areas here, so the areas add up to the total (with sub-areas they may add up to more)
    assert_eq!(w.definitions, Some(areas.iter().map(|(_, n)| n).sum()), "{:?} {:?}", w.definitions, areas);
    assert!(areas[0].1 > areas[1].1, "{:?}", areas);
    let before = git_free_files(&dir);
    let done = space.accept(w, &Decider::person("Sam").app("assistant")).unwrap();
    assert_eq!(done.by, "Sam via library (assistant)");
    assert_eq!(done.commit, None, "no history here, so no commit");
    assert_eq!(sorted(done.files.clone()), files.iter().map(|(f, _)| f.to_string()).collect::<Vec<_>>());
    for (f, text) in &files {
        assert_eq!(&fs::read_to_string(dir.join(f)).unwrap(), text, "{} as proposed", f);
    }
    // the save gate grades what it writes, in the same write: the three entities, accepted by Sam
    let trust = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    assert_eq!(trust.matches("grade: accepted, by: \"Sam via library (assistant)\"").count(), 3, "{}", trust);
    let mut after = git_free_files(&dir);
    for (f, _) in &files {
        after.remove(std::path::Path::new(f));
    }
    after.remove(std::path::Path::new("trust.yaml"));
    assert_eq!(after, before, "the three files, their grades, and nothing else");
    let r = record(&dir, &id);
    assert_eq!((text(&r, "status"), text(&r, "accepted_by")), ("accepted".to_string(), "Sam via library (assistant)".to_string()), "{}", r);
    assert!(r["snapshot"]["files"].as_array().is_some_and(|f| f.len() == 3), "the record keeps what Take it back needs: {}", r);
    let activity = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    assert_eq!(activity.lines().filter(|l| l.contains("Sam accepted")).count(), 1, "{}", activity);
    assert!(space.proposals().unwrap().is_empty());
    assert!(Space::load(&dir).unwrap().validate().ok());
}

/// The space's files but `.lorefile/` and `.git/`.
fn git_free_files(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut all = snapshot(dir);
    all.retain(|p, _| !p.starts_with(".lorefile") && !p.starts_with(".git"));
    all
}

#[test]
fn a_bundle_accepted_in_a_space_with_history_is_one_commit() {
    if !git_here() {
        return;
    }
    let (_s, dir) = two_area_shop("bundle-history");
    git(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    bundle(&dir, &warehouse_files(), false);
    let before: u32 = git(&dir, &["rev-list", "--count", "HEAD"]).parse().unwrap();
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let done = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"]).parse::<u32>().unwrap(), before + 1, "one commit for the whole bundle");
    assert_eq!(done.commit.as_deref(), Some(git(&dir, &["rev-parse", "--short", "HEAD"]).as_str()));
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert_eq!(git(&dir, &["show", "--name-only", "--format=", "HEAD"]).lines().collect::<Vec<_>>(), ["trust.yaml", "types/carrier.yaml", "types/invoice.yaml", "types/shipment.yaml"], "the three files and their grades in it");
}

#[test]
fn a_stale_bundle_is_refused_with_the_stale_sentence_and_lists_no_areas() {
    let (_s, dir) = two_area_shop("bundle-stale");
    let customer = "entity: Customer\ndescription: Who buys, once or many times.\narea: Sales\nproperties:\n  customer_id: { type: string, key: true, description: The customer's id. }\n";
    bundle(&dir, &[("types/customer.yaml", customer), warehouse_files()[0]], false);
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert!(w.acceptable && w.areas.is_some(), "{:?}", w);
    // someone changes the customer file after the listing
    fs::write(dir.join("types/customer.yaml"), "entity: Customer\ndescription: Who pays.\narea: Sales\nproperties:\n  customer_id: { type: string, key: true, description: The customer's id. }\n").unwrap();
    let before = decisions_and_yaml(&dir);
    let said = match space.accept(&w, &Decider::person("Sam")) {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other.map(|a| a.summary)),
    };
    assert!(said.starts_with("types/customer.yaml changed since this was proposed"), "{}", said);
    assert_eq!(decisions_and_yaml(&dir), before, "nothing written");
    let again = space.proposals().unwrap().remove(0);
    assert!(!again.acceptable && again.areas.is_none() && again.definitions.is_none(), "{:?}", again);
    assert_eq!(again.blocked.as_deref(), Some(said.as_str()), "the listing says the same sentence");
}

/// 0.4.4 review (sec 6): a bundle edited on disk to write where the accept never writes (outside
/// the folder, Lorefile's own trust.yaml or people.yaml) is listed as not acceptable, with the
/// accept's reason, before anyone presses Accept; the file outside the folder is never read to be
/// shown; and the accept refuses it with the same reason and writes nothing.
#[test]
fn a_bundle_that_writes_where_the_accept_never_writes_is_listed_as_not_acceptable() {
    let outside = "entity: Elsewhere\ndescription: A file next to the space, not in it.\n";
    for (forged, why) in [
        ("../escape.yaml", "file path may not contain `..`"),
        ("trust.yaml", "trust.yaml is written by Lorefile"),
        ("people.yaml", "people.yaml is written by Lorefile"),
    ] {
        let (s, dir) = two_area_shop("bundle-forged");
        fs::write(s.0.join("escape.yaml"), outside).unwrap();
        let id = bundle(&dir, &warehouse_files(), false);
        let stored = dir.join(".lorefile/proposals").join(format!("{}.json", id));
        let mut p: Json = serde_json::from_str(&fs::read_to_string(&stored).unwrap()).unwrap();
        for f in p["files"].as_array_mut().unwrap() {
            if f["file"] == "types/invoice.yaml" {
                f["file"] = json!(forged);
                // what that path holds today, so the proposal is not stale and only the path is wrong
                f["before"] = json!(if forged.starts_with("..") { outside } else { "" });
            }
        }
        if p["file"] == "types/invoice.yaml" {
            p["file"] = json!(forged);
        }
        fs::write(&stored, serde_json::to_string_pretty(&p).unwrap()).unwrap();
        let space = Space::load(&dir).unwrap();
        let w = space.proposals().unwrap().remove(0);
        let blocked = w.blocked.clone().unwrap_or_default();
        assert!(!w.acceptable && blocked.starts_with(&format!("`{}`: ", forged)) && blocked.contains(why), "{}: {:?}", forged, w.blocked);
        assert!(w.areas.is_none() && w.definitions.is_none(), "{:?}", w);
        let shown = w.files.iter().find(|f| f.path == forged).unwrap_or_else(|| panic!("{:?}", w.files));
        if forged.starts_with("..") {
            assert!(shown.held_back && shown.before.is_empty(), "{:?}", shown);
            assert!(!serde_json::to_string(&w.files).unwrap().contains("next to the space"), "never read to be shown");
        }
        let before = (git_free_files(&dir), fs::read_to_string(s.0.join("escape.yaml")).unwrap());
        match space.accept(&w, &Decider::person("Sam")) {
            Err(Error::Refused { message }) => assert!(message.contains(why), "{}: {}", forged, message),
            other => panic!("{}: {:?}", forged, other.map(|a| a.summary)),
        }
        assert_eq!((git_free_files(&dir), fs::read_to_string(s.0.join("escape.yaml")).unwrap()), before, "nothing written");
    }
}

#[test]
fn a_bundle_that_touches_a_private_definition_is_accepted_only_through_include_private() {
    let (_s, dir) = Scratch::copy("bundle-private", "tests/fixtures/private", "consultant");
    let sponsor = "entity: Sponsor\ndescription: Who backs a patron's work.\narea: Work\nproperties:\n  sponsor_id: { type: string, key: true, description: The id. }\nrelationships:\n  backs: { to: Patron, cardinality: many-to-one, description: The patron it backs. }\n";
    bundle(&dir, &[("types/sponsor.yaml", sponsor)], true);
    let space = Space::load(&dir).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert!(!w.acceptable && w.areas.is_none() && w.definitions.is_none(), "{:?}", w);
    assert!(leaks(&serde_json::to_string(&w).unwrap()).is_empty());
    let before = decisions_and_yaml(&dir);
    match space.accept(&w, &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.contains("touches a private definition"), "{}", message),
        other => panic!("{:?}", other.map(|a| a.summary)),
    }
    assert_eq!(decisions_and_yaml(&dir), before, "nothing written");
    let owner = space.include_private();
    let shown = owner.proposals().unwrap().remove(0);
    assert!(shown.acceptable && shown.areas.as_ref().is_some_and(|a| a.iter().any(|x| x.name == "Work")), "{:?}", shown);
    owner.accept(&shown, &Decider::person("Sam")).unwrap();
    assert_eq!(fs::read_to_string(dir.join("types/sponsor.yaml")).unwrap(), sponsor);
}

#[test]
fn a_proposal_of_many_files_is_accepted() {
    // 25 entities and one sharper description each, in one propose: large by its file count (the
    // page reviews it summary first), and accepted whole here
    let s = Scratch::new("many-files");
    let dir = s.0.join("shop");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    let names: Vec<String> = ('A'..='Y').map(|c| format!("Bin{}", c)).collect();
    for n in &names {
        fs::write(dir.join(format!("types/{}.yaml", n.to_lowercase())), format!("entity: {}\ndescription: A shelf.\nproperties:\n  bin_id: {{ type: string, key: true, description: The bin. }}\n", n)).unwrap();
    }
    let space = Space::load(&dir).unwrap();
    let ops = names.iter().map(|n| json!({ "op": "set_type_description", "type": n, "text": format!("Shelf {} in the back room.", &n[3..]) }));
    space.propose(&Change::ops(ops), &Note::new("Where each bin is").from_agent("shop-assistant")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert_eq!(w.files.len(), 25);
    assert!(w.acceptable && w.blocked.is_none(), "{:?}", w.blocked);
    assert!(w.areas.is_none() && w.definitions.is_none(), "a plain proposal has no areas: {:?}", w.areas);
    let done = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(done.files.len(), 25);
    assert!(fs::read_to_string(dir.join("types/biny.yaml")).unwrap().contains("Shelf Y in the back room."));
}

// ---------------- the Markdown view without the program (#59) ----------------

use lorefile::{Import, MarkdownOptions};

/// Acme Shop as notes: Order and Customer in Sales, Shipment in Delivery, a word and an action;
/// and where its notes go.
fn notes_shop(tag: &str) -> (Scratch, std::path::PathBuf, std::path::PathBuf) {
    let (s, dir) = two_area_shop(tag);
    fs::write(dir.join("types/shipment.yaml"), "entity: Shipment\ndescription: One parcel on its way.\narea: Delivery\nproperties:\n  shipment_id: { type: string, key: true, description: The tracking number. }\n").unwrap();
    fs::write(dir.join("glossary.yaml"), "terms:\n  - term: purchase\n    means: Order\n    description: What Support calls an order.\n").unwrap();
    fs::create_dir_all(dir.join("actions")).unwrap();
    fs::write(dir.join("actions/cancel_order.yaml"), "action: cancel_order\ndescription: Cancel an order before it ships.\ninputs:\n  order: Order\n").unwrap();
    let vault = s.0.join("vault").join("Lore");
    (s, dir, vault)
}

fn edit_note(path: &std::path::Path, from: &str, to: &str) {
    let t = fs::read_to_string(path).unwrap();
    assert!(t.contains(from), "{:?} not in {}:\n{}", from, path.display(), t);
    fs::write(path, t.replacen(from, to, 1)).unwrap();
}

fn paths(v: &[std::path::PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = v.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
    out.sort();
    out
}

fn refused<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other),
    }
}

#[test]
fn export_writes_notes_and_an_edit_comes_back_as_one_proposal_accepted_whole() {
    let (_s, dir, vault) = notes_shop("md-roundtrip");
    let space = Space::load(&dir).unwrap();
    let before = git_free_files(&dir);
    let done = space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    assert_eq!(paths(&done.written), ["actions/cancel_order (action).md", "entities/Customer.md", "entities/Order.md", "entities/Shipment.md", "shop (lorefile).md", "words/purchase (word).md"]);
    assert!(done.written.iter().all(|p| p.is_relative()), "paths inside the notes folder: {:?}", done.written);
    assert_eq!((done.unchanged, done.kept.len(), done.left_out, done.skipped.len()), (0, 0, 0, 0));
    assert_eq!(git_free_files(&dir), before, "an export writes nothing in the space");
    assert!(!dir.join(".lorefile").exists(), "nor under .lorefile/");
    // the notes as data are the files the export wrote
    let notes = space.markdown_notes(&MarkdownOptions::new()).unwrap();
    assert_eq!(paths(&notes.iter().map(|n| n.path.clone()).collect::<Vec<_>>()), paths(&done.written));
    for n in &notes {
        assert_eq!(fs::read_to_string(vault.join(&n.path)).unwrap(), n.text, "{}", n.path.display());
    }
    // Sam edits one note in the notes app
    edit_note(&vault.join("entities/Order.md"), "One checkout.", "One checkout, paid or not.");
    let queued = space.import_markdown(&vault, &Import::by("Sam").app("assistant")).unwrap();
    assert_eq!(queued.changes, ["described Order"]);
    assert!(queued.not_read.is_empty(), "{:?}", queued.not_read);
    assert_eq!(queued.files, ["types/order.yaml"]);
    assert_eq!(queued.summary, "Import from notes: 1 description");
    assert!(queued.path.is_file());
    let r = record(&dir, &queued.id);
    assert_eq!((text(&r, "kind"), text(&r, "via"), text(&r, "status")), ("import".to_string(), "Sam via library (assistant)".to_string(), "pending".to_string()), "{}", r);
    assert_eq!(text(&r, "reason"), "Imported from notes (Lore): described Order", "the folder by its own name, never its path");
    assert_eq!(git_free_files(&dir), before, "an import writes nothing in the space but its proposal");
    // export again: the edited note is kept as Sam left it, the rest unchanged
    let again = space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    assert!(again.written.is_empty(), "{:?}", again.written);
    assert_eq!(paths(&again.kept), ["entities/Order.md"]);
    assert_eq!(again.unchanged, done.written.len() - 1);
    // the same import twice: the same proposal, nothing new
    let twice = space.import_markdown(&vault, &Import::by("Sam")).unwrap();
    assert_eq!(twice.id, queued.id);
    assert!(twice.note.contains("nothing new was queued"), "{}", twice.note);
    assert_eq!(json_proposals_in(&dir), 1);
    // listed in the app, and accepted whole
    let w = space.proposals().unwrap().remove(0);
    assert_eq!(w.id, queued.id);
    assert!(w.acceptable, "{:?}", w.blocked);
    assert_eq!(w.definitions, Some(1));
    assert_eq!(w.areas.clone().unwrap().into_iter().map(|a| (a.name, a.definitions)).collect::<Vec<_>>(), [("Sales".to_string(), 1)]);
    space.accept(&w, &Decider::person("Sam").app("assistant")).unwrap();
    assert!(fs::read_to_string(dir.join("types/order.yaml")).unwrap().contains("One checkout, paid or not."));
    // the notes match the space now: the edited note is written again, and nothing is left to propose
    let after = space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    assert!(after.kept.is_empty(), "{:?}", after.kept);
    assert_eq!(refused(space.import_markdown(&vault, &Import::by("Sam"))), "Nothing to propose: the space already has everything these notes say.");
}

#[test]
fn the_notes_leave_private_definitions_out_unless_asked() {
    let (s, dir) = Scratch::copy("md-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let vault = s.0.join("vault");
    let done = space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    assert!(done.left_out >= 3, "Patron, bill_quietly and the private word at least: {}", done.left_out);
    let all: String = done.written.iter().map(|p| fs::read_to_string(vault.join(p)).unwrap()).collect();
    assert!(leaks(&all).is_empty(), "{:?}", leaks(&all));
    assert!(!all.contains("school run"), "a word under private/ gets no note");
    assert!(!vault.join("entities/Patron.md").exists());
    assert!(all.contains("(private)"), "a private name in another note's text reads (private)");
    let notes = space.markdown_notes(&MarkdownOptions::new()).unwrap();
    assert_eq!(notes.len(), done.written.len());
    assert!(notes.iter().all(|n| leaks(&n.text).is_empty()));
    // through include_private(): every one written, marked private
    let vault2 = s.0.join("vault2");
    let shown = space.include_private().export_markdown(&vault2, &MarkdownOptions::new()).unwrap();
    assert_eq!(shown.left_out, 0);
    assert_eq!(shown.written.len(), done.written.len() + done.left_out);
    let patron = fs::read_to_string(vault2.join("entities/Patron.md")).unwrap();
    assert!(patron.contains("\n  private: true\n"), "{}", patron);
}

#[test]
fn the_markdown_view_never_writes_into_a_folder_a_notes_source_reads() {
    // #70 and #59 together: a folder a `kind: markdown` source reads its rows from is refused by
    // the library as by the program, in the same words, whether the export would go into it, under
    // it or above it; another folder outside the space is written as before
    let (s, dir, vault) = notes_shop("md-source-folder");
    let clients = vault.join("Clients");
    fs::create_dir_all(&clients).unwrap();
    fs::write(clients.join("Acme.md"), "---\nclient: acme-shop\n---\n").unwrap();
    let real = fs::canonicalize(&clients).unwrap();
    fs::create_dir_all(dir.join("sources")).unwrap();
    fs::write(dir.join("sources/client_notes.yaml"), format!("connection: client_notes\nkind: markdown\npath: '{}'\n", real.display())).unwrap();
    let space = Space::load(&dir).unwrap();
    let want = format!("{} is where source `client_notes` reads its notes from: that folder is a source of this space, and an export there would write over its rows. Write the notes somewhere else", real.display());
    for at in [clients.clone(), clients.join("Lore"), vault.clone()] {
        assert_eq!(refused(space.export_markdown(&at, &MarkdownOptions::new())), want, "{}", at.display());
    }
    assert_eq!(fs::read_dir(&clients).unwrap().count(), 1, "nothing was written into the notes");
    assert!(!clients.join("Lore").exists());
    let elsewhere = s.0.join("elsewhere");
    assert!(!space.export_markdown(&elsewhere, &MarkdownOptions::new()).unwrap().written.is_empty());
}

#[test]
fn the_markdown_view_refuses_what_the_program_refuses() {
    let (s, dir, vault) = notes_shop("md-refuse");
    let space = Space::load(&dir).unwrap();
    // into the space's own folder, or onto a file
    let inside = refused(space.export_markdown(dir.join("notes"), &MarkdownOptions::new()));
    assert!(inside.starts_with("write the notes outside the space's folder (") && inside.ends_with("a notes folder is yours, and Share pushes the space's"), "{}", inside);
    assert!(!dir.join("notes").exists());
    fs::write(s.0.join("a-file.md"), "mine\n").unwrap();
    assert!(refused(space.export_markdown(s.0.join("a-file.md"), &MarkdownOptions::new())).ends_with("is a file; the notes go in a folder"));
    assert_eq!(fs::read_to_string(s.0.join("a-file.md")).unwrap(), "mine\n");
    // not a folder of notes
    let nowhere = s.0.join("nowhere");
    assert_eq!(refused(space.import_markdown(&nowhere, &Import::by("Sam"))), format!("{} is not a folder of notes", nowhere.display()));
    space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    // an import is a person's edits: never an agent's or a stand-in's
    for name in ["Claude", "the user", "admin", "", "Sam via page"] {
        let said = refused(space.import_markdown(&vault, &Import::by(name)));
        assert!(said.contains("reads as an agent's name or a stand-in") && said.ends_with("Nothing was queued."), "{:?}: {}", name, said);
    }
    // unedited: nothing to propose
    assert_eq!(refused(space.import_markdown(&vault, &Import::by("Sam"))), "Nothing to propose: the space already has everything these notes say.");
    // an edit a note can't make: not read, and said why
    edit_note(&vault.join("entities/Order.md"), "## Fields", "## Fields\n\n- **placed_at** (date): When it was placed.");
    let said = refused(space.import_markdown(&vault, &Import::by("Sam")));
    assert!(said.starts_with("Nothing to propose: none of the edits in these notes could be read.\n  not read: entities/Order.md: "), "{}", said);
    // 101 changes: one import takes at most 100
    let words: String = (0..101).map(|n| format!("\n- tag{}", n)).collect();
    edit_note(&vault.join("entities/Customer.md"), "## Also called\n\n_None yet._", &format!("## Also called\n{}", words));
    assert_eq!(refused(space.import_markdown(&vault, &Import::by("Sam"))), "these notes carry 101 changes; one import takes at most 100. Import one sub-folder at a time. Nothing was queued");
    assert_eq!(json_proposals_in(&dir), 0, "nothing was queued");
}

#[test]
fn a_stale_import_is_refused_with_the_stale_sentence() {
    let (_s, dir, vault) = notes_shop("md-stale");
    let space = Space::load(&dir).unwrap();
    space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    edit_note(&vault.join("entities/Order.md"), "One checkout.", "One checkout, paid or not.");
    space.import_markdown(&vault, &Import::by("Sam")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert!(w.acceptable, "{:?}", w.blocked);
    // someone edits the YAML after the listing
    edit_note(&dir.join("types/order.yaml"), "One checkout.", "One basket, checked out.");
    let before = decisions_and_yaml(&dir);
    let said = refused(space.accept(&w, &Decider::person("Sam")));
    assert!(said.starts_with("types/order.yaml changed since this was proposed"), "{}", said);
    assert_eq!(decisions_and_yaml(&dir), before, "nothing written");
    let again = space.proposals().unwrap().remove(0);
    assert!(!again.acceptable && again.areas.is_none() && again.definitions.is_none(), "{:?}", again);
}

#[test]
fn an_import_that_touches_a_private_definition_is_accepted_only_through_include_private() {
    let (s, dir) = Scratch::copy("md-import-private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let vault = s.0.join("vault");
    owner.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    edit_note(&vault.join("entities/Patron.md"), "Someone who pays for the work.", "Someone who pays for the work, vetted first.");
    // read without private, the note is for nothing this view has: the same answer as a name nobody defined
    let said = refused(space.import_markdown(&vault, &Import::by("Sam")));
    assert!(said.starts_with("Nothing to propose: none of the edits in these notes could be read."), "{}", said);
    let queued = owner.import_markdown(&vault, &Import::by("Sam")).unwrap();
    assert_eq!(queued.changes, ["described Patron"]);
    let listed = space.proposals().unwrap().remove(0);
    assert!(!listed.acceptable && listed.areas.is_none(), "{:?}", listed);
    let before = decisions_and_yaml(&dir);
    assert!(refused(space.accept(&listed, &Decider::person("Sam"))).contains("touches a private definition"));
    assert_eq!(decisions_and_yaml(&dir), before);
    let shown = owner.proposals().unwrap().remove(0);
    assert!(shown.acceptable && shown.definitions == Some(1), "{:?}", shown);
    owner.accept(&shown, &Decider::person("Sam")).unwrap();
    assert!(fs::read_to_string(dir.join("types/patron.yaml")).unwrap().contains("vetted first"));
}

/// #58 with #59, on a folder with its own history: the import waits on `imports/<id>` (opening it
/// runs the folder's `reference-transaction` hook, as `lorefile import` does, under the git program;
/// the built-in, #54, runs none), the listing names its two areas, and the accept merges it into
/// `main` as one merge commit, closing the branch.
#[cfg(unix)]
#[test]
fn an_import_waits_on_its_branch_and_the_accept_merges_it_with_the_folders_hooks() {
    use std::os::unix::fs::PermissionsExt;
    if !git_here() {
        return;
    }
    let (s, dir, vault) = notes_shop("md-branch");
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let marker = s.0.join("hook-ran");
    let hook = dir.join(".git/hooks/reference-transaction");
    fs::write(&hook, format!("#!/bin/sh\ncat > /dev/null\necho \"$1\" >> '{}'\n", marker.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let space = Space::load(&dir).unwrap();
    space.export_markdown(&vault, &MarkdownOptions::new()).unwrap();
    assert!(!marker.exists(), "an export runs no git");
    edit_note(&vault.join("entities/Order.md"), "One checkout.", "One checkout, paid or not.");
    edit_note(&vault.join("entities/Shipment.md"), "One parcel on its way.", "One parcel on its way to a customer.");
    let queued = space.import_markdown(&vault, &Import::by("Sam")).unwrap();
    let r = record(&dir, &queued.id);
    assert_eq!(text(&r, "branch"), format!("imports/{}", queued.id), "{}", r);
    assert_eq!(marker.exists(), shell_history(), "opening the import's branch ran the folder's reference-transaction hook under the git program, and none under the built-in");
    assert_eq!(git(&dir, &["rev-list", "--count", "main"]), "1", "main did not move");
    let w = space.proposals().unwrap().remove(0);
    let areas: Vec<(String, usize)> = w.areas.clone().unwrap().into_iter().map(|a| (a.name, a.definitions)).collect();
    assert_eq!(areas, [("Delivery".to_string(), 1), ("Sales".to_string(), 1)]);
    assert_eq!(w.definitions, Some(2));
    let _ = fs::remove_file(&marker);
    let done = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(marker.exists(), shell_history(), "the merge ran the folder's hooks under the git program, and none under the built-in");
    assert_eq!(git(&dir, &["rev-list", "--count", "--first-parent", "main"]), "2", "one commit on main");
    assert_eq!(git(&dir, &["log", "-1", "--format=%P", "main"]).split_whitespace().count(), 2, "a merge commit");
    assert_eq!(done.commit.as_deref(), Some(git(&dir, &["rev-parse", "--short", "main"]).as_str()));
    assert_eq!(git(&dir, &["branch", "--list", &format!("imports/{}", queued.id)]), "", "the branch is closed");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
}

// ---------------- a caller the host verified (#73) ----------------

/// An RFC 3339 time in UTC, to the second: `2026-12-07T14:02:11Z`.
fn utc_second(t: &str) -> bool {
    let b = t.as_bytes();
    t.len() == 20 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && b[13] == b':' && b[16] == b':' && b[19] == b'Z' && t.chars().filter(|c| c.is_ascii_digit()).count() == 14
}

fn report() -> Json {
    json!({ "report_id": "R-1", "status": "final" })
}

#[test]
fn a_verified_caller_answers_as_a_connection_with_its_issuer_and_time() {
    let (_s, dir) = Scratch::copy("verified-check", "tests/fixtures/verdicts/spaces/callers", "callers");
    let space = Space::load(&dir).unwrap();
    let who = Verified::new("reporting-agent", "acme-sign-in").unwrap();
    assert_eq!((who.name(), who.verified_by()), ("reporting-agent", "acme-sign-in"));
    assert!(utc_second(who.verified_at()), "{}", who.verified_at());
    // Debug says who and by whom, never the time
    assert_eq!(format!("{:?}", who), "Verified { name: \"reporting-agent\", verified_by: \"acme-sign-in\" }");
    let check = space.check("send_report", &Inputs::new().set("report", report()).verified(&who)).unwrap();
    assert_eq!(check.verdict, Verdict::Pass, "{:?}", check);
    let c = check.caller.clone().unwrap();
    assert_eq!((c.name.as_str(), c.known_by.as_str(), c.allowed, c.verified_by.as_deref(), c.verified_at.as_deref()), ("reporting-agent", "connection", true, Some("acme-sign-in"), Some(who.verified_at())));
    // serialized: the three fields, then the two
    let j = serde_json::to_value(&check).unwrap();
    assert_eq!(j["caller"], json!({ "name": "reporting-agent", "known_by": "connection", "allowed": true, "verified_by": "acme-sign-in", "verified_at": who.verified_at() }));
    // the agent's own word is never the caller: ignored, with the usual note
    let check = space.check("send_report", &Inputs::new().set("report", report()).caller("marketing-agent").verified(&who)).unwrap();
    assert_eq!((check.verdict, check.caller.as_ref().unwrap().name.as_str()), (Verdict::Pass, "reporting-agent"));
    assert!(check.notes.iter().any(|n| n == "caller \"marketing-agent\" ignored: this connection is reporting-agent"), "{:?}", check.notes);
    // a verified caller the function doesn't list fails, whatever it says
    let other = Verified::new("marketing-agent", "acme-sign-in").unwrap();
    let check = space.check("send_report", &Inputs::new().set("report", report()).caller("reporting-agent").verified(&other)).unwrap();
    assert_eq!((check.verdict, check.caller.as_ref().unwrap().allowed), (Verdict::Fail, false));
    // without it, as before: taken as said, and neither field
    let check = space.check("send_report", &Inputs::new().set("report", report()).caller("reporting-agent")).unwrap();
    let c = check.caller.unwrap();
    assert_eq!((c.known_by.as_str(), c.verified_by, c.verified_at), ("said", None, None));
    assert_eq!(serde_json::to_value(space.check("send_report", &Inputs::new().set("report", report()).caller("reporting-agent")).unwrap()).unwrap()["caller"], json!({ "name": "reporting-agent", "known_by": "said", "allowed": true }));
}

#[test]
fn verified_refuses_a_name_as_refuses_and_an_issuer_that_is_not_a_plain_label() {
    let refused = |name: &str, verified_by: &str| match Verified::new(name, verified_by) {
        Err(Error::Refused { message }) => message,
        other => panic!("{:?}", other),
    };
    assert_eq!(refused("nobody", "acme-sign-in"), "`nobody` means no agent at all; a verified caller is someone your app signed in, by name");
    assert_eq!(refused("  ", "acme-sign-in"), "a verified caller needs a name, like support-agent");
    assert!(refused("ops@acme.example", "acme-sign-in").contains("is an address"));
    assert!(refused(&"a".repeat(61), "acme-sign-in").contains("at most 60 characters"));
    assert!(refused("bot<script>", "acme-sign-in").contains("letters, digits, spaces"));
    let label = "verified_by is 1 to 60 of a-z, 0-9, - _ . (`acme-sign-in`): a plain label for who verified the caller, never a token";
    for bad in ["", "Acme", "acme sign-in", "acme\"x", "acme/sso", &"a".repeat(61)] {
        assert_eq!(refused("support-agent", bad), label, "{:?}", bad);
    }
    for good in ["acme-sign-in", "okta.acme", "sso_2", &"a".repeat(60)] {
        assert!(Verified::new(" support-agent ", good).is_ok_and(|v| v.name() == "support-agent"), "{:?}", good);
    }
}

/// #73, watch-out 2: on a space that keeps something private, a check's answer goes through the
/// last guard; who verified the caller and when are the host's words, and come through as given,
/// even a `verified_by` spelled as a private word.
#[test]
fn the_issuer_and_time_come_through_the_private_guard() {
    let (_s, dir) = Scratch::copy("verified-private", "tests/fixtures/verdicts/spaces/callers", "callers");
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: vault\n    means: Report\n    description: What finance calls a held report.\n").unwrap();
    let space = Space::load(&dir).unwrap();
    assert!(space.validate().ok(), "{:?}", space.validate().diagnostics());
    let who = Verified::new("reporting-agent", "vault").unwrap();
    for s in [space.clone(), space.include_private()] {
        let c = s.check("send_report", &Inputs::new().set("report", report()).verified(&who)).unwrap().caller.unwrap();
        assert_eq!((c.verified_by.as_deref(), c.verified_at.as_deref()), (Some("vault"), Some(who.verified_at())), "include_private: {}", s.includes_private());
    }
}

#[test]
fn a_verified_decider_is_recorded_with_its_issuer() {
    let (_s, dir) = Scratch::copy("verified-decider", "examples/ecommerce", "shop");
    let space = Space::load(&dir).unwrap();
    let term = |t: &str| Change::ops([json!({ "op": "add_term", "term": t, "means": "Customer", "description": "What the shop floor says." })]);
    for t in ["patron", "guest", "regular"] {
        space.propose(&term(t), &Note::new("the shop floor's word").from_agent("shop-assistant")).unwrap();
    }
    let record = |id: &str| -> Json { serde_json::from_str(&fs::read_to_string(dir.join(".lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap() };
    let activity = || fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    let sam = Verified::new("Sam", "acme-sign-in").unwrap();
    let w = space.proposals().unwrap();
    // accepted by a person the host verified
    let done = space.accept(&w[0], &Decider::verified(&sam).app("shop-assistant")).unwrap();
    assert_eq!(done.by, "Sam via library (shop-assistant), verified by acme-sign-in");
    let r = record(&w[0].id);
    assert_eq!((r["accepted_by"].as_str(), r["verified_by"].as_str()), (Some("Sam via library (shop-assistant), verified by acme-sign-in"), Some("acme-sign-in")));
    assert!(activity().lines().any(|l| l.contains("Sam (verified by acme-sign-in) accepted")), "{}", activity());
    // set aside by one, too
    let w = space.proposals().unwrap();
    space.dismiss(&w[0], &Decider::verified(&sam).reason("not ours")).unwrap();
    let r = record(&w[0].id);
    assert_eq!((r["decided_by"].as_str(), r["verified_by"].as_str()), (Some("Sam via library, verified by acme-sign-in"), Some("acme-sign-in")));
    assert!(activity().lines().any(|l| l.contains("Sam (verified by acme-sign-in) set aside")), "{}", activity());
    // a plain person stays allowed (decision 2), and its record has no verified_by
    let w = space.proposals().unwrap();
    let plain = space.accept(&w[0], &Decider::person("Priya")).unwrap();
    assert_eq!(plain.by, "Priya via library");
    assert!(record(&w[0].id).get("verified_by").is_none());
    // a verified name that reads as an agent's is still no person's
    space.propose(&term("member"), &Note::new("the shop floor's word")).unwrap();
    let w = space.proposals().unwrap();
    match space.accept(&w[0], &Decider::verified(&Verified::new("support-agent", "acme-sign-in").unwrap())) {
        Err(Error::Refused { message }) => assert!(message.starts_with("\"support-agent\" reads as an agent's name or a stand-in"), "{}", message),
        other => panic!("{:?}", other),
    }
}

/// The review lists every key that changed, with both values (0.4.10). A caller who didn't ask for what
/// is private gets none of a private definition's: of one the suggestion writes, or of one that changes
/// with a `params:` value it writes.
#[test]
fn a_waiting_change_shows_no_private_value_to_a_caller_who_did_not_ask() {
    let dir = std::env::temp_dir().join(format!("lorefile-private-lines-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
    let pay = "entity: Pay\nprivate: true\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n";
    let manifest = "name: hr\nformat: 5\ndescription: Staff.\nparams:\n  most: 12\n";
    fs::write(dir.join("types/shift.yaml"), "entity: Shift\ndescription: Hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n  hours: { type: number, description: How long. }\n").unwrap();
    fs::write(dir.join("rules.yaml"), "constraints:\n  - { id: HR-001, name: quiet_rule, applies_to: Shift, private: true, severity: block, rule: \"hours * 7 <= {{most}}\", description: Between us. }\n").unwrap();
    for (n, (file, was, now)) in [("types/pay.yaml", pay, pay.replace("What somebody earns.", "The wages nobody sees.")), ("ontology.yaml", manifest, manifest.replace("12", "13").replace("Staff.", "All staff."))].into_iter().enumerate() {
        fs::write(dir.join(file), was).unwrap();
        let p = json!({ "id": format!("p-{}", n), "file": file, "content": now, "before": was, "created_at": "2026-12-10T00:00:00Z", "status": "pending", "ok": true, "via": "agent via MCP" });
        fs::write(dir.join(format!(".lorefile/proposals/p-{}.json", n)), p.to_string()).unwrap();
    }
    let space = Space::load(&dir).unwrap();
    let all = |s: &Space| s.proposals().unwrap().iter().map(|w| w.detail.to_string()).collect::<String>();
    let (theirs, owners) = (all(&space), all(&space.include_private()));
    for (text, public) in [("The wages nobody sees.", false), ("hours * 7 <= 13", false), ("hours * 7 <= 12", false), ("quiet_rule", false), ("All staff.", true)] {
        assert!(owners.contains(text), "{} is not in {}", text, owners);
        assert_eq!(theirs.contains(text), public, "{} in {}", text, theirs);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A `Space`, the proposals it lists and a decider cross threads and are shared between them: the
/// Python package (0.4.25) lets go of Python's lock while Lorefile works, so another Python thread
/// may use the same space at once.
#[test]
fn a_space_and_what_it_lists_are_send_and_sync() {
    fn shared<T: Send + Sync + 'static>() {}
    shared::<Space>();
    shared::<lorefile::Waiting>();
    shared::<Decider>();
    shared::<Inputs>();
    shared::<Error>();
}

/// `Space::tool` (0.4.25, experimental) answers MCP's read tools as an agent gets them, and refuses
/// every tool that writes: a proposal goes through `Space::propose`, never around it.
#[test]
fn tool_answers_the_read_tools_and_refuses_the_ones_that_write() {
    let space = Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce")).unwrap();
    let order = space.tool("describe", json!({ "name": "Order" })).unwrap();
    assert_eq!(order["name"], "Order", "{}", order);
    let hits = space.tool("search", json!({ "query": "refund" })).unwrap();
    assert!(hits.to_string().contains("refund_order"), "{}", hits);
    // an answer in words comes back as a JSON string: the same Markdown `summary()` gives
    let said = space.tool("summary", Json::Null).unwrap();
    assert_eq!(said.as_str(), Some(space.summary(&SummaryAsk::new()).unwrap().as_str()));
    for writes in ["propose_patch", "propose_change", "learn_file", "learn_run", "propose_bundle", "learn_schema", "spaces", "no_such_tool"] {
        match space.tool(writes, json!({})) {
            Err(Error::Refused { message }) => assert!(message.contains("only reads") && message.contains("Space::propose"), "{}: {}", writes, message),
            other => panic!("{}: {:?}", writes, other),
        }
    }
    assert!(matches!(space.tool("describe", json!(["Order"])), Err(Error::Refused { .. })));
    // an unknown name is MCP's own refusal
    assert!(matches!(space.tool("describe", json!({ "name": "NoSuchThing" })), Err(Error::Refused { .. })));
    // nothing was written: no `.lorefile/` appeared beside the example
    assert!(!std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce/.lorefile/proposals")).exists());
}

/// Whether private definitions show is the space's own switch (`Space::include_private`): an
/// `include_private` argument to `Space::tool`, which an app may pass on from an agent, never turns
/// them on (0.4.25 review: MCP's own refusal tells a caller to ask with it).
#[test]
fn tool_never_shows_private_definitions_because_an_argument_asked() {
    let dir = std::env::temp_dir().join(format!("lorefile-alone-tool-private-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    fs::write(dir.join("types/shift.yaml"), "entity: Shift\ndescription: Hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n").unwrap();
    fs::write(dir.join("types/pay.yaml"), "entity: Pay\nprivate: true\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n").unwrap();
    let space = Space::load(&dir).unwrap();
    assert!(matches!(space.tool("describe", json!({ "name": "Pay" })), Err(Error::Refused { .. })));
    for asked in [json!(true), json!("true"), json!(1)] {
        for (tool, args) in [("describe", json!({ "name": "Pay", "include_private": asked })), ("summary", json!({ "include_private": asked })), ("search", json!({ "query": "earns", "include_private": asked }))] {
            match space.tool(tool, args) {
                Err(Error::Refused { message }) => assert!(message.contains("Space::include_private()"), "{}: {}", tool, message),
                other => panic!("{} with include_private {}: {:?}", tool, asked, other),
            }
        }
    }
    // false asks for nothing more, and the space that was asked shows it
    assert!(!space.tool("summary", json!({ "include_private": false })).unwrap().to_string().contains("What somebody earns."));
    let owner = space.include_private();
    assert_eq!(owner.tool("describe", json!({ "name": "Pay" })).unwrap()["name"], "Pay");
    assert!(owner.tool("summary", json!({ "include_private": true })).unwrap().to_string().contains("What somebody earns."));
    let _ = fs::remove_dir_all(&dir);
}
