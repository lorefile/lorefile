//! `learn_run` (0.3.6, #11; specs/2026-12-02-format-4-agent-features.md, Step C), end to end: an agent's
//! step log and claims in, one proposal out that always waits for a person, the step text only in the
//! proposal's record, and "Leave out" on the review screen.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// `lorefile serve` on a port of this test's own, stopped when dropped.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-auth", "--no-examples", "--allow-edit", "--no-commit-edits"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, body: &str) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nContent-Length: {}\r\n\r\n{}", method, path, port, body.len(), body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, serde_json::from_str(body).unwrap_or(Json::Null))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-run-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// A newsletter space: a Draft, a Subscriber list, and the action that sends.
fn newsletter(name: &str) -> PathBuf {
    let d = scratch(name);
    let files = [
        ("ontology.yaml", "name: newsletter\nversion: 0.1.0\nformat: 5\ndescription: A weekly newsletter.\n"),
        ("types/draft.yaml", "entity: Draft\ndescription: A newsletter being written.\nproperties:\n  draft_id: { type: string, key: true }\n  list_size: integer\n"),
        // a comment that must survive set_approval
        ("actions/send_newsletter.yaml", "# who may send, and when\naction: send_newsletter\ndescription: Send the week's newsletter.\ninputs:\n  draft: Draft\napprovals: [{ by: Editor }]\n"),
        ("actions/publish_post.yaml", "action: publish_post\ndescription: Publish a post.\ninputs:\n  draft: Draft\n"),
    ];
    for (rel, text) in files {
        let p = d.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

/// The spec's example call, with `answers` when given.
fn example(answers: Option<Json>) -> Json {
    let mut j = json!({
        "run_name": "weekly newsletter, 5 Dec",
        "run_at": "2026-11-28",
        "steps": [
            { "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" },
            { "n": 22, "action": "observe", "result": "Draft saved automatically (every 30s)" },
            { "n": 30, "action": "observe", "result": "Nothing cites this step, so it is never kept" }
        ],
        "claims": [
            { "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "draft.list_size <= 500", "severity": "block", "rationale": "Big sends go to the manager first.", "evidence_step": 14 },
            { "op": "set_type_description", "type": "Draft", "text": "A newsletter being written. It autosaves every 30 seconds.", "evidence_step": 22 }
        ],
        "reason": "Learned during the weekly newsletter run."
    });
    if let Some(a) = answers {
        j["answers"] = a;
    }
    j
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text))
}

fn yaml_text(dir: &Path) -> String {
    let mut out = String::new();
    for e in walk(dir) {
        if e.extension().and_then(|x| x.to_str()) == Some("yaml") && !e.to_string_lossy().contains("/.lorefile/") {
            out.push_str(&fs::read_to_string(&e).unwrap());
        }
    }
    out
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

fn proposal(dir: &Path, id: &str) -> Json {
    let p = dir.join(".lorefile/proposals").join(format!("{}.json", id));
    json_of(&fs::read_to_string(&p).unwrap_or_else(|_| panic!("no {}", p.display())))
}

#[test]
fn without_answers_nothing_is_saved_and_the_questions_come_back() {
    let d = newsletter("dry");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let j = json_of(&a.tool("learn_run", example(None)));
    assert_eq!(j["saved"], false, "{}", j);
    assert_eq!(j["would_save"].as_array().map(|w| w.len()), Some(2), "{}", j);
    assert_eq!(j["questions"].as_array().map(|q| q.len()), Some(2), "{}", j);
    assert!(j["next"].as_str().unwrap().starts_with("Nothing was saved"), "{}", j);
    assert!(!d.join(".lorefile/proposals").exists() || fs::read_dir(d.join(".lorefile/proposals")).unwrap().count() == 0);
}

#[test]
fn with_answers_one_proposal_waits_with_each_claim_pointing_at_its_step() {
    let d = newsletter("saved");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let j = json_of(&a.tool("learn_run", example(Some(json!({ "by": "Sam", "confirmed": [1] })))));
    assert_eq!(j["saved"], true, "{}", j);
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", j)).to_string();
    assert_eq!(j["claims"].as_array().map(|c| c.len()), Some(2), "{}", j);
    // queued, not written, even with edits allowed
    assert!(!yaml_text(&d).contains("Large lists need approval"));
    // the record keeps only the cited steps; the proposal's files carry the pointers
    let p = proposal(&d, &id);
    let rec = p.to_string();
    assert!(rec.contains("Refused: lists over 500 need approval"), "{}", rec);
    assert!(!rec.contains("Nothing cites this step"), "an uncited step was kept: {}", rec);
    let files = p["files"].to_string() + p["content"].as_str().unwrap_or("");
    assert!(files.contains("weekly newsletter, 5 Dec#14") && files.contains("weekly newsletter, 5 Dec#22"), "{}", files);
    assert!(!files.contains("Refused: lists over 500"), "step text in a file: {}", files);
    // Accept on the page, then no step text in any YAML file, and the decision is there
    drop(a);
    let _srv = serve(&d, 7661);
    let (status, rv) = http(7661, "GET", &format!("/api/proposals/{}/review", id), "");
    assert_eq!(status, 200, "{}", rv);
    let run = &rv["run"];
    assert_eq!(run["by"], "Sam", "{}", rv);
    assert_eq!(run["claims"][0]["steps"][0]["result"], "Refused: lists over 500 need approval", "{}", rv);
    assert_eq!(run["claims"][0]["yes"], "The agent says Sam said yes to this in the chat.", "{}", rv);
    // Priya accepts Sam's run: who said yes in the chat stays Sam (0.4.4 review, S2)
    let (status, ok) = http(7661, "POST", "/api/proposals/accept", &json!({ "id": id, "by": "Priya", "seen": rv["fingerprint"] }).to_string());
    assert_eq!(status, 200, "{}", ok);
    let all = yaml_text(&d);
    assert!(all.contains("kind: run") && all.contains("weekly newsletter, 5 Dec#14") && all.contains("weekly newsletter, 5 Dec#22"), "{}", all);
    assert!(all.contains("Large lists need approval") && all.contains("It autosaves every 30 seconds."), "{}", all);
    assert!(!all.contains("Refused: lists over 500"), "{}", all);
    // #67: each statement is the claim's words; who reported it, where the person said yes and the
    // Accept day are facts beside it, and `at` is the run's day
    assert!(!all.contains("said yes in the chat") && !all.contains("The run was on"), "{}", all);
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    for (file, confirmed) in [("constraints", "chat"), ("types/draft.yaml", "none")] {
        let text: String = walk(&d).into_iter().filter(|p| p.to_string_lossy().contains(file)).map(|p| fs::read_to_string(p).unwrap()).collect();
        assert!(text.contains(&format!("confirmed_in: {}", confirmed)) && text.contains("reported_by: agent"), "{}: {}", file, text);
        assert_eq!(text.contains("confirmed_by: Sam"), confirmed == "chat", "{}: {}", file, text);
        assert!(text.contains("by: Priya"), "{}: {}", file, text);
        assert!(text.contains(&format!("accepted_on: {}", today)) || text.contains(&format!("accepted_on: '{}'", today)), "{}: {}", file, text);
        assert!(text.contains("at: 2026-11-28") || text.contains("at: '2026-11-28'"), "{}: {}", file, text);
    }
    // describe and list say the facts in words
    let (_, draft) = http(7661, "GET", "/api/describe?name=Draft", "");
    let words = draft["decided"][0]["words"].as_str().unwrap_or("");
    assert_eq!(words, format!("Reported by an agent · not confirmed · run 28 Nov. Accepted by Priya, {}.", chrono::Utc::now().format("%-d %b")), "{}", draft);
    // `run` is a known decision source kind in format 5: no W139 (0.3.6, on format 4, said it was
    // kept as written and expected)
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--json", "validate", "--no-examples", "--dir"]).arg(&d).output().unwrap();
    let v: Json = serde_json::from_slice(&out.stdout).unwrap();
    let diags = v["diagnostics"].as_array().cloned().unwrap_or_default();
    // the space validates with no warning at all
    assert_eq!(v["ok"], true, "{}", v);
    assert!(diags.is_empty(), "{:?}", diags);
}

#[test]
fn a_decision_a_person_writes_on_the_page_says_so_and_a_person_may_edit_the_facts() {
    // #67: the page's edit route stamps a person's decision; a person may change the facts by hand
    let d = newsletter("page-decision");
    let _srv = serve(&d, 8461);
    let (status, r) = http(8461, "POST", "/api/patch", &json!({ "op": "add_decision", "kind": "entity", "name": "Draft", "decided": { "id": "D-9", "by": "Sam", "at": "2026-12-02", "statement": "Drafts stay for 30 days." }, "by": "Sam" }).to_string());
    assert_eq!(status, 200, "{}", r);
    let draft = fs::read_to_string(d.join("types/draft.yaml")).unwrap();
    assert!(draft.contains("reported_by: person") && draft.contains("confirmed_in: page"), "{}", draft);
    assert!(draft.contains("statement: Drafts stay for 30 days."), "{}", draft);
    assert!(draft.contains("at: 2026-12-02") || draft.contains("at: '2026-12-02'"), "{}", draft);
    let (_, j) = http(8461, "GET", "/api/describe?name=Draft", "");
    assert_eq!(j["decided"][0]["words"], "Reported by a person · confirmed on the page.", "{}", j);
    // a person's own set_extra on one of Lorefile's names is an edit like any other
    let (status, r) = http(8461, "POST", "/api/patch", &json!({ "op": "set_extra", "kind": "decision", "name": "D-9", "key": "confirmed_in", "value": "chat", "by": "Sam" }).to_string());
    assert_eq!(status, 200, "{}", r);
    assert!(fs::read_to_string(d.join("types/draft.yaml")).unwrap().contains("confirmed_in: chat"));
}

#[test]
fn leave_out_one_claim_and_accept_writes_the_other_and_one_another_needs_is_refused() {
    let d = newsletter("leave");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    // claim 1 adds an action, claim 2 a guardrail on it, claim 3 a description
    let call = json!({
        "run_name": "launch, 6 Dec", "run_at": "2026-11-29",
        "steps": [
            { "n": 3, "action": "observe", "result": "There is a Schedule button beside Send" },
            { "n": 4, "action": "schedule_newsletter", "result": "Refused: scheduling needs a subject line" },
            { "n": 5, "action": "observe", "result": "Drafts keep their list size" }
        ],
        "claims": [
            { "op": "add_action", "action": "schedule_newsletter", "description": "Schedule the newsletter for later.", "inputs": { "draft": "Draft" }, "evidence_step": 3 },
            { "op": "add_constraint", "applies_to": "schedule_newsletter", "name": "Scheduling needs a size", "rule": "draft.list_size > 0", "severity": "warn", "evidence_step": 4 },
            { "op": "set_property_description", "type": "Draft", "property": "list_size", "text": "How many people the newsletter goes to.", "evidence_step": 5 }
        ],
        "answers": { "by": "Sam", "confirmed": [] }
    });
    let j = json_of(&a.tool("learn_run", call));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    drop(a);
    let _srv = serve(&d, 7662);
    let (status, rv) = http(7662, "GET", &format!("/api/proposals/{}/review", id), "");
    assert_eq!(status, 200, "{}", rv);
    assert_eq!(rv["run"]["leave_out"], true, "{}", rv);
    // leaving out the action its guardrail needs is refused, naming both
    let (status, no) = http(7662, "POST", "/api/proposals/accept", &json!({ "id": id, "by": "Sam", "leave_out": [1] }).to_string());
    assert_eq!(status, 409, "{}", no);
    assert!(no["error"].as_str().unwrap_or("").contains("needs claim 1"), "{}", no);
    // leaving out the description: the action and its guardrail are written, the description is not
    let (status, ok) = http(7662, "POST", "/api/proposals/accept", &json!({ "id": id, "by": "Sam", "leave_out": [3] }).to_string());
    assert_eq!(status, 200, "{}", ok);
    let all = yaml_text(&d);
    assert!(all.contains("schedule_newsletter") && all.contains("Scheduling needs a size"), "{}", all);
    assert!(!all.contains("How many people the newsletter goes to."), "{}", all);
    let (_, after) = http(7662, "GET", &format!("/api/proposals/{}/review", id), "");
    assert_eq!(after["run"]["left_out"], json!([3]), "{}", after);
}

#[test]
fn a_claim_without_its_step_is_refused_and_the_other_still_saves() {
    let d = newsletter("refused");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["claims"][0]["evidence_step"] = json!(99);
    let j = json_of(&a.tool("learn_run", call));
    assert_eq!(j["refused"].as_array().map(|r| r.len()), Some(1), "{}", j);
    assert_eq!(j["claims"].as_array().map(|c| c.len()), Some(1), "{}", j);
    assert_eq!(j["saved"], true, "{}", j);
}

#[test]
fn a_blocking_guardrail_needs_the_users_yes_and_the_run_needs_a_person() {
    let d = newsletter("yes");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    // not confirmed: the guardrail is not saved and the answer says to ask; the description still saves
    let j = json_of(&a.tool("learn_run", example(Some(json!({ "by": "Sam", "confirmed": [] })))));
    assert_eq!(j["claims"].as_array().map(|c| c.len()), Some(1), "{}", j);
    assert!(j.to_string().contains("ask"), "{}", j);
    // no person, or an agent: nothing saved
    for answers in [json!({ "confirmed": [1] }), json!({ "by": "Claude", "confirmed": [1] })] {
        let d = newsletter("who");
        let mut a = Agent::start_with(&d, &["--allow-edit"]);
        let j = json_of(&a.tool("learn_run", example(Some(answers.clone()))));
        assert_eq!(j["saved"], false, "{} {}", answers, j);
        assert!(j["questions"].to_string().contains("Who was this run for"), "{}", j);
    }
}

#[test]
fn what_a_step_or_a_claim_may_not_hold() {
    let d = newsletter("texts");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["steps"][1]["result"] = json!("Saved, see https://mail.example/drafts/1");
    let (text, error) = a.call("learn_run", call);
    assert!(error && !text.contains("mail.example"), "{}", text);
    // nine words copied from a step, or a phone-length number: that claim is refused
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["steps"][1]["result"] = json!("the draft was saved automatically every thirty seconds by the editor");
    call["claims"][1]["text"] = json!("The draft was saved automatically every thirty seconds by the editor.");
    let j = json_of(&a.tool("learn_run", call));
    assert!(j["refused"].to_string().contains("\"n\":2"), "{}", j);
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["claims"][1]["text"] = json!("Call 5551234567 to unlock drafts.");
    let j = json_of(&a.tool("learn_run", call));
    assert!(j["refused"].to_string().contains("\"n\":2"), "{}", j);
    // a recipe change is not something a run teaches
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["claims"][1] = json!({ "op": "add_metric", "metric": "opens", "evidence_step": 22 });
    let j = json_of(&a.tool("learn_run", call));
    assert!(j["refused"].to_string().contains("propose_patch"), "{}", j);
}

#[test]
fn the_same_run_twice_is_queued_once_and_a_changed_one_replaces_it() {
    let d = newsletter("twice");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let first = json_of(&a.tool("learn_run", example(Some(json!({ "by": "Sam", "confirmed": [1] })))));
    let again = json_of(&a.tool("learn_run", example(Some(json!({ "by": "Sam", "confirmed": [1] })))));
    assert_eq!(first["queued"], again["queued"], "{} {}", first, again);
    let mut changed = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    changed["claims"][1]["text"] = json!("A newsletter being written; it autosaves.");
    let third = json_of(&a.tool("learn_run", changed));
    assert_ne!(third["queued"], first["queued"], "{}", third);
    assert_eq!(third["replaced"], first["queued"], "{}", third);
}

#[test]
fn a_claim_already_true_is_already_known() {
    let d = newsletter("known");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let mut call = example(Some(json!({ "by": "Sam", "confirmed": [1] })));
    call["claims"][1]["text"] = json!("A newsletter being written.");
    let j = json_of(&a.tool("learn_run", call));
    assert_eq!(j["already_known"].as_array().map(|k| k.len()), Some(1), "{}", j);
}

#[test]
fn it_is_refused_on_a_shipped_example() {
    let d = newsletter("shipped");
    let mut a = Agent::start_args(&["--allow-edit".to_string(), "--dir".to_string(), d.display().to_string()]);
    let call = json!({ "space": "@ecommerce", "run_name": "r", "run_at": "2026-11-28", "steps": [{ "n": 1, "action": "observe", "result": "Orders list loads." }], "claims": [{ "op": "set_type_description", "type": "Order", "text": "One checkout.", "evidence_step": 1 }], "answers": { "by": "Sam", "confirmed": [] } });
    let (text, error) = a.call("learn_run", call);
    assert!(error, "{}", text);
}

/// A copy of tests/fixtures/newsletter-layout (comments, blank lines, a folded description, flow
/// lists, two actions in one file) in a scratch folder of its own.
fn layout(name: &str) -> PathBuf {
    let d = scratch(name);
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/newsletter-layout");
    for e in walk(&from) {
        let to = d.join(e.strip_prefix(&from).unwrap());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&e, &to).unwrap();
    }
    d
}

/// The lines of `after` that differ from `before`'s, as (removed, added).
fn changed_lines(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let b: Vec<&str> = before.lines().collect();
    let a: Vec<&str> = after.lines().collect();
    let removed = b.iter().filter(|l| !a.contains(l)).map(|l| l.to_string()).collect();
    let added = a.iter().filter(|l| !b.contains(l)).map(|l| l.to_string()).collect();
    (removed, added)
}

#[test]
fn set_approval_changes_only_the_approval_line_and_keeps_the_comments() {
    let d = layout("approval");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let planned = |a: &mut Agent, action: &str, who: &str, file: &str| -> (String, String) {
        let before = fs::read_to_string(d.join(file)).unwrap();
        let j = json_of(&a.tool("propose_patch", json!({ "op": "set_approval", "action": action, "requires_approval_from": who, "reason": "The manager approves now." })));
        // it always waits for a person, even with edits allowed (0.3.6 review, M2)
        assert_eq!(j["written"], false, "{}", j);
        let p = proposal(&d, j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)));
        (before, p["content"].as_str().unwrap_or("").to_string())
    };
    // an approver with an inline comment, among comments, blank lines and a folded description
    let (before, after) = planned(&mut a, "send_newsletter", "Store manager", "actions/send_newsletter.yaml");
    // the moved fixture writes its one entry as a block list; set_approval writes the entry on one line
    assert_eq!(changed_lines(&before, &after), (vec!["approvals:   # was: Owner".to_string(), "  - by: \"Editor\"".to_string()], vec!["approvals: [{ by: Store manager }]   # was: Owner".to_string()]), "{}", after);
    // an action with no approver yet: one line added, nothing else
    let (before, after) = planned(&mut a, "publish_post", "Editor", "actions/publish_post.yaml");
    let (removed, added) = changed_lines(&before, &after);
    assert!(removed.is_empty() && added == vec!["approvals: [{ by: Editor }]".to_string()], "{:?} {:?}\n{}", removed, added, after);
    // one action of two in a file: the other action's lines and comments stay
    let (before, after) = planned(&mut a, "archive_draft", "Owner", "actions/multi.yaml");
    assert_eq!(changed_lines(&before, &after), (vec!["    approvals:   # one".to_string(), "      - by: Editor".to_string()], vec!["    approvals: [{ by: Owner }]   # one".to_string()]), "{}", after);
    // a folded approver (`>` over two lines) becomes one line, and nothing else moves (re-check P2)
    let (before, after) = planned(&mut a, "delete_draft", "Store manager", "actions/multi.yaml");
    assert_eq!(changed_lines(&before, &after), (vec!["    approvals:".to_string(), "      - by: >".to_string(), "          Editor,".to_string(), "          then Owner".to_string()], vec!["    approvals: [{ by: Store manager }]".to_string()]), "{}", after);
    // a value that isn't words is refused, never read as nobody
    let (text, error) = a.call("propose_patch", json!({ "op": "set_approval", "action": "send_newsletter", "requires_approval_from": ["a", "b"] }));
    assert!(error && text.contains("written as words"), "{}", text);
}

#[test]
fn a_learned_set_approval_accepted_on_the_page_changes_one_line_and_adds_its_decision() {
    // re-check P2: the run's claim carries a decision, and recording it must not rewrite the action
    let d = layout("learned-approval");
    let before = fs::read_to_string(d.join("actions/send_newsletter.yaml")).unwrap();
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let call = json!({
        "run_name": "approval run", "run_at": "2026-11-28",
        "steps": [{ "n": 3, "action": "send_newsletter", "result": "Refused: the store manager approves sends now" }],
        "claims": [{ "op": "set_approval", "action": "send_newsletter", "requires_approval_from": "Store manager", "evidence_step": 3 }],
        "answers": { "by": "Sam", "confirmed": [1] }
    });
    let j = json_of(&a.tool("learn_run", call));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    drop(a);
    let _srv = serve(&d, 7669);
    let (status, rv) = http(7669, "GET", &format!("/api/proposals/{}/review", id), "");
    assert_eq!(status, 200, "{}", rv);
    let (status, ok) = http(7669, "POST", "/api/proposals/accept", &json!({ "id": id, "by": "Priya", "seen": rv["fingerprint"] }).to_string());
    assert_eq!(status, 200, "{}", ok);
    let after = fs::read_to_string(d.join("actions/send_newsletter.yaml")).unwrap();
    let (removed, added) = changed_lines(&before, &after);
    assert_eq!(removed, vec!["approvals:   # was: Owner".to_string(), "  - by: \"Editor\"".to_string()], "{}", after);
    assert_eq!(added.first().map(|s| s.as_str()), Some("approvals: [{ by: Store manager }]   # was: Owner"), "{}", after);
    assert!(added[1..].iter().all(|l| l.starts_with("decided:") || l.starts_with("- ") || l.starts_with("  ")), "only the decision is added: {:?}", added);
    for kept in ["# who may send, and when", "# the approver changed in March", "draft:   Draft     # the one being sent", "side_effects: Mail goes out.   # cannot be undone", "tags: [ mail,   weekly ]", "description: >"] {
        assert!(after.contains(kept), "{} was lost:\n{}", kept, after);
    }
}

#[test]
fn a_learned_note_on_an_indented_list_adds_its_line_and_moves_no_other() {
    // #63: accepting a run's "add a note" used to write `sources/social.yaml` again with its
    // `notes:` flush left, so the diff showed the whole list as changed and hid the new line
    let d = scratch("note-indent");
    let social = "connection: social\nkind: website\ndescription: The brand's page.\nurl: https://social.example\nnotes:\n  - The account switcher is the avatar, top right.\n";
    for (rel, text) in [("ontology.yaml", "name: brand\nversion: 0.1.0\nformat: 5\ndescription: A brand's pages.\n"), ("sources/social.yaml", social)] {
        let p = d.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let call = json!({
        "run_name": "posting run", "run_at": "2026-11-28",
        "steps": [{ "n": 22, "action": "observe", "result": "New posts start in Drafts" }],
        "claims": [{ "op": "add_site_note", "connection": "social", "note": "New posts start in Drafts.", "evidence_step": 22 }],
        // a site note changes what agents may do, so the user said yes to it in the chat
        "answers": { "by": "Sam", "confirmed": [1] }
    });
    let j = json_of(&a.tool("learn_run", call));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    drop(a);
    let _srv = serve(&d, 7663);
    let (status, rv) = http(7663, "GET", &format!("/api/proposals/{}/review", id), "");
    assert_eq!(status, 200, "{}", rv);
    let (status, ok) = http(7663, "POST", "/api/proposals/accept", &json!({ "id": id, "by": "Sam", "seen": rv["fingerprint"] }).to_string());
    assert_eq!(status, 200, "{}", ok);
    let after = fs::read_to_string(d.join("sources/social.yaml")).unwrap();
    let (removed, added) = changed_lines(social, &after);
    assert!(removed.is_empty(), "nothing moves: {:?}\n{}", removed, after);
    assert_eq!(added.first().map(|s| s.as_str()), Some("  - New posts start in Drafts."), "{}", after);
    // the run's decision follows, its list in under `decided:` as the file writes lists
    assert_eq!(added.get(1).map(|s| s.as_str()), Some("decided:"), "{}", after);
    assert!(added[2..].iter().all(|l| l.starts_with("  - ") || l.starts_with("    ")), "{:?}", added);
}
