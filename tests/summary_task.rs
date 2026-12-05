//! `summary` within a word budget and scoped to a task (0.3.6, #12; specs/2026-12-02-format-4-agent-features.md,
//! Step A), end to end: over MCP stdio and the CLI, on the shipped examples.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The `(412 of 500 words)` a budgeted answer's header states.
fn stated(text: &str) -> (usize, usize) {
    let head = text.lines().next().unwrap_or("");
    let open = head.rfind('(').unwrap_or_else(|| panic!("no count in the header: {}", head));
    let inner = &head[open + 1..head.rfind(')').unwrap()];
    let parts: Vec<&str> = inner.split_whitespace().collect();
    (parts[0].parse().unwrap(), parts[2].parse().unwrap())
}

fn folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for top in ["examples", "packs"] {
        for e in std::fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if p.join("ontology.yaml").is_file() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// A summary without its "History: kept by the repository at <folder>" line, and without trailing space.
fn without_history(text: &str) -> String {
    text.lines().filter(|l| !l.starts_with("History: ")).collect::<Vec<_>>().join("\n").trim_end().to_string()
}

#[test]
fn no_fixture_or_doc_holds_a_machine_path() {
    // a test fixture or a doc that names a folder on one machine fails everywhere else (0.3.6 re-check, C1)
    let mut found = Vec::new();
    let mut todo = vec![root().join("tests/fixtures"), root().join("docs")];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else if let Ok(t) = std::fs::read_to_string(&p) {
                if ["/Users/", "/private/tmp", "/var/folders/", "/home/runner"].iter().any(|m| t.contains(m)) {
                    found.push(p.display().to_string());
                }
            }
        }
    }
    for f in ["README.md", "CHANGELOG.md", "STABILITY.md"] {
        let t = std::fs::read_to_string(root().join(f)).unwrap();
        if ["/Users/", "/private/tmp", "/var/folders/"].iter().any(|m| t.contains(m)) {
            found.push(f.to_string());
        }
    }
    assert!(found.is_empty(), "a machine's path in: {:?}", found);
}

#[test]
fn with_no_new_argument_the_summary_is_what_it_was() {
    // the same text as Lorefile 0.3.6 gave for the same space written in format 4's spelling (saved
    // from its binary in tests/fixtures/summary-0.3.5, the folder 0.3.6 kept 0.3.5's answers in;
    // 1.0's examples name owners, not addresses; e-commerce's has 0.4.1's RT-005 added), with the
    // arguments absent or null;
    // ontology://summary unchanged
    for name in ["ecommerce", "supply-chain"] {
        let dir = root().join("examples").join(name);
        let mut a = Agent::start(&dir);
        let plain = a.summary(json!({}));
        // the History line names this checkout's folder, which differs on every machine: compared without it
        let was = std::fs::read_to_string(root().join("tests/fixtures/summary-0.3.5").join(format!("{}.md", name))).unwrap();
        assert_eq!(without_history(&plain), without_history(&was), "{}: the plain summary is not 0.3.6's", name);
        assert_eq!(plain, a.summary(json!({ "task": null, "max_words": null })), "{}", name);
        let r = a.rpc("resources/read", json!({ "uri": "ontology://summary" }));
        let res = r["result"]["contents"][0]["text"].as_str().unwrap_or("").to_string();
        assert!(!res.contains("short summary") && !res.contains(" · for: "), "{}", res);
    }
}

#[test]
fn a_blank_task_or_one_that_isnt_words_is_refused_not_ignored() {
    let dir = root().join("examples/ecommerce");
    let mut a = Agent::start(&dir);
    for task in [json!(""), json!("   "), json!(123), json!(["refund"])] {
        let (text, error) = a.call("summary", json!({ "task": task }));
        assert!(error, "{}: {}", task, text);
    }
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["summary", "--task", "", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
    assert!(!out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    // a control or text-direction character in the task is never echoed back
    let text = a.summary(json!({ "task": "refund\u{202E}\u{0} an order", "max_words": 200 }));
    assert!(!text.contains('\u{202E}') && !text.contains('\u{0}'), "{:?}", text.lines().next());
}

#[test]
fn refund_an_order_names_the_action_its_approver_and_its_blocking_rules() {
    let dir = root().join("examples/ecommerce");
    let mut a = Agent::start(&dir);
    let text = a.summary(json!({ "task": "refund an order", "max_words": 500 }));
    assert!(text.starts_with("# ") && text.lines().next().unwrap().contains("for: \"refund an order\""), "{}", text);
    assert!(text.contains("refund_order"), "{}", text);
    assert!(text.contains("Support Lead"), "the approver: {}", text);
    let (said, max) = stated(&text);
    assert_eq!((said, max), (words(&text), 500), "{}", text);
    // each blocking guardrail its check runs is named, or counted with the call that lists them
    let (rules, _) = a.call("constraints_for", json!({ "name": "refund_order" }));
    let j: Json = serde_json::from_str(&rules).unwrap();
    let blocking: Vec<String> = j["constraints"].as_array().unwrap().iter().filter(|c| c["severity"] == "block").map(|c| c["id"].as_str().unwrap().to_string()).collect();
    assert!(!blocking.is_empty());
    assert!(blocking.iter().all(|id| text.contains(id.as_str())) || text.contains("constraints_for(\"refund_order\")"), "{:?}\n{}", blocking, text);
    // nothing about marketing measurement
    for metric in ["roas", "cac", "ad_spend"] {
        assert!(!text.to_lowercase().contains(metric), "{} in {}", metric, text);
    }
}

#[test]
fn the_answer_never_passes_the_budget_on_any_shipped_space() {
    for dir in folders() {
        let mut a = Agent::start(&dir);
        for max in [100, 300, 600, 2000] {
            for args in [json!({ "max_words": max }), json!({ "task": "change an order", "max_words": max })] {
                let text = a.summary(args.clone());
                let (said, of) = stated(&text);
                assert_eq!(of, max, "{} {}", dir.display(), args);
                assert_eq!(said, words(&text), "{} {}: the header's count is the real count\n{}", dir.display(), args, text);
                assert!(said <= max, "{} {}: {} words\n{}", dir.display(), args, said, text);
            }
        }
    }
}

#[test]
fn a_task_alone_gets_600_words_and_one_with_no_hit_says_so() {
    let dir = root().join("examples/ecommerce");
    let mut a = Agent::start(&dir);
    let text = a.summary(json!({ "task": "refund an order" }));
    assert_eq!(stated(&text).1, 600, "{}", text);
    let none = a.summary(json!({ "task": "juggle penguins", "max_words": 300 }));
    assert!(none.lines().nth(1).unwrap_or("").starts_with("Nothing here matches \"juggle penguins\""), "{}", none);
    assert!(words(&none) <= 300, "{}", none);
}

#[test]
fn under_100_words_answers_compact_and_an_area_scopes_the_task() {
    let dir = root().join("examples/ecommerce");
    let mut a = Agent::start(&dir);
    // under 100 words answers, compact (#37); under 40 is answered as 40
    let (text, error) = a.call("summary", json!({ "task": "refund an order", "max_words": 50 }));
    assert!(!error, "{}", text);
    assert!(text.lines().next().unwrap().ends_with(" of 50 words)"), "{}", text);
    let (text, error) = a.call("summary", json!({ "max_words": 39 }));
    assert!(!error && text.lines().next().unwrap().ends_with(" of 40 words, the least)"), "{}", text);
    for bad in [json!("forty"), json!(-1)] {
        let (text, error) = a.call("summary", json!({ "max_words": bad }));
        assert!(error && text == "max_words is a whole number of words", "{}: {}", bad, text);
    }
    let (text, error) = a.call("summary", json!({ "area": "Nowhere", "task": "refund" }));
    assert!(error, "{}", text);
}

#[test]
fn the_cli_prints_what_the_tool_answers() {
    let dir = root().join("examples/ecommerce");
    let mut a = Agent::start(&dir);
    for (task, max) in [(Some("refund an order"), Some(300)), (None, Some(200)), (Some("refund an order"), None)] {
        let mut args = json!({});
        let mut cli: Vec<String> = vec!["summary".into()];
        if let Some(t) = task {
            args["task"] = json!(t);
            cli.extend(["--task".into(), t.to_string()]);
        }
        if let Some(m) = max {
            args["max_words"] = json!(m);
            cli.extend(["--max-words".into(), m.to_string()]);
        }
        let tool = a.summary(args);
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&cli).args(["--no-examples", "--dir"]).arg(&dir).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), tool.trim_end(), "{:?}", cli);
    }
    // under 100 words answers (#37), and the tool says the same
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["summary", "--max-words", "50", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(printed.lines().next().unwrap().ends_with(" of 50 words)"), "{}", printed);
    assert_eq!(printed.trim_end(), a.summary(json!({ "max_words": 50 })).trim_end());
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["summary", "--max-words", "10", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).lines().next().unwrap().ends_with(" of 40 words, the least)"));
}
