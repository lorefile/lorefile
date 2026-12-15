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

/// 0.4.20's "At a glance: …" paragraph under the title (the counts a chat card draws), which 0.3.6 had not.
fn without_glance(text: &str) -> String {
    let mut out = Vec::new();
    let mut skip_blank = false;
    for l in text.lines() {
        if l.starts_with("At a glance: ") || l.starts_with("Open it in Lorefile: ") {
            skip_blank = true;
            continue;
        }
        if skip_blank && l.is_empty() {
            skip_blank = false;
            continue;
        }
        skip_blank = false;
        out.push(l);
    }
    out.join("\n")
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
        assert_eq!(without_history(&without_glance(&plain)), without_history(&was), "{}: the plain summary is not 0.3.6's, but for its At a glance line", name);
        assert!(plain.lines().nth(2).is_some_and(|l| l.starts_with("At a glance: ")), "{}: {}", name, plain);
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

// ---------------- rows the task names (#69) ----------------

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-task-rows-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
    fn put(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&n)) } else { std::fs::copy(e.path(), dst.join(&n)).unwrap(); }
    }
}

/// The issue's Acme Shop: a copy of the personal pack (`params: { owner: Sam }`) whose `Routine`
/// gains a `steps` field and two rows of its own.
fn acme(tmp: &Tmp) -> PathBuf {
    let dir = tmp.0.join("acme-shop");
    copy_dir(&root().join("packs/personal"), &dir);
    let file = dir.join("ontology.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let start = text.find("params:\n").expect("the pack declares params");
    let end = start + text[start..].find("\nareas:").expect("areas follow params");
    std::fs::write(&file, format!("{}params: {{ owner: Sam }}{}", &text[..start], &text[end..])).unwrap();
    let work = dir.join("types/work.yaml");
    let text = std::fs::read_to_string(&work).unwrap();
    let field = "      project_id:   { type: string, description: \"The Project it is for; empty when it is for everything\" }\n";
    assert!(text.contains(field), "the pack's Routine changed");
    let text = text.replacen(field, &format!("{}      steps:        {{ type: string, description: \"What it does, in order\" }}\n", field), 1);
    let tags = "    tags: [work, routines]\n";
    let rows = "    instances:\n      - { routine_id: restock-report, name: Restock report, schedule: every Monday 8am, needs_review: false, steps: \"1. Export low stock. 2. Email the supplier. 3. Log the order.\" }\n      - { routine_id: friday-invoices, name: Friday invoices, schedule: every Friday 9am, needs_review: true, steps: \"Draft the week's invoices from the hours logged, then file them.\" }\n";
    assert!(text.contains(tags), "the pack's Routine changed");
    std::fs::write(&work, text.replacen(tags, &format!("{}{}", tags, rows), 1)).unwrap();
    dir
}

/// `lorefile summary --task <task> [--max-words <n>]` on one folder, with `extra` flags first.
fn summary_cli(dir: &std::path::Path, task: &str, max: Option<usize>, extra: &[&str]) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.args(extra).args(["summary", "--task", task]);
    if let Some(m) = max {
        c.args(["--max-words", &m.to_string()]);
    }
    let out = c.args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// The lines of an answer's part, by its heading.
fn part<'t>(text: &'t str, heading: &str) -> Vec<&'t str> {
    text.lines().skip_while(|l| *l != heading).skip(1).take_while(|l| l.starts_with(' ')).collect()
}

#[test]
fn the_issues_routine_row_comes_first_with_its_steps_and_the_call_that_reads_it() {
    let tmp = Tmp::new("acme");
    let dir = acme(&tmp);
    let text = summary_cli(&dir, "run the restock report", Some(150), &[]);
    let (n, of) = stated(&text);
    assert!(n <= of && n == words(&text), "{}", text);
    // the first part, with the steps on a line of their own
    let first = text.lines().skip(1).find(|l| !l.trim().is_empty()).unwrap();
    assert_eq!(first, "Rows", "{}", text);
    let rows = part(&text, "Rows");
    assert_eq!(rows[0], "  Routine restock-report: Restock report · schedule: every Monday 8am · needs_review: false", "{}", text);
    assert_eq!(rows[1], "    steps: 1. Export low stock. 2. Email the supplier. 3. Log the order.", "{}", text);
    assert_eq!(rows.len(), 2, "only the row the task names: {}", text);
    // the action the task names is still there, with its check
    assert!(text.contains("\n  run_routine(routine: Routine, reviewed: boolean)\n"), "{}", text);
    // "restock" and "report" are named: by the row
    assert!(!text.contains("Nothing here is named for"), "{}", text);
    // the footer counts what it left out, rows too, and the first call reads the row
    let left = text.lines().find(|l| l.starts_with("Left out: ")).unwrap();
    assert!(left.ends_with("every other row."), "{}", left);
    let more = text.lines().find(|l| l.starts_with("More: ")).unwrap();
    assert!(more.starts_with("More: instances(type=\"Routine\", key=\"restock-report\")"), "{}", more);
    // MCP says the same, word for word
    let mut a = Agent::start(&dir);
    assert_eq!(a.summary(json!({ "task": "run the restock report", "max_words": 150 })).trim_end(), text.trim_end());
    // before: the same task on the pack without rows names nothing of it
    let bare = tmp.0.join("bare");
    copy_dir(&root().join("packs/personal"), &bare);
    let file = bare.join("ontology.yaml");
    let t = std::fs::read_to_string(&file).unwrap();
    let start = t.find("params:\n").unwrap();
    let end = start + t[start..].find("\nareas:").unwrap();
    std::fs::write(&file, format!("{}params: {{ owner: Sam }}{}", &t[..start], &t[end..])).unwrap();
    let before = summary_cli(&bare, "run the restock report", Some(150), &[]);
    assert!(!before.contains("\nRows\n") && before.contains("Nothing here is named for: restock, report"), "{}", before);
}

#[test]
fn a_compact_answer_shows_a_rows_key_and_name_only() {
    let tmp = Tmp::new("compact");
    let dir = acme(&tmp);
    let text = summary_cli(&dir, "run the restock report", Some(60), &[]);
    assert!(stated(&text).0 <= 60, "{}", text);
    let rows = part(&text, "Rows");
    assert_eq!(rows, vec!["  Routine restock-report: Restock report"], "{}", text);
    assert!(!text.contains("steps: ") && !text.contains("schedule: every"), "{}", text);
    // compact: one call, the row's
    assert!(text.trim_end().ends_with("More: instances(type=\"Routine\", key=\"restock-report\")"), "{}", text);
}

#[test]
fn a_word_in_a_rows_other_fields_names_no_row() {
    // "supplier" is in the row's steps, not in its key or name: rows are not searched in full
    let tmp = Tmp::new("steps");
    let dir = acme(&tmp);
    let text = summary_cli(&dir, "email the supplier", Some(300), &[]);
    assert!(!text.contains("\nRows\n") && !text.contains("restock-report"), "{}", text);
}

/// A space whose `Client` rows are in a csv file: five Acme clients and a café.
fn clients(tmp: &Tmp, private: bool) -> PathBuf {
    let dir = tmp.0.join("clients");
    let p = |rel: &str, text: &str| tmp.put(&format!("clients/{}", rel), text);
    p("ontology.yaml", "name: consultant\nformat: 5\ndescription: Sam's clients.\nareas:\n  - name: Work\n    description: Paid work.\n");
    p("sources/client_files.yaml", "connection: client_files\nkind: csv\npath: data\ndescription: The clients, one row each.\n");
    let secret = if private { ", private: true" } else { "" };
    p(
        "types/client.yaml",
        &format!(
            "entity: Client\ndescription: Someone Sam works for.\narea: Work\nsource: {{ connection: client_files, table: clients, key: client_id }}\nproperties:\n  client_id: {{ type: string, key: true, description: The id. }}\n  name: {{ type: string, description: The name. }}\n  title: {{ type: string, description: What Sam calls them in private.{} }}\n  status: {{ type: string, description: active or paused. }}\n  rate: {{ type: number, description: Per hour.{} }}\n  email: {{ type: string, sensitivity: personal, description: Who to write to. }}\n  notes: {{ type: string, description: Anything else. }}\n",
            secret, secret
        ),
    );
    p("actions/email_client.yaml", "action: email_client\ndescription: Write to a client.\ninputs:\n  client: Client\napprovals:\n  - by: Sam\n");
    p(
        "data/clients.csv",
        "client_id,name,title,status,rate,email,notes\nacme-1,Acme Shop,Old friend,active,90,sam@acme.example,Pays in 14 days.\nacme-2,Acme Bakery,,active,80,,\nacme-3,Acme Garage,,paused,70,,\nacme-4,Acme Florist,,active,60,,\nacme-5,Acme Books,,active,50,,\nblue-cafe,Blue Cafe,Secret Partner,paused,75,owner@blue.example,Prefers email.\n",
    );
    dir
}

#[test]
fn a_csv_row_is_matched_by_its_name_and_its_personal_value_is_masked() {
    let tmp = Tmp::new("csv");
    let dir = clients(&tmp, false);
    let text = summary_cli(&dir, "email the blue cafe", Some(300), &[]);
    let rows = part(&text, "Rows");
    assert_eq!(rows[0], "  Client blue-cafe: Blue Cafe · title: Secret Partner · status: paused · rate: 75 · email: •••", "{}", text);
    assert!(!text.contains("owner@blue.example"), "{}", text);
    assert!(text.contains("instances(type=\"Client\", key=\"blue-cafe\")"), "{}", text);
}

#[test]
fn three_rows_at_most_then_how_many_more_and_the_call_that_lists_them() {
    let tmp = Tmp::new("cap");
    let dir = clients(&tmp, false);
    let text = summary_cli(&dir, "check the acme accounts", Some(400), &[]);
    let rows = part(&text, "Rows");
    let shown: Vec<&&str> = rows.iter().filter(|l| l.starts_with("  Client ")).collect();
    assert_eq!(shown.len(), 3, "{}", text);
    assert!(shown[0].starts_with("  Client acme-1: Acme Shop"), "{}", text);
    assert_eq!(*rows.last().unwrap(), "  and 2 more rows: instances(type=\"Client\")", "{}", text);
    // `Left out:` counts the two it named and didn't show
    let left = text.lines().find(|l| l.starts_with("Left out: ")).unwrap();
    assert!(left.contains("2 matching rows") && left.ends_with("every other row."), "{}", left);
}

#[test]
fn a_private_column_is_neither_matched_nor_shown_and_include_private_shows_it() {
    let tmp = Tmp::new("private");
    let dir = clients(&tmp, true);
    // `title` is private: "Secret Partner" names no row for a caller who may not see it
    let plain = summary_cli(&dir, "the secret partner", Some(300), &[]);
    assert!(!plain.contains("blue-cafe") && !plain.contains("Secret Partner") && !plain.contains("\nRows\n"), "{}", plain);
    // a row it does name shows no private column, and the personal value masked
    let named = summary_cli(&dir, "email the blue cafe", Some(300), &[]);
    let rows = part(&named, "Rows");
    assert_eq!(rows[0], "  Client blue-cafe: Blue Cafe · status: paused · email: ••• · notes: Prefers email.", "{}", named);
    assert!(!named.contains("Secret Partner") && !named.contains("rate:") && !named.contains("owner@blue.example"), "{}", named);
    // MCP's caller who doesn't pass include_private is answered the same, through the public view's rows
    let mut a = Agent::start(&dir);
    assert_eq!(a.summary(json!({ "task": "email the blue cafe", "max_words": 300 })).trim_end(), named.trim_end());
    assert_eq!(a.summary(json!({ "task": "the secret partner", "max_words": 300 })).trim_end(), plain.trim_end());
    // with include_private: matched and shown, as `instances` shows them; the personal value stays masked
    let all = summary_cli(&dir, "the secret partner", Some(300), &["--include-private"]);
    let rows = part(&all, "Rows");
    assert_eq!(rows[0], "  Client blue-cafe: Blue Cafe · title: Secret Partner · status: paused · rate: 75 · email: •••", "{}", all);
    assert!(!all.contains("owner@blue.example"), "{}", all);
    assert_eq!(a.summary(json!({ "task": "the secret partner", "max_words": 300, "include_private": true })).trim_end(), all.trim_end());
}

#[cfg(not(feature = "duckdb"))]
#[test]
fn a_parquet_entity_this_build_cant_read_adds_nothing_to_the_answer() {
    // 0.4.4 review: a row an entity can't read here isn't counted, so a task that names no row
    // reads as before on a build without DuckDB too
    let tmp = Tmp::new("parquet");
    tmp.put("ontology.yaml", "name: parts\nformat: 5\ndescription: Parts.\n");
    tmp.put("sources/parts_files.yaml", "connection: parts_files\nkind: parquet\npath: data\n");
    tmp.put("types/part.yaml", "entity: Part\ndescription: A part we stock.\nsource: { connection: parts_files, table: parts, key: part_id }\nproperties:\n  part_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\n");
    let text = summary_cli(&tmp.0, "find the part", Some(300), &[]);
    assert!(!text.contains("\nRows\n"), "{}", text);
    let left = text.lines().find(|l| l.starts_with("Left out: ")).unwrap();
    assert!(!left.contains("parquet") && !left.contains("rows of"), "{}", left);
}

#[test]
fn a_compact_answer_counts_the_matching_rows_it_leaves_out_apart() {
    // 0.4.4 review: under 100 words the rows the task names and doesn't show are said apart, as the
    // actions are, so one row shown never reads as the only one
    let tmp = Tmp::new("compact-rows");
    let dir = clients(&tmp, false);
    for max in [40, 60] {
        let text = summary_cli(&dir, "check the acme accounts", Some(max), &[]);
        let shown = part(&text, "Rows").iter().filter(|l| l.starts_with("  Client ")).count();
        assert!(shown < 5, "{}", text);
        let left = text.lines().find(|l| l.starts_with("Left out: ")).unwrap();
        let rows = if 5 - shown == 1 { "1 matching row".to_string() } else { format!("{} matching rows", 5 - shown) };
        assert!(left.contains(&format!(" {},", rows)) || left.contains(&format!(" {}.", rows)) || left.starts_with(&format!("Left out: {}", rows)), "{} words: {}", max, text);
        assert!(left.ends_with(" more.") || left.ends_with("rows.") || left.ends_with("row."), "{}", left);
    }
}

#[test]
fn an_entity_over_10000_rows_is_not_searched_and_left_out_says_so() {
    // 0.4.4 review: a large file made every task summary read every row; now it is passed over, by
    // name, and only when a task word was looked for in rows
    let tmp = Tmp::new("big");
    let dir = clients(&tmp, false);
    tmp.put("clients/sources/product_files.yaml", "connection: product_files\nkind: csv\npath: data\ndescription: Every product.\n");
    tmp.put("clients/types/product.yaml", "entity: Product\ndescription: Something Sam sells.\narea: Work\nsource: { connection: product_files, table: products, key: sku }\nproperties:\n  sku: { type: string, key: true, description: The code. }\n  name: { type: string, description: The name. }\n");
    let mut csv = String::from("sku,name\n");
    for i in 0..10_001 {
        csv.push_str(&format!("p{},{}\n", i, if i == 7 { "Blue Widget" } else { "Plain item" }));
    }
    tmp.put("clients/data/products.csv", &csv);
    // "email" names the action, so the task is matched; "widget" names nothing, so rows are looked at
    let text = summary_cli(&dir, "email about the widget", Some(300), &[]);
    assert!(!text.contains("Blue Widget"), "{}", text);
    let left = text.lines().find(|l| l.starts_with("Left out: ")).unwrap();
    assert!(left.contains("the rows of Product, over 10,000, which a summary doesn't search"), "{}", left);
    // the csv of a smaller entity is still searched
    let named = summary_cli(&dir, "email the blue cafe", Some(300), &[]);
    assert!(part(&named, "Rows")[0].starts_with("  Client blue-cafe: Blue Cafe"), "{}", named);
    // a task whose every word names a definition reads no rows, and says nothing of them
    let none = summary_cli(&dir, "email the client", Some(300), &[]);
    assert!(!none.contains("rows of Product"), "{}", none);
}
