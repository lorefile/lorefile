//! Known questions (preview `known-questions@1`, 0.4.22) through the real binary: the preview is listed, a
//! file of known questions is refused while it is off, any AI is told to ask `can_answer` first, and the tool
//! answers over stdio. Every name here is made up: Acme, Globex, Initech, Priya Shah.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-known-questions-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn diags(dir: &Path) -> Vec<Json> {
    let out = bin().args(["--json", "validate", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap();
    j["diagnostics"].as_array().cloned().unwrap_or_default()
}

/// JSON-RPC lines to `lorefile mcp`, one reply per request.
fn talk(dir: &Path, requests: &[Json]) -> Vec<Json> {
    talk_with(dir, &[], requests)
}

/// The same, with more of `mcp`'s flags (`--tools core`).
fn talk_with(dir: &Path, flags: &[&str], requests: &[Json]) -> Vec<Json> {
    let mut child = bin().args(["mcp", "--no-examples", "--dir"]).arg(dir).args(flags).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

const AGREEMENT: &str = "entity: Agreement\ndescription: A signed deal with a data partner.\nproperties:\n  agreement_id: { type: string, key: true, description: The agreement's id. }\n  signed_on: { type: date, description: The day it was signed. }\nsource: { connection: acme_warehouse, table: agreements, key: agreement_id }\n";
const PARTNER: &str = "entity: Partner\ndescription: A data partner.\nproperties:\n  partner_id: { type: string, key: true, description: The partner's key. }\n  name: { type: string, description: Its name. }\ninstances:\n  - { partner_id: globex, name: Globex }\n  - { partner_id: initech, name: Initech }\n";
const WAREHOUSE: &str = "connection: acme_warehouse\nkind: bigquery\nproject: acme-data\ndataset: partnerships\ndescription: Acme's warehouse.\n";
const QUESTIONS: &str = "questions:\n  - question: agreements_signed\n    asks: How many agreements did each partner sign this quarter?\n    answer: Count every Agreement by its partner, for those whose signed_on falls in this quarter, most first.\n    uses: [Agreement.signed_on, Partner]\n    run: { connection: acme_warehouse, sql: \"select partner_id, count(*) from agreements group by partner_id\" }\n";

fn acme(tag: &str, preview: bool) -> Space {
    let manifest = if preview { "name: acme\nformat: 5\npreview: [known-questions]\n" } else { "name: acme\nformat: 5\n" };
    Space::new(tag, &[("ontology.yaml", manifest), ("sources/warehouse.yaml", WAREHOUSE), ("entities/agreement.yaml", AGREEMENT), ("entities/partner.yaml", PARTNER), ("logic/questions.yaml", QUESTIONS)])
}

#[test]
fn the_preview_is_listed_and_its_file_needs_it() {
    let sp = acme("listed", true);
    let out = bin().args(["preview", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(said.contains("known-questions@1") && said.contains("since 0.4.22"), "{}", said);
    assert!(!diags(&sp.0).iter().any(|d| d["level"] == "error"), "{:?}", diags(&sp.0));
    let off = acme("off", false);
    let e: Vec<String> = diags(&off.0).into_iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap(), d["message"].as_str().unwrap())).collect();
    assert_eq!(e, vec!["E037 known question agreements_signed is a preview. Turn it on with `lorefile preview on known-questions`, or take the file out."]);
}

#[test]
fn any_ai_is_told_to_ask_first_and_can_answer_answers_over_stdio() {
    let sp = acme("stdio", true);
    let replies = talk(
        &sp.0,
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "can_answer", "arguments": { "question": "How many agreements did each partner sign this quarter?" } } }),
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "can_answer", "arguments": { "question": "what is our churn by partner?" } } }),
        ],
    );
    let words = replies[0]["result"]["instructions"].as_str().unwrap();
    assert!(words.contains("Before you answer a question about this business's numbers or rows, call `can_answer` with the user's question. Start your answer with its `say` sentence. When it says something is missing, tell the user what is missing instead of guessing."), "{}", words);
    let tool = replies[1]["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "can_answer").cloned().expect("can_answer is offered");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    let known: Json = serde_json::from_str(replies[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!((known["verdict"].as_str(), known["known"][0]["match"].as_str()), (Some("known"), Some("same")), "{}", known);
    assert_eq!(known["say"], "Known question, not reviewed. Nobody has accepted or checked this recipe.");
    let missing: Json = serde_json::from_str(replies[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(missing["verdict"], "partly", "{}", missing);
    assert_eq!(missing["missing"][0]["words"], json!(["churn"]));
}

/// `--tools core` and `--tools stable` don't offer `can_answer` (0.4.37 review, ontology S4): `summary` then names a
/// tool they have, `where_is`, and says the answer is not a checked one. Every tool: as before.
#[test]
fn summary_names_a_tool_the_caller_has() {
    let sp = acme("core", true);
    let summary = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "summary", "arguments": {} } });
    for set in ["core", "stable"] {
        let replies = talk_with(&sp.0, &["--tools", set], std::slice::from_ref(&summary));
        let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Known questions: 1 (0 checked). `can_answer`, which reads them, is not offered here: before you answer a question about numbers or rows, call `where_is` for where the rows live, and say your answer is not a checked one."), "{}: {}", set, text);
        assert!(!text.contains("call can_answer"), "{}: {}", set, text);
    }
    let replies = talk(&sp.0, &[summary]);
    let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Known questions: 1 (0 checked). Before you answer a question about numbers or rows, call can_answer."), "{}", text);
}

/// The example space of known questions (Acme, three questions, the preview on): it loads with no error, and
/// can_answer finds its questions by the words people use.
#[test]
fn the_example_space_loads_and_answers() {
    // a copy, so the server writes nothing into the repository's fixture
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/known-questions");
    let files: Vec<(String, String)> = ["ontology.yaml", "logic/questions.yaml", "sources/warehouse.yaml", "entities/agreement.yaml", "entities/agreement_issue.yaml", "entities/partner.yaml"].iter().map(|f| (f.to_string(), fs::read_to_string(from.join(f)).unwrap())).collect();
    let sp = Space::new("example", &files.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect::<Vec<_>>());
    let dir = sp.0.clone();
    let errors: Vec<Json> = diags(&dir).into_iter().filter(|d| d["level"] == "error").collect();
    assert!(errors.is_empty(), "{:?}", errors);
    let replies = talk(&dir, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "can_answer", "arguments": { "question": "what is stuck with our partners?" } } })]);
    let a: Json = serde_json::from_str(replies[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(a["known"][0]["name"], "open_issues_by_agreement", "{}", a);
}

// ---------------------------------------------------------------------------
// Steps (0.4.37, `specs/2026-12-24-mcp-sources.md`, Part 3): a recipe of several calls on MCP servers, in order,
// through the library. The made-up Acme runs forecasting studies for its customers on its platform's MCP.
// ---------------------------------------------------------------------------

const PLATFORM: &str = "connection: acme-platform\nkind: mcp\nserver: acme-platform\ndescription: \"Acme's platform: each customer's studies and their checks.\"\nurl: https://mcp.acme.example\nsign_in: each_person\nconnect: In your AI app add a connector with this address, then sign in with your own Acme account.\n";
const REPORTS: &str = "connection: acme-reports\nkind: mcp\nserver: acme-reports\ndescription: Acme's reports on each study.\n";
const STUDY: &str = "entity: Study\ndescription: One forecasting study the platform runs for a customer.\nproperties:\n  study_id: { type: string, key: true, description: The study's id on the platform. }\n  customer: { type: string, description: The customer's id on the platform. }\nsource: { connection: acme-platform, tool: list_studies, params: { customer: globex } }\n";
/// Three steps: two on the run's own server, the third on another.
const STEPS: &str = "      - tool: list_studies\n        params: { customer: \"{{customer}}\" }\n        keep: the newest study's study_id\n      - tool: get_study\n        params: { study_id: from step 1 }\n      - tool: get_report\n        connection: acme-reports\n        params: { study_id: from step 1 }\n        description: The 8-week accuracy check.\n";

/// The known question with these steps under `run`.
fn study_question(steps: &str) -> String {
    format!("questions:\n  - question: latest_study_and_trust\n    asks: Did a customer's latest study finish, and can we trust it?\n    params: {{ customer: \"The customer's id on the platform, like globex.\" }}\n    answer: Say when the newest study finished, its fit, and whether its accuracy check passed. If the check didn't pass, say it isn't ready for planning.\n    uses: [Study]\n    run:\n      connection: acme-platform\n      steps:\n{steps}    owner: Priya Shah\n")
}

fn platform(tag: &str, steps: &str) -> Space {
    let q = study_question(steps);
    Space::new(tag, &[("ontology.yaml", "name: acme\nformat: 5\npreview: [known-questions]\n"), ("sources/acme_platform.yaml", PLATFORM), ("sources/acme_reports.yaml", REPORTS), ("sources/warehouse.yaml", WAREHOUSE), ("entities/study.yaml", STUDY), ("logic/questions.yaml", &q)])
}

fn errors_of(space: &lorefile::Space) -> Vec<String> {
    let mut e: Vec<String> = space.validate().errors().map(|d| format!("{} {}", d.code, d.message)).collect();
    e.sort();
    e
}

#[test]
fn a_question_with_steps_is_given_numbered_each_with_how_to_connect() {
    let sp = platform("steps", STEPS);
    let space = lorefile::Space::load(&sp.0).unwrap();
    assert!(errors_of(&space).is_empty(), "{:?}", errors_of(&space));
    // copies before 0.4.37 refuse a questions file with steps, and W153 says so (0.4.37 review, engineer S3)
    let w153: Vec<String> = space.validate().warnings().filter(|d| d.code == "W153").map(|d| d.message.clone()).collect();
    assert!(w153.len() == 1 && w153[0].starts_with("preview `known-questions@1` is on") && w153[0].ends_with("copies older than 0.4.37 will not read this space"), "{:?}", w153);
    let a = space.tool("can_answer", json!({ "question": "Did a customer's latest study finish, and can we trust it?" })).unwrap();
    assert_eq!(a["known"][0]["name"], "latest_study_and_trust", "{}", a);
    let run = &a["known"][0]["run"];
    let steps = run["steps"].as_array().unwrap();
    let calls: Vec<(u64, &str, &str)> = steps.iter().map(|s| (s["n"].as_u64().unwrap(), s["tool"].as_str().unwrap(), s["connection"].as_str().unwrap())).collect();
    assert_eq!(calls, vec![(1, "list_studies", "acme-platform"), (2, "get_study", "acme-platform"), (3, "get_report", "acme-reports")]);
    assert_eq!((steps[0]["keep"].as_str(), steps[2]["description"].as_str()), (Some("the newest study's study_id"), Some("The 8-week accuracy check.")));
    assert_eq!(steps[1]["params"], json!({ "study_id": "from step 1" }));
    // each step carries its own server's connect block; the run has none of its own
    assert_eq!(steps[0]["connect"]["url"], "https://mcp.acme.example", "{}", steps[0]);
    assert!(steps[0]["connect"]["words"].as_str().unwrap().starts_with("If you don't have `acme-platform`, ask the person to connect it at https://mcp.acme.example and sign in as themselves."), "{}", steps[0]);
    assert_eq!(steps[1]["connect"], steps[0]["connect"]);
    assert!(steps[2]["connect"]["words"].as_str().unwrap().starts_with("If you don't have `acme-reports`, ask the person to connect the `acme-reports` MCP and sign in as themselves."), "{}", steps[2]);
    assert!(run.get("connect").is_none(), "{}", run);
    assert!(a["how"].as_str().unwrap().starts_with("Follow `run.steps` in order, calling each step's tool on its MCP server with your own login."), "{}", a);
    // "from step 1" is where a value comes from, never a value to send (0.4.37 review, ontology note 7)
    assert!(a["how"].as_str().unwrap().contains("a param that says `from step N` is a value you take from that step's answer, never the words themselves"), "{}", a);
    // describe (and the page, which draws it) gives the same steps
    let d = space.tool("describe", json!({ "name": "latest_study_and_trust" })).unwrap();
    assert_eq!(d["run"], *run, "{}", d);
}

#[test]
fn a_step_on_a_missing_source_a_warehouse_or_without_a_tool_is_an_error() {
    let bad = "      - tool: list_studies\n        connection: acme-crm\n      - tool: get_study\n        connection: acme_warehouse\n      - params: { study_id: \"{{customer}}\" }\n";
    let sp = platform("bad-steps", bad);
    let space = lorefile::Space::load(&sp.0).unwrap();
    assert_eq!(
        errors_of(&space),
        vec![
            "E008 known question latest_study_and_trust's step 1 uses unknown connection `acme-crm`. Name a source under `sources/`, or leave the step's `connection` out to call the run's.",
            "E012 known question latest_study_and_trust's step 2 runs on `acme_warehouse`, which is not an MCP source. Each step calls a tool on a `kind: mcp` source.",
            "E012 known question latest_study_and_trust's step 3 uses MCP source `acme-platform` but names no `tool`. Say which tool it calls.",
        ]
    );
}

#[test]
fn seven_steps_or_steps_beside_a_tool_are_refused() {
    let seven: String = (1..=7).map(|i| format!("      - tool: step_{i}\n        params: {{ customer: \"{{{{customer}}}}\" }}\n")).collect();
    let sp = platform("seven", &seven);
    let space = lorefile::Space::load(&sp.0).unwrap();
    assert_eq!(errors_of(&space), vec!["E046 known question latest_study_and_trust's `run` has 7 steps, and a known question has 6 at most. Join some, or split it into two known questions."]);
    let sp = platform("beside", STEPS);
    fs::write(sp.0.join("logic/questions.yaml"), study_question(STEPS).replace("      connection: acme-platform\n      steps:", "      connection: acme-platform\n      tool: list_studies\n      steps:")).unwrap();
    let space = lorefile::Space::load(&sp.0).unwrap();
    assert_eq!(errors_of(&space), vec!["E046 known question latest_study_and_trust's `run` has `steps` and also `tool`. Keep one: the steps, each with its own `tool` and `params`, or a single query or tool."]);
}

#[test]
fn add_question_and_set_question_take_steps_and_refuse_a_bad_one() {
    let sp = platform("ops", STEPS);
    let space = lorefile::Space::load(&sp.0).unwrap();
    let add = |run: Json| json!({ "op": "add_question", "question": "study_fit", "asks": "How well does a customer's newest study fit?", "answer": "Give the newest study's fit (R², MAPE) from its diagnostics, and say when it finished.", "uses": ["Study"], "run": run });
    let steps = json!([{ "tool": "list_studies", "params": { "customer": "globex" }, "keep": "the newest study's study_id" }, { "tool": "get_diagnostics", "params": { "study_id": "from step 1" } }]);
    let p = space.plan(&lorefile::Change::ops([add(json!({ "connection": "acme-platform", "steps": steps }))])).unwrap();
    assert!(p.ok, "{:?}", p.diagnostics);
    let after = &p.files[0].after;
    assert!(after.contains("question: study_fit") && after.contains("tool: get_diagnostics") && after.contains("keep: the newest study's study_id"), "{}", after);
    let seven: Vec<Json> = (1..=7).map(|i| json!({ "tool": format!("step_{i}") })).collect();
    for (run, says) in [
        (json!({ "connection": "acme-platform", "steps": seven }), "this known question's `run` has 7 steps, and a known question has 6 at most."),
        (json!({ "connection": "acme-platform", "tool": "list_studies", "steps": steps }), "this known question's `run` has `steps` and also `tool`. Keep one"),
        (json!({ "connection": "acme-platform", "steps": [{ "tool": "list_studies", "connection": "acme-crm" }] }), "this known question's step 1 uses unknown connection `acme-crm`."),
        (json!({ "connection": "acme-platform", "steps": [{ "tool": "list_studies", "connection": "acme_warehouse" }] }), "this known question's step 1 runs on `acme_warehouse`, which is not an MCP source."),
        (json!({ "connection": "acme-platform", "steps": [{ "params": { "customer": "globex" } }] }), "this known question's step 1 uses MCP source `acme-platform` but names no `tool`."),
        (json!({ "connection": "acme-platform", "steps": [{ "tool": "list_studies", "args": { "customer": "globex" } }] }), "`run` is {connection, sql}, {connection, tool, params} or {connection, steps: [{tool, params, keep}]}"),
    ] {
        let e = space.plan(&lorefile::Change::ops([add(run)])).err().unwrap().to_string();
        assert!(e.contains(says), "{} / {}", says, e);
    }
    // set_question takes steps too: a change to the recipe, which ends a check
    let p = space.plan(&lorefile::Change::ops([json!({ "op": "set_question", "question": "latest_study_and_trust", "run": { "connection": "acme-platform", "steps": steps } })])).unwrap();
    assert!(p.summary.contains("changed run of known question latest_study_and_trust (its recipe: a check of it ends)"), "{}", p.summary);
    let e = space.plan(&lorefile::Change::ops([json!({ "op": "set_question", "question": "latest_study_and_trust", "run": { "connection": "acme-platform", "steps": [{ "tool": "x", "connection": "acme-crm" }] } })])).err().unwrap().to_string();
    assert!(e.contains("step 1 uses unknown connection `acme-crm`"), "{}", e);
}

#[test]
fn a_question_without_steps_answers_as_before() {
    let sp = acme("no-steps", true);
    let space = lorefile::Space::load(&sp.0).unwrap();
    assert!(errors_of(&space).is_empty(), "{:?}", errors_of(&space));
    assert!(space.validate().warnings().any(|d| d.code == "W153" && d.message.ends_with("copies older than 0.4.22 will not read this space")), "{:?}", space.validate().diagnostics());
    let a = space.tool("can_answer", json!({ "question": "How many agreements did each partner sign this quarter?" })).unwrap();
    assert_eq!(a["known"][0]["run"], json!({ "connection": "acme_warehouse", "sql": "select partner_id, count(*) from agreements group by partner_id" }), "{}", a);
    assert_eq!(a["how"], "Run `run` with your own login for acme_warehouse. Change nothing in it. Start with the `say` sentence: this recipe is not a checked answer.");
    let d = space.tool("describe", json!({ "name": "agreements_signed" })).unwrap();
    assert_eq!(d["run"], a["known"][0]["run"]);
}
