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
    let mut child = bin().args(["mcp", "--no-examples", "--dir"]).arg(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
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
