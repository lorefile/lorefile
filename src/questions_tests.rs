//! Known questions (preview `known-questions@1`, 0.4.22) on a made-up space: Acme works with data partners
//! (Globex, Initech); Priya Shah runs partnerships, Sam Lee is the analyst. The format and its gate, every
//! check with its fix, the grades and how a check lapses, `can_answer`'s three examples, the self-test,
//! the save ops, and what the tools that exist gain.

use super::*;
use crate::schema::{TrustBook, TrustRecord};
use crate::trust::{self, Kind as TKind, Who};
use std::path::PathBuf;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str, files: &[(&str, &str)]) -> Tmp {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-questions-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        for (f, t) in files {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), t).unwrap();
        }
        Tmp(d)
    }
    fn write(&self, f: &str, t: &str) {
        std::fs::create_dir_all(self.0.join(f).parent().unwrap()).unwrap();
        std::fs::write(self.0.join(f), t).unwrap();
    }
    fn load(&self) -> Ontology {
        Ontology::from_raw(crate::loader::load(&self.0).unwrap())
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "name: acme\nformat: 5\npreview: [known-questions]\n";
const WAREHOUSE: &str = "sources:\n  - connection: acme_warehouse\n    kind: bigquery\n    project: acme-data\n    dataset: partnerships\n    description: Acme's warehouse.\n  - connection: old_warehouse\n    kind: bigquery\n    project: acme-old\n    dataset: partnerships\n    description: The warehouse before the move.\n";
const AGREEMENT: &str = "entity: Agreement\ndescription: A signed deal with a data partner.\nproperties:\n  agreement_id: { type: string, key: true, description: The agreement's id. }\n  partner_id: { type: string, description: The partner's key. }\n  status: { type: string, description: \"Active, paused or ended.\" }\n  signed_on: { type: date, description: The day it was signed. }\nsource: { connection: acme_warehouse, table: agreements, key: agreement_id }\n";
const ISSUE: &str = "entity: AgreementIssue\ndescription: A problem raised on an agreement.\nproperties:\n  issue_id: { type: string, key: true, description: The issue's id. }\n  agreement_id: { type: string, description: The agreement it is on. }\n  title: { type: string, description: What is wrong. }\n  status: { type: string, description: \"Open, parked or closed.\" }\n  raised_on: { type: date, description: The day it was raised. }\nsource: { connection: acme_warehouse, table: agreement_issues, key: issue_id }\n";
const PARTNER: &str = "entity: Partner\ndescription: A data partner.\nproperties:\n  partner_id: { type: string, key: true, description: The partner's key. }\n  name: { type: string, description: The partner's name. }\ninstances:\n  - { partner_id: globex, name: Globex }\n  - { partner_id: initech, name: Initech }\n";
const QUESTIONS: &str = r#"questions:
  - question: open_issues_by_agreement
    asks: Which agreements have an open issue?
    also_asked:
      - agreements with problems
      - what is stuck with our partners
    answer: >
      List every Agreement that has at least one AgreementIssue whose status is open.
      Show the partner's name, the issue and the day it was raised, oldest first.
      A parked issue is not open.
    uses: [Agreement, AgreementIssue.status, AgreementIssue.raised_on, Partner.name]
    params:
      partner: "Optional. One partner's key, like globex. Left out: every partner."
    run:
      connection: acme_warehouse
      sql: |
        select p.name, a.agreement_id, i.title, i.raised_on
        from agreements a
        join partners p on p.partner_id = a.partner_id
        join agreement_issues i on i.agreement_id = a.agreement_id
        where i.status = 'open' and ({{partner}} is null or p.partner_id = {{partner}})
        order by i.raised_on
    owner: Priya Shah
    review_by: 2099-03-01
"#;

fn acme(tag: &str) -> Tmp {
    Tmp::new(tag, &[("ontology.yaml", MANIFEST), ("sources/warehouse.yaml", WAREHOUSE), ("entities/agreement.yaml", AGREEMENT), ("entities/agreement_issue.yaml", ISSUE), ("entities/partner.yaml", PARTNER), ("logic/questions.yaml", QUESTIONS)])
}

fn record(ont: &Ontology, k: TKind, name: &str, grade: Grade, by: &str, at: &str) -> TrustRecord {
    let of = trust::things(ont, k).get(name).map(trust::fingerprint).unwrap_or_default();
    let (against, note) = if grade == Grade::Checked { (Some("acme_warehouse".to_string()), Some("Same 3 agreements as the partner tracker for the week of 30 Nov".to_string())) } else { (None, None) };
    TrustRecord { grade, by: by.into(), at: at.into(), of, against, note, accepted_by: None, accepted_at: None }
}

/// Acme with Agreement, Partner and both bindings accepted by Sam Lee, and the question checked by Priya Shah.
fn graded(sp: &Tmp, question: Grade) {
    let ont = sp.load();
    let mut book = TrustBook::default();
    for e in ["Agreement", "AgreementIssue", "Partner"] {
        book.entities.insert(e.into(), record(&ont, TKind::Entity, e, Grade::Accepted, "Sam Lee via page", "2026-11-28"));
    }
    for e in ["Agreement", "AgreementIssue"] {
        book.bindings.insert(e.into(), record(&ont, TKind::Binding, e, Grade::Accepted, "Sam Lee via page", "2026-11-28"));
    }
    let by = if question == Grade::Proposed { "agent via MCP" } else { "Priya Shah via page" };
    book.questions.insert("open_issues_by_agreement".into(), record(&ont, TKind::Question, "open_issues_by_agreement", question, by, "2026-12-01"));
    sp.write("trust.yaml", &trust::render(&book));
}

fn codes(ont: &Ontology) -> Vec<(String, String)> {
    crate::validate::validate(ont).diags.into_iter().filter(|d| d.code != "W153" && d.code != "W101").map(|d| (d.code.to_string(), d.message)).collect()
}

fn errors(ont: &Ontology) -> Vec<String> {
    crate::validate::validate(ont).diags.into_iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn answer(ont: &Ontology, q: &str) -> Json {
    crate::answer::can_answer(ont, &crate::answer::Ask { question: q, ..Default::default() }).unwrap()
}

fn mcp(ont: &Ontology, tool: &str, args: Json) -> String {
    let s = crate::mcp::Server::with_data(ont, crate::data::DataLayer::new(ont));
    let out = s.call_tool(tool, &args);
    out["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

// ---------------------------------------------------------------------------
// The format
// ---------------------------------------------------------------------------

#[test]
fn a_file_of_known_questions_loads_with_the_preview_and_is_e037_without() {
    let sp = acme("format");
    let ont = sp.load();
    assert!(errors(&ont).is_empty(), "{:?}", errors(&ont));
    assert_eq!(ont.questions.len(), 1);
    assert_eq!(ont.questions["open_issues_by_agreement"].file, "logic/questions.yaml");
    // the preview off: one sentence for the question, not one per key
    sp.write("ontology.yaml", "name: acme\nformat: 5\n");
    let e = errors(&sp.load());
    assert_eq!(e, vec!["E037 known question open_issues_by_agreement is a preview. Turn it on with `lorefile preview on known-questions`, or take the file out."]);
    // the trust section alone is gated too
    sp.write("logic/questions.yaml", "questions: []\n");
    let mut book = TrustBook::default();
    book.questions.insert("gone".into(), TrustRecord { grade: Grade::Accepted, by: "Sam Lee via page".into(), at: "2026-12-01".into(), of: "x".into(), against: None, note: None, accepted_by: None, accepted_at: None });
    sp.write("trust.yaml", &trust::render(&book));
    assert!(errors(&sp.load()).iter().any(|e| e.starts_with("E037 The `questions:` section of trust.yaml is part of preview `known-questions`")), "{:?}", errors(&sp.load()));
}

#[test]
fn the_preview_is_in_the_table_and_its_file_is_out_of_the_frozen_list() {
    let p = crate::preview::current("known-questions").unwrap();
    assert_eq!((p.revision, p.since), (1, "0.4.22"));
    assert!(p.keys.contains(&("question", "asks")) && p.keys.contains(&("question", "review_by")));
    assert!(!crate::surface::file_kinds().contains(&"questions".to_string()));
    assert!(crate::preview::is_preview_line("question.asks"));
}

#[test]
fn a_name_another_definition_has_is_e002() {
    let sp = acme("clash");
    sp.write("logic/more.yaml", "questions:\n  - question: Partner\n    asks: Who are our partners?\n    answer: List every Partner by name, with the day each one started working with Acme.\n    uses: [Partner]\n");
    assert!(errors(&sp.load()).iter().any(|e| e.starts_with("E002 duplicate Question `Partner`")), "{:?}", errors(&sp.load()));
}

// ---------------------------------------------------------------------------
// The checks
// ---------------------------------------------------------------------------

#[test]
fn each_check_says_what_is_wrong_and_its_fix() {
    let sp = acme("checks");
    sp.write("metrics/old.yaml", "metrics:\n  - metric: gross_revenue\n    description: Money in, before refunds.\n    source: { connection: acme_warehouse, table: payments, measure: sum amount }\n    retired: { since: 2026-11-03, use: net_revenue }\n  - metric: net_revenue\n    description: Money in, after refunds.\n    source: { connection: acme_warehouse, table: payments, measure: sum amount }\n");
    sp.write(
        "logic/bad.yaml",
        r#"questions:
  - question: wrong_field
    asks: Which issues are open?
    answer: List every AgreementIssue that is open, with its title and the day it was raised.
    uses: [AgreementIssue.state]
  - question: wrong_source
    asks: Which agreements did we sign?
    answer: List every Agreement with the day it was signed.
    uses: [Agreement]
    run: { connection: nowhere, sql: "select agreement_id from agreements" }
  - question: writes
    asks: Which agreements are paused?
    answer: List every Agreement whose status is paused.
    uses: [Agreement.status]
    run: { connection: acme_warehouse, sql: "delete from agreements" }
  - question: two_statements
    asks: Which agreements ended?
    answer: List every Agreement whose status is ended.
    uses: [Agreement.status]
    run: { connection: acme_warehouse, sql: "select 1; drop table agreements" }
  - question: counter_offer
    asks: Record the counter-offer without assuming it was accepted
    answer: List every Agreement with a counter-offer, the partner's name and the day it came in.
    uses: [Agreement]
  - question: no_recipe
    asks: How are our partners doing?
    answer: Look at partners.
    uses: [Partner]
  - question: again
    asks: Agreements with problems?
    answer: List every Agreement with an open AgreementIssue, oldest first, with the partner's name.
    uses: [Agreement, AgreementIssue]
  - question: params
    asks: Which agreements did a partner sign since a day?
    answer: List every Agreement of {{partner}} signed after {{since}}, newest first, with its status.
    uses: [Agreement]
    params:
      partner: One partner's key, like globex.
      region: Never used.
  - question: other_source
    asks: Which agreements are active?
    answer: List every Agreement whose status is active.
    uses: [Agreement.status]
    run: { connection: old_warehouse, sql: "select agreement_id from agreements where status = 'active'" }
  - question: a_secret
    asks: Which agreements did Priya sign?
    answer: List every Agreement signed by priya.shah@acme.example, with its partner and the day.
    uses: [Agreement]
  - question: retired_one
    asks: What is our gross revenue by partner?
    answer: The money each partner brought in, before refunds, by month, newest month first.
    uses: [gross_revenue, Partner]
"#,
    );
    let ont = sp.load();
    let all = codes(&ont);
    let of = |code: &str| all.iter().filter(|(c, _)| c == code).map(|(_, m)| m.clone()).collect::<Vec<_>>();
    assert_eq!(of("E045"), vec!["known question wrong_field uses `AgreementIssue.state`: no field `AgreementIssue.state`. Did you mean `status`?"]);
    assert_eq!(of("E046"), vec!["known question wrong_source runs on `nowhere`, which is not a source here. Name a source under `sources/` in `run.connection`."]);
    assert_eq!(of("E047").len(), 2, "{:?}", of("E047"));
    assert!(of("E047")[0].ends_with("it starts with `delete`, not `select` or `with`. A known question's query only reads. Take the rest out."), "{:?}", of("E047"));
    assert!(of("E047")[1].contains("it holds more than one statement"), "{:?}", of("E047"));
    assert_eq!(of("W187"), vec!["known question counter_offer asks \"Record the counter-offer without assuming it was accepted\", which is not a question people ask"]);
    assert_eq!(of("W188"), vec!["known question no_recipe has no recipe: no `run`, no metric in `uses`, and `answer` is under 12 words"]);
    assert_eq!(of("W189"), vec!["known questions again and open_issues_by_agreement ask the same thing (\"agreements with problems\")"]);
    assert_eq!(of("W190"), vec!["known question params uses `{{since}}` and `params` doesn't say what it is", "known question params has the param `region`, which its recipe never uses (`{{region}}`)"]);
    assert_eq!(of("W191"), vec!["known question other_source's query reads `old_warehouse`; Agreement is bound to `acme_warehouse`"]);
    assert_eq!(of("W192"), vec!["known question a_secret: `answer` holds an email address"]);
    assert_eq!(of("W193"), vec!["known question retired_one uses `gross_revenue`, which was retired on 3 Nov 2026. Use `net_revenue` instead."]);
    // each warning's fix, the words an AI hears when it saves
    let fix = |code: &str| crate::validate::validate(&ont).diags.into_iter().find(|d| d.code == code).and_then(|d| crate::validate::fix_for(&d)).unwrap_or_default();
    assert!(fix("W187").starts_with("This is a rule, not a question people ask. Put a rule in a description or a guardrail. Put something a person must settle in `decided` with `status: open`."));
    assert!(fix("W188").starts_with("Say how: which rows, which filter, what to show"));
    assert!(fix("W189").starts_with("Keep one. An AI picks between them at random."));
    assert!(fix("W190").starts_with("Add each `{{name}}` to `params` with one sentence"));
    assert!(fix("W192").starts_with("A recipe holds no values from the data. Make it a parameter"));
    assert!(fix("W193").starts_with("Use what replaced it"));
}

// ---------------------------------------------------------------------------
// Grades, and how a check lapses
// ---------------------------------------------------------------------------

#[test]
fn a_checked_answer_says_so_and_who_stands_behind_it() {
    let sp = acme("checked");
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let q = &ont.questions["open_issues_by_agreement"];
    assert_eq!(state(&ont, q), State::Checked);
    assert_eq!(say(&ont, q), "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2099.");
    // accepted, and proposed
    graded(&sp, Grade::Accepted);
    let ont = sp.load();
    assert_eq!(say(&ont, &ont.questions["open_issues_by_agreement"]), "Known question, accepted by Priya Shah on 1 Dec 2026. Nobody has checked its result against real rows.");
    graded(&sp, Grade::Proposed);
    let ont = sp.load();
    assert_eq!(say(&ont, &ont.questions["open_issues_by_agreement"]), "Known question, not reviewed. An AI saved this recipe on 1 Dec 2026 and no person has looked at it.");
}

#[test]
fn past_its_re_check_date_the_grade_stays_and_the_words_change() {
    let sp = acme("past");
    sp.write("logic/questions.yaml", &QUESTIONS.replace("review_by: 2099-03-01", "review_by: 2026-03-01"));
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let q = &ont.questions["open_issues_by_agreement"];
    assert_eq!(status(&ont, &q.name).grade, Some(Grade::Checked));
    assert_eq!(state(&ont, q), State::Past);
    assert_eq!(say(&ont, q), "Checked by Priya Shah on 1 Dec 2026. Past its re-check date (1 Mar 2026).");
    // W166, as for every review date, with the preview on
    assert!(codes(&ont).iter().any(|(c, m)| c == "W166" && m.starts_with("known question \"open_issues_by_agreement\" is past its review date (2026-03-01)")), "{:?}", codes(&ont));
    // can_answer no longer says "Checked answer"
    let a = answer(&ont, "Which agreements have an open issue?");
    assert_eq!(a["verdict"], "known");
    // Needs you counts it
    let (_, past) = needs(&ont);
    assert_eq!(past.len(), 1);
}

/// A save of `file` with `text` by `who`, as the save gate stamps it.
fn save(sp: &Tmp, file: &str, text: &str, who: Who, by: &str) {
    let before = sp.load();
    sp.write(file, text);
    let after = sp.load();
    let mut book = before.trust.clone().unwrap_or_default();
    trust::apply(&mut book, &trust::restamp(&before, &after, who, by));
    sp.write("trust.yaml", &trust::render(&book));
}

#[test]
fn a_change_to_what_it_uses_ends_the_check_and_names_what_changed() {
    let sp = acme("lapse");
    graded(&sp, Grade::Checked);
    // Sam points AgreementIssue at a new table
    save(&sp, "entities/agreement_issue.yaml", &ISSUE.replace("table: agreement_issues", "table: agreement_issues_v2"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    let q = &ont.questions["open_issues_by_agreement"];
    assert_eq!(state(&ont, q), State::Lapsed);
    let today = crate::trust::short_date(&crate::trust::today());
    assert_eq!(say(&ont, q), format!("Was checked by Priya Shah on 1 Dec 2026. AgreementIssue's data changed on {today}, so the check no longer stands."));
    // Needs you: one row for the cause
    let (recheck, _) = needs(&ont);
    assert_eq!(recheck.len(), 1);
    assert_eq!(recheck[0]["cause"], "AgreementIssue changed");
    // W113 says so too, as for any grade that no longer matches
    assert!(codes(&ont).iter().any(|(c, _)| c == "W113"), "{:?}", codes(&ont));
    // and can_answer says it first
    let a = answer(&ont, "which agreements have an open issue?");
    assert_eq!((a["verdict"].as_str(), a["known"][0]["match"].as_str()), (Some("known"), Some("same")));
}

#[test]
fn changing_how_people_ask_keeps_the_check_and_changing_the_recipe_ends_it() {
    let sp = acme("words");
    graded(&sp, Grade::Checked);
    save(&sp, "logic/questions.yaml", &QUESTIONS.replace("      - agreements with problems\n", "      - agreements with problems\n      - where are we stuck\n"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Checked);
    save(&sp, "logic/questions.yaml", &QUESTIONS.replace("A parked issue is not open.", "A parked issue is open."), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Accepted);
    // an AI's change is proposed, never checked
    save(&sp, "logic/questions.yaml", QUESTIONS, Who::Agent, "agent via MCP");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Proposed);
}

#[test]
fn only_a_person_checks_and_an_ais_check_waits() {
    let sp = acme("record");
    graded(&sp, Grade::Accepted);
    let ont = sp.load();
    let claim = crate::patch::plan_check(&ont, &json!({ "op": "record_check", "kind": "question", "name": "open_issues_by_agreement", "against": "acme_warehouse", "note": "Same 3 agreements as the partner tracker" })).unwrap();
    assert_eq!((claim.kind.as_str(), claim.name.as_str()), ("question", "open_issues_by_agreement"));
    // a proposed one can't be checked until a person accepts it
    graded(&sp, Grade::Proposed);
    let e = crate::patch::plan_check(&sp.load(), &json!({ "op": "record_check", "kind": "question", "name": "open_issues_by_agreement", "against": "acme_warehouse", "note": "n" })).unwrap_err();
    assert!(e.contains("a person has to accept it first"), "{e}");
}

// ---------------------------------------------------------------------------
// can_answer
// ---------------------------------------------------------------------------

#[test]
fn example_1_a_checked_answer() {
    let sp = acme("ex1");
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let a = answer(&ont, "which agreements have an open issue with Globex?");
    assert_eq!(a["verdict"], "checked");
    assert_eq!(a["say"], "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2099.");
    let k = &a["known"][0];
    assert_eq!(k["name"], "open_issues_by_agreement");
    assert_eq!(k["match"], "close: 5 of 6 words. Use it only if it is the same question.");
    assert_eq!(k["uses"], json!(["Agreement", "AgreementIssue.status", "AgreementIssue.raised_on", "Partner.name"]));
    assert_eq!(k["run"]["connection"], "acme_warehouse");
    assert_eq!(k["owner"], "Priya Shah");
    assert_eq!(k["review_by"], "2099-03-01");
    assert!(a["how"].as_str().unwrap().starts_with("Run `run` with your own login for acme_warehouse. Change only the params. If you change anything else, say \"Based on a checked answer, changed: …\" instead of \"Checked answer\"."), "{}", a["how"]);
    // the exact words of `asks`, and of each `also_asked`, are the same question
    for q in ["Which agreements have an open issue?", "agreements with problems", "What is stuck with our partners?"] {
        assert_eq!(answer(&ont, q)["known"][0]["match"], "same", "{q}");
    }
}

#[test]
fn example_2_not_known_but_covered() {
    let sp = acme("ex2");
    graded(&sp, Grade::Checked);
    let a = answer(&sp.load(), "how many agreements did we sign with Initech this year?");
    assert_eq!(a["verdict"], "covered");
    assert_eq!(a["say"], "No known question. Built from Acme's definitions: Agreement (accepted), Partner (accepted). Nobody has checked this recipe.");
    assert_eq!(a["known"], json!([]));
    assert_eq!(
        a["covers"],
        json!([
            { "words": "agreements", "by": "entity Agreement", "grade": "accepted", "data": "acme_warehouse · agreements" },
            { "words": "sign", "by": "field Agreement.signed_on", "data": "column signed_on" },
            { "words": "Initech", "by": "row initech of Partner" }
        ])
    );
    assert_eq!(a["missing"], json!([]));
    assert_eq!(a["matched_by"], "words");
    assert_eq!(a["note"], "Lorefile matched words, not meaning. Check with the user that these are the right things.");
    assert_eq!(a["next"], json!(["where_is(\"Agreement\")"]));
    assert_eq!(a["offer"], "If the user says the answer is right, offer once to save it as a known question (propose_patch, op add_question). Send the recipe you ran, never its result.");
}

#[test]
fn example_3_cant_be_answered_yet() {
    let sp = acme("ex3");
    // Partner proposed by an AI, with no data, and an open question on it
    sp.write("entities/partner.yaml", "entity: Partner\ndescription: A data partner.\nproperties:\n  partner_id: { type: string, key: true, description: The partner's key. }\n  status:\n    type: string\n    description: Active or paused.\n    decided:\n      - { by: Priya Shah, at: 2026-12-02, statement: Does a paused partner count as active?, status: open }\n");
    let ont = sp.load();
    let mut book = TrustBook::default();
    book.entities.insert("Partner".into(), record(&ont, TKind::Entity, "Partner", Grade::Proposed, "agent via MCP", "2026-12-14"));
    sp.write("trust.yaml", &trust::render(&book));
    let a = answer(&sp.load(), "what is our churn by partner?");
    assert_eq!(a["verdict"], "partly");
    assert_eq!(a["say"], "Lorefile can't cover this yet. 3 things are missing.");
    assert_eq!(a["covers"], json!([{ "words": "partner", "by": "entity Partner", "grade": "proposed" }]));
    assert_eq!(
        a["missing"],
        json!([
            { "what": "nothing_named", "words": ["churn"], "add": "Ask the user what churn means here, then save it: add_term, or add_metric if it is a number." },
            { "what": "no_data", "on": "Partner", "add": "No source feeds Partner. Ask where its rows live, then set_source." },
            { "what": "open_question", "on": "Partner.status", "question": "Does a paused partner count as active?", "asked_of": "Priya Shah", "add": "A person settles this on the page, under Needs you." },
            { "what": "not_reviewed", "on": "Partner", "add": "An AI proposed Partner and no person has accepted it. Say so if you use it." }
        ])
    );
    // nothing named at all
    let a = answer(&sp.load(), "what is the weather in Lisbon?");
    assert_eq!(a["verdict"], "not_covered");
}

#[test]
fn with_uses_each_name_is_checked_exactly() {
    let sp = acme("uses");
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let a = crate::answer::can_answer(&ont, &crate::answer::Ask { question: "how many agreements did Globex sign?", uses: Some(vec!["Agreement".into(), "churn_rate".into()]), ..Default::default() }).unwrap();
    assert_eq!(a["matched_by"], "names");
    assert_eq!(a["covers"][0]["by"], "entity Agreement");
    assert_eq!(a["missing"][0]["what"], "not_here");
    assert_eq!(a["missing"][0]["name"], "churn_rate");
    assert!(a["missing"][0]["near"].as_array().is_some_and(|n| !n.is_empty() && n.len() <= 8));
    assert_eq!(a["verdict"], "partly");
}

#[test]
fn a_question_that_uses_a_private_definition_is_counted_never_shown() {
    let sp = acme("private");
    sp.write("entities/partner.yaml", &PARTNER.replace("description: A data partner.\n", "description: A data partner.\nprivate: true\n"));
    graded(&sp, Grade::Checked);
    let l = crate::spaces::Loaded::open(&sp.0, false).unwrap();
    // the public view holds no question that uses Partner
    let public = l.public().expect("a space that keeps something private has a public view");
    assert!(public.ont.questions.is_empty());
    let s = crate::mcp::Server::with_data(&l.ont, l.data()).with_private(&l).with_may_private(false);
    let out = s.call_tool("can_answer", &json!({ "question": "Which agreements have an open issue?" }));
    let text = out["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("open_issues_by_agreement"), "{text}");
    let j: Json = serde_json::from_str(text).unwrap();
    assert_eq!(j["private"]["count"], 1, "{text}");
}

#[test]
fn can_answer_never_reads_a_row() {
    // the recipe's source is a CSV file that isn't there: can_answer answers from the files alone
    let sp = acme("never");
    sp.write("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Exports.\n");
    sp.write("logic/questions.yaml", &QUESTIONS.replace("connection: acme_warehouse", "connection: files"));
    graded(&sp, Grade::Checked);
    let a = answer(&sp.load(), "Which agreements have an open issue?");
    assert_eq!(a["known"][0]["run"]["connection"], "files");
}

// ---------------------------------------------------------------------------
// The self-test
// ---------------------------------------------------------------------------

#[test]
fn the_self_test_lists_words_only_and_compares_entities_and_metrics() {
    let sp = acme("selftest");
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let l = test_list(&ont);
    assert_eq!(l["count"], 1);
    assert_eq!(l["questions"][0]["ask"], "agreements with problems");
    assert!(!l.to_string().contains("select") && !l.to_string().contains("open_issues_by_agreement"), "{l}");
    // without `uses` it is refused
    let e = crate::answer::can_answer(&ont, &crate::answer::Ask { question: "what is stuck with our partners", test: true, ..Default::default() }).unwrap_err();
    assert!(e.starts_with("A self-test sends `uses`"), "{e}");
    let t = |uses: &[&str]| crate::answer::can_answer(&ont, &crate::answer::Ask { question: "what is stuck with our partners", uses: Some(uses.iter().map(|s| s.to_string()).collect()), test: true, ..Default::default() }).unwrap()["test"].clone();
    let missed = t(&["Agreement", "Partner"]);
    assert_eq!(missed, json!({ "found": "open_issues_by_agreement", "same": false, "left_out": ["AgreementIssue"], "extra": [], "compare": "If you can reach acme_warehouse, run both your own query and the checked recipe, and say whether they agree." }));
    // the same entities, whatever the fields
    assert_eq!(t(&["Agreement.status", "AgreementIssue", "Partner"])["same"], true);
    // the list through MCP
    assert!(mcp(&ont, "list", json!({ "kind": "question", "test": true })).contains("\"ask\": \"agreements with problems\""));
}

// ---------------------------------------------------------------------------
// The save ops
// ---------------------------------------------------------------------------

#[test]
fn add_question_writes_the_question_and_set_question_changes_it() {
    let sp = acme("ops");
    let ont = sp.load();
    let p = crate::patch::plan(&ont, &json!({ "op": "add_question", "question": "agreements_signed", "asks": "How many agreements did each partner sign this quarter?", "answer": "Count every Agreement by its partner, for those whose signed_on falls in this quarter.", "uses": ["Agreement.signed_on", "Partner"], "owner": "Sam Lee" })).unwrap();
    assert_eq!((p.file.as_str(), p.kind.as_str(), p.summary.as_str()), ("logic/questions.yaml", "question", "added known question agreements_signed"));
    assert!(p.text.contains("  - question: agreements_signed\n") && p.text.contains("question: open_issues_by_agreement"), "{}", p.text);
    // a wrong name, a query that writes, the preview off: refused in words
    let e = crate::patch::plan(&ont, &json!({ "op": "add_question", "question": "x", "asks": "Which?", "answer": "List them all, every one.", "uses": ["AgreementIssue.state"] })).err().unwrap();
    assert!(e.contains("`uses` names `AgreementIssue.state`") && e.contains("AgreementIssue.status"), "{e}");
    let e = crate::patch::plan(&ont, &json!({ "op": "add_question", "question": "x", "asks": "Which?", "answer": "List them.", "uses": ["Agreement"], "run": { "connection": "acme_warehouse", "sql": "update agreements set status = 'x'" } })).err().unwrap();
    assert!(e.contains("only reads"), "{e}");
    // set_question: words, then the recipe
    let p = crate::patch::plan(&ont, &json!({ "op": "set_question", "question": "open_issues_by_agreement", "also_asked": ["agreements with problems", "where are we stuck"] })).unwrap();
    assert_eq!(p.summary, "changed also_asked of known question open_issues_by_agreement");
    let p = crate::patch::plan(&ont, &json!({ "op": "set_question", "question": "open_issues_by_agreement", "answer": "List every Agreement with an open or parked AgreementIssue." })).unwrap();
    assert_eq!(p.summary, "changed answer of known question open_issues_by_agreement (its recipe: a check of it ends)");
    sp.write("ontology.yaml", "name: acme\nformat: 5\n");
    let e = crate::patch::plan(&sp.load(), &json!({ "op": "add_question", "question": "y", "asks": "Which?", "answer": "All.", "uses": ["Agreement"] })).err().unwrap();
    assert!(e.contains("preview `known-questions`"), "{e}");
}

#[test]
fn the_ops_that_take_a_kind_take_a_question() {
    let sp = acme("kinds");
    let ont = sp.load();
    for (op, want) in [
        (json!({ "op": "set_review_by", "kind": "question", "name": "open_issues_by_agreement", "review_by": "2099-06-01" }), "review_by: 2099-06-01"),
        (json!({ "op": "set_owner", "kind": "question", "name": "open_issues_by_agreement", "owner": "Sam Lee" }), "owner: Sam Lee"),
        (json!({ "op": "set_extra", "kind": "question", "name": "open_issues_by_agreement", "key": "icon", "value": "flag" }), "icon: flag"),
        (json!({ "op": "set_retired", "kind": "question", "name": "open_issues_by_agreement", "since": "2026-12-10" }), "since: 2026-12-10"),
        (json!({ "op": "add_decision", "kind": "question", "name": "open_issues_by_agreement", "decided": { "by": "Priya Shah", "at": "2026-12-01", "statement": "A parked issue is not open." } }), "A parked issue is not open."),
        (json!({ "op": "set_private", "kind": "question", "name": "open_issues_by_agreement", "on": true }), "private: true"),
    ] {
        let p = crate::patch::plan(&ont, &op).unwrap_or_else(|e| panic!("{op}: {e}"));
        assert_eq!(p.file, "logic/questions.yaml", "{op}");
        assert!(p.text.contains(want), "{op}\n{}", p.text);
    }
}

// ---------------------------------------------------------------------------
// What the tools that exist gain, and what stays the same
// ---------------------------------------------------------------------------

#[test]
fn describe_list_search_summary_and_needs_you_know_questions() {
    let sp = acme("tools");
    graded(&sp, Grade::Checked);
    let ont = sp.load();
    let d: Json = serde_json::from_str(&mcp(&ont, "describe", json!({ "name": "open_issues_by_agreement" }))).unwrap();
    assert_eq!(d["kind"], "question");
    assert_eq!(d["trust"]["grade"], "checked");
    assert_eq!(d["trust"]["say"], "Checked answer. Priya Shah checked this recipe on 1 Dec 2026 against acme_warehouse. Re-check by 1 Mar 2099.");
    assert_eq!(d["note"], KEEPER);
    let e: Json = serde_json::from_str(&mcp(&ont, "describe", json!({ "name": "Agreement" }))).unwrap();
    assert_eq!(e["questions"], json!([{ "name": "open_issues_by_agreement", "asks": "Which agreements have an open issue?", "state": "checked" }]));
    let l: Json = serde_json::from_str(&mcp(&ont, "list", json!({ "kind": "question", "grade": "checked" }))).unwrap();
    assert_eq!(l["total"], 1);
    let s: Json = serde_json::from_str(&mcp(&ont, "search", json!({ "query": "open issue", "kind": "question" }))).unwrap();
    assert_eq!(s["hits"][0]["name"], "open_issues_by_agreement");
    assert!(mcp(&ont, "summary", json!({})).contains("Known questions: 1 (1 checked). Before you answer a question about numbers or rows, call can_answer."));
    assert!(crate::mcp::tool_definitions().to_string().contains("\"can_answer\""));
}

#[test]
fn with_the_preview_off_the_tools_answer_as_before() {
    let sp = Tmp::new("off", &[("ontology.yaml", "name: acme\nformat: 5\n"), ("sources/warehouse.yaml", WAREHOUSE), ("entities/agreement.yaml", AGREEMENT), ("entities/partner.yaml", PARTNER)]);
    let ont = sp.load();
    assert!(ont.questions.is_empty());
    assert!(!mcp(&ont, "summary", json!({})).contains("Known questions"));
    assert!(!mcp(&ont, "describe", json!({ "name": "Agreement" })).contains("\"questions\""));
    let n: Json = serde_json::from_str(&mcp(&ont, "needs_you", json!({}))).unwrap();
    assert!(!n.to_string().contains("question_recheck"));
    assert_eq!(mcp(&ont, "list", json!({ "kind": "question" })), "No known questions: this space doesn't turn on preview `known-questions`.");
}

// ---------------------------------------------------------------------------
// The 0.4.22 reviews
// ---------------------------------------------------------------------------

/// A server for a caller who may not see private definitions (a read-only token, an OAuth connection without
/// private access), and the text of one call.
fn hidden(sp: &Tmp, tool: &str, args: Json) -> String {
    let l = crate::spaces::Loaded::open(&sp.0, false).unwrap();
    let s = crate::mcp::Server::with_data(&l.ont, l.data()).with_private(&l).with_may_private(false);
    let out = s.call_tool(tool, &args);
    out["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_lapsed_question_can_be_checked_again() {
    let sp = acme("recheck");
    graded(&sp, Grade::Checked);
    save(&sp, "entities/agreement_issue.yaml", &ISSUE.replace("table: agreement_issues", "table: agreement_issues_v2"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Lapsed);
    // W113's fix and the page's I checked it… both lead here: a person who ran it again checks it again
    let claim = crate::patch::plan_check(&ont, &json!({ "op": "record_check", "kind": "question", "name": "open_issues_by_agreement", "against": "acme_warehouse", "note": "Ran it on the new table: the same 3 agreements" })).unwrap();
    assert_eq!(claim.name, "open_issues_by_agreement");
    assert!(ont.grade_of(TKind::Question, "open_issues_by_agreement").lapsed_question(TKind::Question));
}

#[test]
fn a_change_to_a_field_it_uses_ends_the_check_and_its_words_do_not() {
    let sp = acme("field");
    graded(&sp, Grade::Checked);
    let words = ISSUE.replace("\"Open, parked or closed.\"", "\"Open, parked or closed: open is the only one that waits.\"");
    save(&sp, "entities/agreement_issue.yaml", &words, Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Checked);
    save(&sp, "entities/agreement_issue.yaml", &words.replace("status: { type: string", "status: { type: integer"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Lapsed);
}

#[test]
fn a_question_over_another_span_of_time_is_not_close_and_a_retired_one_is_not_matched() {
    let sp = acme("span");
    sp.write("logic/questions.yaml", &format!("{QUESTIONS}  - question: agreements_signed_by_partner\n    asks: How many agreements did each partner sign this quarter?\n    answer: Count every Agreement by its partner, for those whose signed_on falls in this quarter, most first.\n    uses: [Agreement.signed_on, Partner.name]\n"));
    let ont = sp.load();
    // the spec's Example 2, beside a question about the quarter: covered, not that question
    let a = answer(&ont, "how many agreements did we sign with Initech this year?");
    assert_eq!(a["verdict"], "covered", "{a}");
    assert_eq!(a["known"], json!([]));
    // the same span still matches
    let a = answer(&ont, "how many agreements did each partner sign in the quarter?");
    assert_eq!(a["known"][0]["name"], "agreements_signed_by_partner", "{a}");
    // a retired question is no answer
    sp.write("logic/questions.yaml", &QUESTIONS.replace("    owner: Priya Shah\n", "    owner: Priya Shah\n    retired: { since: 2026-12-10, why: The issues moved to the tracker. }\n"));
    let a = answer(&sp.load(), "Which agreements have an open issue?");
    assert_eq!(a["known"], json!([]), "{a}");
}

#[test]
fn a_private_decision_on_a_question_and_a_private_question_stay_private() {
    let sp = acme("privdec");
    sp.write("logic/questions.yaml", &format!("{}\n    decided:\n      - {{ by: Priya Shah, at: 2026-12-01, status: open, private: true, statement: Should the TERMLEAK clause be used in January? }}\n  - question: globex_takeover_terms\n    asks: Which terms of the secret Globex takeover are still open?\n    answer: List every AgreementIssue on Globex's Agreement whose title names the takeover, oldest first.\n    uses: [AgreementIssue.title, Agreement]\n    private: true\n    decided:\n      - {{ by: Priya Shah, at: 2026-12-05, status: open, statement: Record the DECLEAK fee as 2 percent from January. }}\n", QUESTIONS.trim_end()));
    assert_eq!(sp.load().questions.len(), 2);
    // describe, list of decisions and needs_you: the private entry is not there
    for (tool, args) in [("describe", json!({ "name": "open_issues_by_agreement" })), ("list", json!({ "kind": "decision" })), ("needs_you", json!({}))] {
        let t = hidden(&sp, tool, args);
        assert!(!t.contains("TERMLEAK") && !t.contains("DECLEAK") && !t.contains("takeover"), "{tool}: {t}");
    }
    // an op on the private question is refused before anything is planned, and quotes nothing
    for op in [
        json!({ "op": "set_question", "question": "globex_takeover_terms", "caveats": "Only signed agreements." }),
        json!({ "op": "set_decision_status", "kind": "question", "name": "globex_takeover_terms", "decision": "2026-12-05", "status": "decided" }),
        json!({ "op": "set_owner", "kind": "question", "name": "globex_takeover_terms", "owner": "Sam Lee" }),
    ] {
        let t = hidden(&sp, "propose_patch", op.clone());
        assert!(t.contains("is private here") && !t.contains("DECLEAK"), "{op}: {t}");
    }
    // asking the same thing as the private question gets no echo of its words (W189 held back)
    let t = hidden(&sp, "propose_patch", json!({ "op": "add_question", "question": "probe_dup", "asks": "Which terms of the secret Globex takeover are still open?", "answer": "List every AgreementIssue on Globex's Agreement, oldest first, with its title.", "uses": ["Agreement"] }));
    assert!(!t.contains("globex_takeover_terms") && !t.contains("ask the same thing") && !t.contains("W189"), "{t}");
    // the count of private questions is the same whatever is asked
    let one: Json = serde_json::from_str(&hidden(&sp, "can_answer", json!({ "question": "which terms of the takeover are still open?" }))).unwrap();
    let two: Json = serde_json::from_str(&hidden(&sp, "can_answer", json!({ "question": "which terms of the merger are still open?" }))).unwrap();
    assert_eq!(one["private"], two["private"], "{one}\n{two}");
}

#[test]
fn can_answer_refuses_a_question_no_person_would_ask() {
    let sp = acme("long");
    let ont = sp.load();
    let long = "which agreements ".repeat(200);
    assert!(mcp(&ont, "can_answer", json!({ "question": long })).contains("at most 1000"));
    let many: Vec<String> = (0..60).map(|i| format!("Agreement{i}")).collect();
    assert!(mcp(&ont, "can_answer", json!({ "question": "which agreements?", "uses": many })).contains("at most 50"));
}

#[test]
fn a_read_only_query_may_use_replace_and_end_in_a_comment() {
    assert_eq!(read_only("select replace(p.name, '-', ' ') as name from partners p order by 1"), Ok(()));
    assert_eq!(read_only("SELECT * REPLACE (upper(name) AS name) FROM partners"), Ok(()));
    assert_eq!(read_only("select 1;\n-- the count"), Ok(()));
    assert!(read_only("select 1; delete from partners").is_err());
    assert!(read_only("insert into partners values (1)").is_err());
    assert!(read_only("with x as (select 1) replace into partners select * from x").is_err());
    assert!(read_only("select 1; /*! drop table partners */").is_err());
}

#[test]
fn a_known_question_never_hides_another_definition_of_its_name() {
    let sp = acme("shadow");
    sp.write("logic/questions.yaml", &format!("{QUESTIONS}  - question: agreement\n    asks: Which agreements do we have?\n    answer: List every Agreement with its partner's name.\n    uses: [Agreement, Partner.name]\n"));
    let ont = sp.load();
    // written by hand, it is E002 (another definition has the name, in another case) and never loads
    assert!(errors(&ont).iter().any(|e| e.starts_with("E002") && e.contains("agreement")), "{:?}", errors(&ont));
    let d: Json = serde_json::from_str(&mcp(&ont, "describe", json!({ "name": "Agreement" }))).unwrap();
    assert_eq!(d["kind"], "type", "{d}");
    // and a new one may not take an entity's name in another case
    let e = crate::patch::plan(&ont, &json!({ "op": "add_question", "question": "partner", "asks": "Which partners do we have?", "answer": "List every Partner by name, A to Z.", "uses": ["Partner"] })).err().unwrap();
    assert!(e.contains("the name of another definition"), "{e}");
}

#[test]
fn words_on_a_short_field_keep_the_check_and_a_hand_written_name_clash_is_e002() {
    let sp = acme("short");
    let short = ISSUE.replace("  title: { type: string, description: What is wrong. }\n", "  title: string\n");
    sp.write("entities/agreement_issue.yaml", &short);
    sp.write("logic/questions.yaml", &QUESTIONS.replace("AgreementIssue.status, AgreementIssue.raised_on", "AgreementIssue.status, AgreementIssue.title, AgreementIssue.raised_on"));
    graded(&sp, Grade::Checked);
    save(&sp, "entities/agreement_issue.yaml", &short.replace("  title: string\n", "  title: { type: string, description: What is wrong. }\n"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["open_issues_by_agreement"]), State::Checked);
    // a question written by hand with a source's name, in another case, is E002
    sp.write("logic/questions.yaml", &format!("{QUESTIONS}  - question: Acme_Warehouse\n    asks: What is in the warehouse?\n    answer: List every table the warehouse holds, with what each is for.\n    uses: [Agreement]\n"));
    assert!(errors(&sp.load()).iter().any(|e| e.starts_with("E002") && e.contains("Acme_Warehouse")), "{:?}", errors(&sp.load()));
}

// ---------------------------------------------------------------------------
// Steps (0.4.37): the fingerprint covers every step
// ---------------------------------------------------------------------------

const PLATFORM: &str = "sources:\n  - connection: acme-platform\n    kind: mcp\n    server: acme-platform\n    description: Acme's partner platform.\n  - connection: acme-reports\n    kind: mcp\n    server: acme-reports\n    description: Acme's reports on each partner.\n";
const STEPS_Q: &str = r#"  - question: latest_partner_report
    asks: Did a partner's latest report arrive, and is it complete?
    answer: Say when the newest report arrived and whether every section is in it.
    uses: [Partner]
    params:
      partner: "One partner's key, like globex."
    run:
      connection: acme-platform
      steps:
        - tool: list_reports
          params: { partner: "{{partner}}" }
          keep: the newest report's report_id
        - tool: get_report
          params: { report_id: from step 1 }
"#;

#[test]
fn editing_a_step_makes_a_checked_question_need_checking_again() {
    let sp = acme("steps-lapse");
    sp.write("sources/platform.yaml", PLATFORM);
    let text = format!("{QUESTIONS}{STEPS_Q}");
    sp.write("logic/questions.yaml", &text);
    let ont = sp.load();
    assert!(errors(&ont).is_empty(), "{:?}", errors(&ont));
    let mut book = TrustBook::default();
    book.questions.insert("latest_partner_report".into(), record(&ont, TKind::Question, "latest_partner_report", Grade::Checked, "Priya Shah via page", "2026-12-01"));
    sp.write("trust.yaml", &trust::render(&book));
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["latest_partner_report"]), State::Checked);
    // a step's tool, params, keep or connection changed by hand: the check no longer stands
    for (was, now) in [
        ("tool: get_report", "tool: get_report_v2"),
        ("report_id: from step 1", "report_id: the first report"),
        ("keep: the newest report's report_id", "keep: the oldest report's report_id"),
        ("        - tool: get_report\n", "        - tool: get_report\n          connection: acme-reports\n"),
    ] {
        sp.write("logic/questions.yaml", &text.replace(was, now));
        let ont = sp.load();
        assert_eq!(state(&ont, &ont.questions["latest_partner_report"]), State::Lapsed, "{now}");
        assert_eq!(say(&ont, &ont.questions["latest_partner_report"]), "Was checked by Priya Shah on 1 Dec 2026. Its recipe or something it uses changed since, so the check no longer stands.");
    }
    // as it was checked, it stands again
    sp.write("logic/questions.yaml", &text);
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["latest_partner_report"]), State::Checked);
    // a person's save of a new step ends the check, as any change to the recipe does
    save(&sp, "logic/questions.yaml", &text.replace("tool: get_report", "tool: get_report_v2"), Who::Person, "Sam Lee via page");
    let ont = sp.load();
    assert_eq!(state(&ont, &ont.questions["latest_partner_report"]), State::Accepted);
}

#[test]
fn a_question_whose_step_calls_a_private_source_is_private() {
    let sp = acme("steps-private");
    sp.write("sources/platform.yaml", &PLATFORM.replace("    description: Acme's reports on each partner.\n", "    description: Acme's reports on each partner.\n    private: true\n"));
    sp.write("logic/questions.yaml", &format!("{QUESTIONS}{}", STEPS_Q.replace("        - tool: get_report\n", "        - tool: get_report\n          connection: acme-reports\n")));
    assert!(errors(&sp.load()).is_empty(), "{:?}", errors(&sp.load()));
    let l = crate::spaces::Loaded::open(&sp.0, false).unwrap();
    let public = l.public().expect("a space that keeps something private has a public view");
    assert!(public.ont.questions.contains_key("open_issues_by_agreement") && !public.ont.questions.contains_key("latest_partner_report"));
    let text = hidden(&sp, "can_answer", json!({ "question": "Did a partner's latest report arrive, and is it complete?" }));
    assert!(!text.contains("latest_partner_report") && !text.contains("acme-reports"), "{text}");
}
