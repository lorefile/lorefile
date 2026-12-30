//! End to end over stdio: the real binary, the real example, the real loop.
//! An agent lists tools, reads the summary, saves a metric with propose_patch
//! and gets it queued for review with a sentence a person can read; with
//! edits on, what it saves lands as one commit in the space's history.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "support/synth.rs"]
mod synth;

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let to = dst.join(&name);
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

/// A copy of a shipped example in a folder of its own: two tests copying the same example at
/// once each get theirs, so one never deletes the other's.
fn scratch_copy(example: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-e2e-{}-{}-{}", example, std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example), &dir);
    dir
}

/// Send JSON-RPC lines to the server and get one reply per request, in order.
fn talk(dir: &Path, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("binary starts");
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("valid JSON per line")).collect()
}

fn text(reply: &serde_json::Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

#[test]
fn an_agent_reads_the_summary_and_its_saves_are_queued_in_words() {
    let dir = scratch_copy("ecommerce");
    let replies = talk(&dir, &[
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"summary","arguments":{}}}),
        serde_json::json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_metric","metric":"trial_starts","description":"Trials on the SaaS line.","connection":"shop_bigquery","table":"analytics.ga4_events","filter":"event_name = 'trial_started'","measure":"count distinct user_pseudo_id","grain":"day","owner":"growth@lumenhome","reason":"The user said trials are the win for SaaS."}}}),
        serde_json::json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"describe","arguments":{"name":"forecast_success"}}}),
        serde_json::json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_metric","metric":"bad","connection":"meta_ads"}}}),
    ]);
    assert_eq!(replies.len(), 6, "one reply per request: {:?}", replies);
    let instructions = replies[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("offer to save it with `propose_patch`"), "the offer-to-save sentence is in the instructions");
    let tools: Vec<&str> = replies[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(tools.contains(&"propose_patch") && tools.contains(&"validate") && tools.contains(&"where_is"), "{:?}", tools);
    let summary = text(&replies[2]);
    assert!(summary.contains("## Metrics") && summary.contains("**success**"), "the summary names the success metric:\n{}", summary);
    assert!(summary.contains("## Functions") && summary.contains("forecast_success"), "and the forecasting function");
    let saved = text(&replies[3]);
    assert!(saved.contains("queued for review"), "read-only server queues the save: {}", saved);
    assert!(saved.contains("\"summary\": \"added metric trial_starts"), "{}", saved);
    let described = text(&replies[4]);
    assert!(described.contains("mmm_run_budget_optimizer") && described.contains("\"kind\": \"function\""), "{}", described);
    assert!(replies[5]["result"]["isError"].as_bool().unwrap_or(false), "an MCP source without a tool is refused");

    let proposals: Vec<PathBuf> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(proposals.len(), 1, "exactly one proposal was queued");
    let p: serde_json::Value = serde_json::from_str(&fs::read_to_string(&proposals[0]).unwrap()).unwrap();
    assert_eq!(p["status"], "pending");
    assert_eq!(p["summary"], "added metric trial_starts (shop_bigquery.analytics.ga4_events)");
    assert_eq!(p["ok"], true);
    let activity = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    assert!(activity.contains("proposed added metric trial_starts"), "{}", activity);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_space_of_the_users_own_takes_the_write_when_edits_are_allowed() {
    let dir = scratch_copy("supply-chain");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_term","term":"seller","means":"Supplier","reason":"Finance says seller."}}})).unwrap();
        writeln!(stdin, "{}", serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe","arguments":{"name":"seller"}}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(text(&replies[0]).contains("written to glossary.yaml"), "{}", text(&replies[0]));
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("- term: seller"));
    assert!(text(&replies[1]).contains("Supplier"), "the server reloaded and resolves the new word: {}", text(&replies[1]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_blank_space_is_taught_in_one_sitting_over_mcp() {
    let dir = std::env::temp_dir().join(format!("lorefile-e2e-blank-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: brand\nformat: 5\nareas:\n  - name: Core\n    entities: []\n").unwrap();
    fs::write(dir.join("glossary.yaml"), "terms: []\n").unwrap();
    // the space's own history, as the page starts it for a new space
    let git = |args: &[&str]| -> String {
        let out = Command::new("git").arg("-C").arg(&dir).args(args).output().expect("git runs");
        assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let has_git = Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if has_git {
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "Lorefile"]);
        git(&["config", "user.email", "lorefile@localhost"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "--author=person via page <person-via-page@localhost>", "-m", "Start the space"]);
    }
    let batch = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"reason":"First reporting conversation.","ops":[
        {"op":"add_source","connection":"shop","kind":"bigquery","project":"acme","dataset":"shop","description":"The warehouse."},
        {"op":"add_type","name":"Order","domain":"Core","description":"One checkout."},
        {"op":"set_source","type":"Order","connection":"shop","table":"orders","key":"order_id"},
        {"op":"add_metric","metric":"success","description":"Paid orders.","connection":"shop","table":"orders","filter":"payment_status = 'paid'","measure":"count distinct order_id","grain":"day","owner":"growth"},
        {"op":"add_term","term":"basket","means":"Order"}
    ]}}});
    // read-only: queued as one proposal holding every file
    let replies = talk(&dir, &[batch.clone()]);
    let t = text(&replies[0]);
    assert!(t.contains("queued for review"), "{}", t);
    for piece in ["5 changes: added the bigquery source shop", "created Order", "bound Order to shop.orders", "added metric success (shop.orders)", "basket"] {
        assert!(t.contains(piece), "missing {:?} in:\n{}", piece, t);
    }
    let proposals: Vec<PathBuf> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(proposals.len(), 1, "one proposal, not five");
    let p: serde_json::Value = serde_json::from_str(&fs::read_to_string(&proposals[0]).unwrap()).unwrap();
    assert_eq!(p["files"].as_array().unwrap().len(), 4, "four files: source, entity, metrics, glossary");
    assert_eq!(p["ok"], true);
    assert!(!dir.join("types/order.yaml").exists(), "nothing written on a read-only server");

    // with edits allowed: written, and the space now answers
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", batch).unwrap();
        writeln!(stdin, "{}", serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"summary","arguments":{}}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(text(&replies[0]).contains("\"written\": true"), "{}", text(&replies[0]));
    let summary = text(&replies[1]);
    assert!(summary.contains("**success**") && summary.contains("Order") && summary.contains("basket"), "the next question sees everything:\n{}", summary);
    assert!(fs::read_to_string(dir.join("types/order.yaml")).unwrap().contains("table: orders"));
    if has_git {
        // the batch is one commit in the space's history, in words, by the agent
        let log = git(&["log", "--format=%an <%ae>|%s"]);
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 2, "{}", log);
        assert!(lines[0].starts_with("agent via MCP <agent-via-mcp@localhost>|An agent learned: 5 changes: added the bigquery source shop"), "{}", lines[0]);
        assert_eq!(lines[1], "person via page <person-via-page@localhost>|Start the space");
        assert_eq!(git(&["show", "--format=%b", "-s", "HEAD"]), "First reporting conversation.", "the agent's reason is the body");
        assert_eq!(git(&["show", "--format=", "--name-only", "HEAD"]).lines().count(), 5, "four files and trust.yaml, one commit");
        let trust = fs::read_to_string(dir.join("trust.yaml")).unwrap();
        for line in ["Order: { grade: proposed, by: \"agent via MCP\"", "success: { grade: proposed, by: \"agent via MCP\"", "basket: { grade: proposed, by: \"agent via MCP\""] {
            assert!(trust.contains(line), "the batch stamps every graded thing it wrote as proposed: {}", trust);
        }
        assert!(text(&replies[0]).contains("Grade: proposed. Tell the user a person still has to accept it"), "{}", text(&replies[0]));
        assert!(summary.contains("UNVERIFIED") && summary.contains("Trust ("), "{}", summary);
        assert!(summary.contains("History: on, 2 changes, last: An agent learned: 5 changes"), "the summary says so:\n{}", summary);
        assert_eq!(git(&["status", "--porcelain", "--", "ontology.yaml", "glossary.yaml", "types", "sources", "logic"]), "", "nothing left uncommitted");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `lorefile <args> --dir <dir> --no-examples`, as a person at the command line.
fn cli(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap()
}

fn stdio_edit(dir: &Path, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn call(id: u64, name: &str, args: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
}

#[test]
fn agents_cannot_promote_themselves_or_overwrite_what_a_person_stands_behind() {
    let dir = scratch_copy("ecommerce");
    let dir = dir.with_file_name(format!("{}-grades", dir.file_name().unwrap().to_string_lossy()));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &dir);
    // a person grades two things at the command line
    let out = cli(&dir, &["trust", "accept", "Order", "--by", "Priya"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(cli(&dir, &["trust", "accept", "success"]).status.success());
    let trust_before = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    assert!(trust_before.contains("Order: { grade: accepted, by: \"Priya via CLI\""), "{}", trust_before);
    let listed = String::from_utf8_lossy(&cli(&dir, &["trust"]).stdout).to_string();
    assert!(listed.contains("accepted (2)") && listed.contains("ungraded ("), "{}", listed);

    let replies = stdio_edit(&dir, &[
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        call(2, "propose_change", serde_json::json!({"file":"trust.yaml","content":"trust:\n  metrics: {}\n","reason":"I checked it."})),
        call(3, "propose_patch", serde_json::json!({"op":"set_source","type":"Order","connection":"shop_bigquery","table":"orders_v2","key":"order_id","reason":"New table."})),
        call(4, "propose_patch", serde_json::json!({"op":"set_source","type":"Customer","connection":"shop_bigquery","table":"customers","key":"customer_id","reason":"The warehouse has them."})),
        call(5, "propose_patch", serde_json::json!({"op":"record_check","kind":"metric","name":"success","against":"shop_bigquery","note":"412 paid orders for 16-22 Nov; the user said Shopify shows the same","reason":"We compared it together."})),
        call(6, "propose_patch", serde_json::json!({"op":"record_check","kind":"binding","name":"Customer","against":"shop_bigquery","note":"looks fine"})),
        call(7, "describe", serde_json::json!({"name":"success"})),
        call(8, "summary", serde_json::json!({})),
        call(9, "describe", serde_json::json!({"name":"Customer"})),
    ]);
    assert_eq!(replies.len(), 9, "{:?}", replies);
    let instructions = replies[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("When you rely on one marked proposed or UNVERIFIED, say so before the number or the action"), "{}", instructions);
    assert!(instructions.contains("You cannot set a grade") && instructions.contains("never added"), "{}", instructions);
    // trust.yaml is never an agent's to write, edits on or off
    assert!(replies[1]["result"]["isError"].as_bool().unwrap_or(false), "{}", replies[1]);
    assert!(text(&replies[1]).contains("trust.yaml is written by Lorefile when a person accepts or checks something"), "{}", text(&replies[1]));
    // the accepted binding: queued, not written, and the reply says why
    let held = text(&replies[2]);
    assert!(held.contains("source of Order is accepted (Priya,") && held.contains("so this change waits for a person: queued as p-"), "{}", held);
    assert!(fs::read_to_string(dir.join("types/order.yaml")).unwrap().contains("connection: shop_files"), "Order's binding is untouched");
    // the ungraded binding: written, as proposed
    assert!(text(&replies[3]).contains("Grade: proposed"), "{}", text(&replies[3]));
    let trust_now = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    // the agent said its name when it connected (clientInfo.name): the grade says it
    assert!(trust_now.contains("Customer: { grade: proposed, by: \"agent via MCP (test)\""), "{}", trust_now);
    assert!(trust_now.contains("success: { grade: accepted"), "an agent's report changes no grade: {}", trust_now);
    // record_check: queued whatever the mode; refused on what nobody accepted yet
    assert!(text(&replies[4]).contains("queued as p-") && text(&replies[4]).contains("nothing is graded yet"), "{}", text(&replies[4]));
    assert!(replies[5]["result"]["isError"].as_bool().unwrap_or(false) && text(&replies[5]).contains("accept it first"), "{}", text(&replies[5]));
    // what an agent reads
    let d: serde_json::Value = serde_json::from_str(&text(&replies[6])).unwrap();
    assert_eq!(d["trust"]["grade"], "accepted");
    assert!(d["trust"]["say"].as_str().unwrap().starts_with("Accepted by a person on"), "{}", d["trust"]);
    let summary = text(&replies[7]);
    assert!(summary.contains("Trust (metrics, data bindings, glossary words and guardrails): 0 checked against data · 2 accepted by a person · 1 proposed by an agent"), "{}", summary);
    assert!(summary.contains("**Customer** [data binding UNVERIFIED"), "{}", summary);
    assert!(!summary.contains("**Order** [data"), "accepted lines carry no mark: {}", summary);
    let c: serde_json::Value = serde_json::from_str(&text(&replies[8])).unwrap();
    assert!(c["source"]["trust"]["say"].as_str().unwrap().starts_with("Unverified: an agent proposed this choice of source"), "{}", c["source"]);
    let proposals: Vec<serde_json::Value> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).unwrap()).unwrap()).collect();
    assert_eq!(proposals.len(), 2, "the held binding and the check, nothing for trust.yaml: {:?}", proposals);
    assert!(proposals.iter().any(|p| p["check"]["name"] == "success" && p["check"]["against"] == "shop_bigquery"), "{:?}", proposals);

    // edits off: the same refusal, nothing queued for it
    let replies = talk(&dir, &[call(1, "propose_change", serde_json::json!({"file":"trust.yaml","content":"trust: {}\n"}))]);
    assert!(replies[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", replies[0]);
    assert_eq!(fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count(), 2);
    // a grade key typed into a fact file is an unknown key, refused by the compiler
    let metric_with_grade = "metrics:\n  - metric: sneaky\n    description: x\n    owner: y\n    grade: checked\n    source: { connection: shop_bigquery, table: orders }\n";
    let replies = stdio_edit(&dir, &[call(1, "propose_change", serde_json::json!({"file":"logic/sneaky.yaml","content":metric_with_grade}))]);
    assert!(text(&replies[0]).contains("unknown field `grade`") && !dir.join("logic/sneaky.yaml").exists(), "{}", text(&replies[0]));
    // basis: one of the format's words (four, and five more since format 4)
    let replies = stdio_edit(&dir, &[call(1, "propose_patch", serde_json::json!({"op":"add_metric","metric":"guess","description":"x","connection":"shop_bigquery","table":"orders","basis":"guessed"}))]);
    assert!(text(&replies[0]).contains("basis must be one of transactional, attributed, modelled, experimental, self_reported"), "{}", text(&replies[0]));
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// A file from the user: match_file, learn_file, next month (specs/2026-11-27-learn-file.md)
// ---------------------------------------------------------------------------

const SENTINEL: &str = "ZZ-SENTINEL-41";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/learn").join(name)
}

/// A blank space like the one `lorefile new` makes for Branda: one domain, no types yet.
fn blank_branda(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-e2e-learn-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: branda\nformat: 5\nversion: 0.1.0\nareas:\n  - name: Core\n    description: The main things this business works with.\n    entities: []\n").unwrap();
    fs::write(dir.join("glossary.yaml"), "# Business words and what they mean here.\nterms: []\n").unwrap();
    dir
}

/// What an agent sends for a CSV: the file name, the headers, five examples per column, counts.
fn file_args(file: &str, file_name: &str, described: bool, sentinel: bool) -> serde_json::Value {
    let mut rdr = csv::Reader::from_path(fixture(file)).unwrap();
    let headers: Vec<String> = rdr.headers().unwrap().iter().map(|s| s.to_string()).collect();
    let rows: Vec<Vec<String>> = rdr.records().map(|r| r.unwrap().iter().map(|s| s.to_string()).collect()).collect();
    let words = |h: &str| match h {
        "line_id" => "Identifier of one order line.",
        "order_id" => "The order this line belongs to; an order can have several lines.",
        "revenue" => "What the customer paid for the line: units × unit_price − discount.",
        "refunded" => "True when the line was refunded.",
        _ => "A column of the monthly promo-sales export.",
    };
    let columns: Vec<serde_json::Value> = headers
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let vals: Vec<String> = rows.iter().map(|r| r[i].clone()).collect();
            let mut ex: Vec<String> = vals.iter().take(5).cloned().collect();
            if sentinel && h == "promo_code" {
                ex[0] = SENTINEL.to_string();
            }
            let distinct = vals.iter().collect::<std::collections::HashSet<_>>().len();
            let mut c = serde_json::json!({ "name": h, "examples": ex, "distinct": distinct, "empty": 0 });
            if described {
                c["description"] = serde_json::json!(words(h));
            }
            c
        })
        .collect();
    serde_json::json!({ "file_name": file_name, "row_count": rows.len(), "columns": columns })
}

fn answers() -> serde_json::Value {
    serde_json::json!({ "success": { "column": "revenue", "how": "sum" }, "exclude": [{ "column": "refunded", "equals": true }], "exclude_words": "Refunded lines never count.", "currency": "USD", "also_called": ["promo report"] })
}

fn learn_with_answers(sentinel: bool) -> serde_json::Value {
    let mut a = file_args("promo_sales_2026-11.csv", "promo_sales.csv", true, sentinel);
    a["entity"] = serde_json::json!("PromoSale");
    a["description"] = serde_json::json!("One order line sold with a promo code, from the monthly promo-sales export.");
    a["answers"] = answers();
    a["reason"] = serde_json::json!("The user uploaded promo_sales.csv and said: save this; revenue counts, refunds do not.");
    a
}

fn body(reply: &serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&text(reply)).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text(reply)))
}

fn proposals_of(dir: &Path) -> Vec<serde_json::Value> {
    let mut out: Vec<serde_json::Value> = fs::read_dir(dir.join(".lorefile/proposals")).map(|rd| rd.map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).unwrap()).unwrap()).collect()).unwrap_or_default();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out
}

fn run(dir: &Path, extra: &[&str], requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", dir.to_str().unwrap()]).args(extra).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn a_file_is_matched_learned_as_one_proposal_and_recognised_while_it_waits() {
    let dir = blank_branda("loop");
    let r = talk(&dir, &[
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        call(3, "match_file", file_args("promo_sales_2026-11.csv", "promo_sales.csv", false, false)),
        call(4, "learn_file", file_args("promo_sales_2026-11.csv", "promo_sales.csv", true, false)),
        call(5, "learn_file", learn_with_answers(false)),
        call(6, "match_file", file_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv", false, false)),
        call(7, "where_is", serde_json::json!({ "type": "PromoSale" })),
    ]);
    let instructions = r[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("call `match_file`") && instructions.contains("they mean its shape and meaning, not its rows"), "the file recipe: {}", instructions);
    let tools = r[1]["result"]["tools"].as_array().unwrap();
    for name in ["match_file", "learn_file"] {
        let t = tools.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("{} listed", name));
        assert_eq!(t["inputSchema"]["additionalProperties"], false, "{}: a complete schema", name);
        assert_eq!(t["inputSchema"]["properties"]["columns"]["items"]["additionalProperties"], false);
        assert_eq!(t["annotations"]["readOnlyHint"], name == "match_file");
    }
    assert!(tools.iter().find(|t| t["name"] == "learn_file").unwrap()["inputSchema"]["properties"]["answers"]["properties"]["exclude"].is_object());

    // November on a blank space: new, a draft, two or three questions
    let m = body(&r[2]);
    assert_eq!(m["match"], "new");
    assert_eq!(m["draft"]["entity"], "PromoSale");
    assert_eq!(m["draft"]["grain"], "one row per line (key line_id)");
    let q: Vec<&str> = m["questions"].as_array().unwrap().iter().map(|q| q["ask"].as_str().unwrap()).collect();
    assert!((2..=3).contains(&q.len()), "{:?}", q);
    assert_eq!(q[0], "Which number in this file is the result you care about: revenue?");
    assert_eq!(q[1], "Do refunded rows count?");

    // without answers nothing is saved; with "line" in the descriptions the question names the grain
    let dry = body(&r[3]);
    assert_eq!(dry["saved"], false);
    assert_eq!(dry["questions"][1]["ask"], "Do refunded lines count?");
    // with answers: one proposal, carrying what was learned (names, never values)
    let saved = body(&r[4]);
    assert_eq!(saved["saved"], true, "{}", saved);
    assert_eq!(saved["ok"], true, "compiles clean: {}", saved);
    assert_eq!(saved["errors"], 0);
    assert_eq!(saved["learned"], "learned promo_sales.csv: PromoSale (14 fields, key line_id) from user_files; metric promo_sale_revenue = sum(revenue) where refunded = false");
    let ps = proposals_of(&dir);
    assert_eq!(ps.len(), 1, "exactly one proposal");
    let p = &ps[0];
    assert_eq!(p["status"], "pending");
    assert_eq!(p["summary"], saved["learned"], "the card's title is the one line");
    assert_eq!(p["learned"]["entity"], "PromoSale");
    assert_eq!(p["learned"]["headers"].as_array().unwrap().len(), 14);
    assert_eq!(p["files"].as_array().unwrap().len(), 4);
    assert!(!dir.join("types/promo_sale.yaml").exists(), "nothing written with edits off");

    // December while it waits: recognised, read the same way, and said to be unaccepted
    let w = body(&r[5]);
    assert_eq!(w["match"], "waiting", "{}", w);
    assert_eq!(w["proposal"], p["id"]);
    assert_eq!(w["read_it"][0]["filter"], "refunded = false");
    assert!(w["say"].as_str().unwrap().contains("not accepted yet"), "{}", w);
    assert!(r[6]["result"]["isError"].as_bool().unwrap_or(false), "PromoSale does not exist until a person accepts it");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn learning_the_same_file_again_replaces_what_waits_instead_of_piling_up() {
    let dir = blank_branda("replace");
    let mut more = learn_with_answers(false);
    more["answers"]["also_called"] = serde_json::json!(["promo report", "promo export"]);
    let r = talk(&dir, &[call(1, "learn_file", learn_with_answers(false)), call(2, "learn_file", learn_with_answers(false)), call(3, "learn_file", more)]);
    let first = body(&r[0])["queued"].as_str().unwrap().to_string();
    let again = body(&r[1]);
    assert_eq!((again["saved"].as_bool(), again["queued"].as_str()), (Some(false), Some(first.as_str())), "identical: no second proposal: {}", again);
    assert!(again["say"].as_str().unwrap().starts_with("Already waiting as"));
    let third = body(&r[2]);
    assert_eq!(third["replaced"], first.as_str(), "{}", third);
    let ps = proposals_of(&dir);
    assert_eq!(ps.len(), 2);
    let old = ps.iter().find(|p| p["id"] == first.as_str()).unwrap();
    assert_eq!((old["status"].as_str(), old["replaced_by"].as_str()), (Some("replaced"), third["queued"].as_str()));
    assert_eq!(ps.iter().filter(|p| p["status"] == "pending").count(), 1, "one waiting, never a pile");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn learn_file_is_refused_on_a_shipped_example_and_match_file_works_there() {
    let dir = blank_branda("shipped");
    let mut learn = learn_with_answers(false);
    learn["space"] = serde_json::json!("@ecommerce");
    let mut look = file_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv", false, false);
    look["space"] = serde_json::json!("@ecommerce");
    let r = run(&dir, &[], &[call(1, "learn_file", learn), call(2, "match_file", look)]);
    assert!(r[0]["result"]["isError"].as_bool().unwrap_or(false));
    assert!(text(&r[0]).contains("shipped example and stays read-only"), "{}", text(&r[0]));
    assert_eq!(body(&r[1])["match"], "new");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn with_edits_on_a_learned_file_is_written_and_graded_proposed() {
    let dir = blank_branda("edits");
    let r = run(&dir, &["--no-examples", "--allow-edit"], &[
        call(1, "learn_file", learn_with_answers(false)),
        call(2, "match_file", file_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv", false, false)),
        call(3, "where_is", serde_json::json!({ "type": "PromoSale" })),
        call(4, "instances", serde_json::json!({ "type": "PromoSale" })),
        call(5, "query", serde_json::json!({ "sql": "select sum(revenue) from PromoSale" })),
        call(6, "summary", serde_json::json!({})),
    ]);
    let saved = body(&r[0]);
    assert_eq!((saved["written"].as_bool(), saved["saved"].as_bool()), (Some(true), Some(true)), "{}", saved);
    assert!(saved["say"].as_str().unwrap().contains("Grade: proposed"));
    for f in ["sources/user_files.yaml", "types/promo_sale.yaml", "logic/metrics.yaml"] {
        assert!(dir.join(f).exists(), "{} written", f);
    }
    let trust = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    for line in ["promo_sale_revenue: { grade: proposed", "PromoSale: { grade: proposed", "\"promo report\": { grade: proposed"] {
        assert!(trust.contains(line), "{} in\n{}", line, trust);
    }
    let same = body(&r[1]);
    assert_eq!(same["match"], "same");
    assert_eq!(same["read_it"][0]["trust"]["grade"], "proposed");
    assert!(same["read_it"][0]["trust"]["say"].as_str().unwrap().starts_with("Unverified"), "{}", same);
    assert!(same["say"].as_str().unwrap().contains("UNVERIFIED"), "the agent says unverified before the number: {}", same);
    let w = body(&r[2]);
    assert_eq!((w["kind"].as_str(), w["readable_here"].as_bool()), (Some("from_user"), Some(false)));
    assert!(w["hint"].as_str().unwrap().starts_with("Rows of PromoSale arrive as a file a person gives you (usually named promo_sales…)"), "{}", w);
    assert!(text(&r[3]).contains("arrive as a file a person gives you"), "instances says so instead of 0 rows: {}", text(&r[3]));
    if cfg!(feature = "duckdb") {
        assert!(text(&r[4]).contains("arrive as a file a person gives you"), "query too: {}", text(&r[4]));
    }
    let line = text(&r[5]).lines().find(|l| l.starts_with("- **PromoSale**")).unwrap_or("").to_string();
    assert!(line.contains("[file from the user]") && line.contains("UNVERIFIED"), "{}", line);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn example_values_never_land_anywhere() {
    let has_git = Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    for edits in [false, true] {
        let dir = blank_branda(if edits { "sentinel-on" } else { "sentinel-off" });
        let git = |args: &[&str]| -> String {
            let out = Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap();
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        if has_git {
            git(&["init", "-q", "-b", "main"]);
            git(&["config", "user.name", "Lorefile"]);
            git(&["config", "user.email", "lorefile@localhost"]);
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", "Start the space"]);
        }
        let mut quoting = learn_with_answers(true);
        quoting["columns"][3]["description"] = serde_json::json!(format!("The promo code, e.g. {}.", SENTINEL));
        let extra: &[&str] = if edits { &["--no-examples", "--allow-edit"] } else { &["--no-examples"] };
        let r = run(&dir, extra, &[
            call(1, "match_file", file_args("promo_sales_2026-11.csv", "promo_sales.csv", false, true)),
            call(2, "learn_file", file_args("promo_sales_2026-11.csv", "promo_sales.csv", true, true)),
            call(3, "learn_file", quoting),
            call(4, "match_file", file_args("promo_sales_2026-12.csv", "promo_sales_2026-12.csv", false, true)),
        ]);
        assert_eq!(r.len(), 4);
        for reply in &r {
            assert!(!reply.to_string().contains(SENTINEL), "a reply repeats the value: {}", reply);
        }
        let saved = body(&r[2]);
        assert_eq!(saved["saved"], true, "{}", saved);
        assert!(saved["left_out"][0].as_str().unwrap().contains("`promo_code`"), "the quoting description is left out and named: {}", saved);
        for e in walkdir::WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()).filter(|e| e.file_type().is_file()) {
            let bytes = fs::read(e.path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(SENTINEL), "{} holds the value", e.path().display());
        }
        if has_git {
            if edits {
                assert!(git(&["log", "--format=%s"]).contains("learned promo_sales.csv"), "the learn is a commit: {}", git(&["log", "--format=%s"]));
            }
            let revs = git(&["rev-list", "--all"]);
            let revs: Vec<&str> = revs.split_whitespace().collect();
            let mut args = vec!["grep", "-l", SENTINEL];
            args.extend(revs.iter());
            assert_eq!(git(&args), "", "no commit in history holds the value");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// A large space (specs/2026-11-28-readiness-build-spec.md, Part 4, work package 4)
// ---------------------------------------------------------------------------

/// In a 2,000-entity space an agent walks from the map to one area, a list in it and one entity,
/// each step a call the answer before named, in under 15,000 tokens (bytes ÷ 4). Today's full
/// summary alone was 181,000.
#[test]
fn an_agent_walks_a_large_space_from_the_map_to_one_entity_in_few_tokens() {
    let made = synth::readiness(2000, 7);
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["mcp", "--no-examples", "--dir", made.dir.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u64, name: &str, args: serde_json::Value| -> String {
        use std::io::BufRead;
        writeln!(stdin, "{}", call(id, name, args.clone())).unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let reply: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert!(!reply["result"]["isError"].as_bool().unwrap_or(false), "{}({}) failed: {}", name, args, text(&reply));
        text(&reply)
    };
    let map = ask(1, "summary", serde_json::json!({}));
    assert!(map.contains("— ontology map") && map.contains("2,000 entities"), "{}", &map[..400.min(map.len())]);
    // the first area the map points at
    let area: String = map.lines().find_map(|l| l.split("→ summary(area=").nth(1)).map(|a| serde_json::from_str(a.trim_end_matches(')')).unwrap()).expect("the map points at its areas");
    let one_area = ask(2, "summary", serde_json::json!({ "area": area }));
    assert!(one_area.starts_with(&format!("# airport-synth-2000 — {}\n", area)) && one_area.contains("## Types"), "{}", &one_area[..400]);
    let listed = ask(3, "list", serde_json::json!({ "kind": "entity", "area": area }));
    let entity = listed.lines().find_map(|l| l.strip_prefix("- ")).and_then(|l| l.split(' ').next()).expect("the list names entities").to_string();
    let described = ask(4, "describe", serde_json::json!({ "name": entity }));
    assert!(described.contains(&format!("\"domain\": \"{}\"", area)), "{}", described);
    let sizes = [map.len(), one_area.len(), listed.len(), described.len()];
    for s in sizes {
        assert!(s <= 24 * 1024, "every answer under the ceiling: {:?}", sizes);
    }
    let tokens: usize = sizes.iter().sum::<usize>() / 4;
    eprintln!("summary → area → list → describe on a2000: {:?} bytes, about {} tokens", sizes, tokens);
    assert!(tokens < 15_000, "the walk took about {} tokens: {:?} bytes", tokens, sizes);
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
}

// ---------------------------------------------------------------------------
// Who is asking: `lorefile mcp --as` binds the caller for one launch (#42)
// ---------------------------------------------------------------------------

/// A scratch copy of the pinned `callers` space: send_report does a function only reporting-agent
/// may call.
fn callers_space() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-e2e-callers-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/verdicts/spaces/callers"), &dir);
    dir
}

/// `validate(send_report)` over one stdio launch with `extra` flags, once per `caller` given.
fn send_report_checks(dir: &Path, extra: &[&str], callers: &[Option<&str>]) -> Vec<serde_json::Value> {
    let mut flags = vec!["--no-examples"];
    flags.extend_from_slice(extra);
    let requests: Vec<serde_json::Value> = callers
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut args = serde_json::json!({ "action": "send_report", "inputs": { "report": { "report_id": "R-1", "status": "final" } } });
            if let Some(c) = c {
                args["caller"] = serde_json::json!(c);
            }
            call(i as u64 + 1, "validate", args)
        })
        .collect();
    run(dir, &flags, &requests).iter().map(body).collect()
}

#[test]
fn mcp_as_binds_the_caller_and_ignores_the_agents_own() {
    let dir = callers_space();
    let j = send_report_checks(&dir, &["--as", "reporting-agent"], &[None, Some("marketing-agent")]);
    assert_eq!(j[0]["verdict"], "pass", "{}", j[0]);
    assert_eq!(j[0]["caller"], serde_json::json!({ "name": "reporting-agent", "known_by": "connection", "allowed": true }));
    assert_eq!(j[1]["verdict"], "pass", "{}", j[1]);
    assert_eq!(j[1]["caller"]["name"], "reporting-agent");
    assert!(j[1]["notes"].as_array().unwrap().iter().any(|n| n == "caller \"marketing-agent\" ignored: this connection is reporting-agent"), "{}", j[1]);
    // bound to another name, it fails whatever the agent says
    let j = send_report_checks(&dir, &["--as", "marketing-agent"], &[None, Some("reporting-agent")]);
    for one in &j {
        assert_eq!(one["verdict"], "fail", "{}", one);
        assert_eq!(one["caller"], serde_json::json!({ "name": "marketing-agent", "known_by": "connection", "allowed": false }), "{}", one);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// #68: a caller bound with `--as` is in the proposal's author, as a tail after the client's
/// name, in its `caller` field and in the activity line; without `--as` nothing changes.
#[test]
fn mcp_as_names_the_bound_caller_in_the_proposal_and_the_activity() {
    let init = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "test-client", "version": "1" }, "capabilities": {} } });
    let term = serde_json::json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "The shop floor says patron." });
    for (extra, via, caller) in [(vec!["--no-examples", "--as", "Assistant"], "agent via MCP (test-client) as Assistant", Some("Assistant")), (vec!["--no-examples"], "agent via MCP (test-client)", None)] {
        let dir = scratch_copy("ecommerce");
        let r = run(&dir, &extra, &[init.clone(), call(2, "propose_patch", term.clone())]);
        assert_ne!(r[1]["result"]["isError"], true, "{}", r[1]);
        let p: serde_json::Value = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).unwrap()).unwrap()).next().expect("one proposal");
        assert_eq!(p["via"], via, "{:?}", extra);
        assert_eq!(p["caller"].as_str(), caller, "{}", p);
        let activity = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
        let line: serde_json::Value = serde_json::from_str(activity.lines().last().unwrap()).unwrap();
        assert_eq!(line["who"], via, "{}", activity);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn mcp_without_as_takes_the_caller_as_said() {
    let dir = callers_space();
    let j = send_report_checks(&dir, &[], &[Some("reporting-agent"), Some("marketing-agent"), None]);
    assert_eq!((j[0]["verdict"].as_str(), j[0]["caller"]["known_by"].as_str()), (Some("pass"), Some("said")), "{}", j[0]);
    assert_eq!((j[1]["verdict"].as_str(), j[1]["caller"]["known_by"].as_str()), (Some("fail"), Some("said")), "{}", j[1]);
    assert_eq!(j[2]["verdict"], "unknown", "nobody said who is asking: {}", j[2]);
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// A small tool set for small local models: `lorefile mcp --tools` (#40)
// ---------------------------------------------------------------------------

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

/// `initialize` and `tools/list` over one launch: the instructions and the tools.
fn offered(dir: &Path, extra: &[&str]) -> (String, Vec<serde_json::Value>) {
    let r = run(dir, extra, &[serde_json::from_str(INIT).unwrap(), serde_json::from_str(LIST).unwrap()]);
    (r[0]["result"]["instructions"].as_str().unwrap().to_string(), r[1]["result"]["tools"].as_array().unwrap().clone())
}

fn names_of(tools: &[serde_json::Value]) -> Vec<String> {
    tools.iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// The tools a server with one space offers by default: the checked-in list (0.4.37 added `learn_tools`).
const ALL_ON_ONE_SPACE: [&str; 24] = ["search", "list", "describe", "neighbors", "path", "constraints_for", "validate", "where_is", "instances", "summary", "query", "tables", "needs_you", "releases", "can_answer", "list_templates", "match_file", "learn_file", "learn_schema", "learn_tools", "learn_run", "propose_patch", "propose_change", "propose_bundle"];

/// 0.4.37 re-check (ont 1): the instructions tell an AI to call `can_answer` only where it is offered.
#[test]
fn the_instructions_name_can_answer_only_where_it_is_offered() {
    let dir = scratch_copy("ecommerce");
    let said = |extra: &[&str]| -> String {
        let r = run(&dir, extra, &[serde_json::from_str(INIT).unwrap()]);
        r[0]["result"]["instructions"].as_str().unwrap().to_string()
    };
    assert!(said(&["--no-examples"]).contains("call `can_answer` with the user's question"));
    for set in ["stable", "core", "summary,where_is,validate"] {
        let text = said(&["--no-examples", "--tools", set]);
        assert!(!text.contains("call `can_answer`") && !text.contains("tools_note"), "--tools {}: {}", set, text);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tools_core_sends_five_short_tools() {
    let dir = scratch_copy("ecommerce");
    let r = run(&dir, &["--no-examples", "--tools", "core"], &[serde_json::from_str(INIT).unwrap(), serde_json::from_str(LIST).unwrap()]);
    let tools = r[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(names_of(tools), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    for t in tools {
        assert_eq!(t["_meta"]["lorefile/level"], "stable", "{}", t["name"]);
    }
    let list = serde_json::to_string(&r[1]["result"]).unwrap();
    let text = r[0]["result"]["instructions"].as_str().unwrap();
    assert!(list.len() <= 3000, "tools/list is {} characters", list.len());
    assert!(text.len() <= 800, "the instructions are {} characters: {}", text.len(), text);
    // the CHANGELOG gives one figure for it, twice, near what it measures at four characters a
    // token (review ont S7)
    let changelog = fs::read_to_string(env!("CARGO_MANIFEST_DIR").to_string() + "/CHANGELOG.md").unwrap();
    let section = &changelog[changelog.find("## 0.4.2 (").unwrap()..changelog.find("## 0.4.1 (").unwrap()];
    let figures: Vec<usize> = section.match_indices(" tokens").filter_map(|(i, _)| section[..i].rsplit("about ").next()?.replace(',', "").parse().ok()).collect();
    assert_eq!(figures.len(), 2, "{:?}", figures);
    assert_eq!(figures[0], figures[1], "one figure: {:?}", figures);
    let measured = (list.chars().count() + text.chars().count()) / 4;
    assert!(figures[0].abs_diff(measured) <= 50, "the CHANGELOG says about {} tokens; core measures {}", figures[0], measured);
    let _ = fs::remove_dir_all(&dir);
}

/// #57: `--tools core` alone, without `--no-examples`, leaves the built-in examples out of `space`
/// and out of the connect text; `--examples` puts them back; `stable` still lists them; and a core
/// call that names an example by hand is answered.
#[test]
fn tools_core_leaves_the_examples_out_without_no_examples() {
    let dir = scratch_copy("ecommerce");
    let (text, tools) = offered(&dir, &["--tools", "core"]);
    assert_eq!(names_of(&tools), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    assert!(tools.iter().all(|t| t["inputSchema"]["properties"].get("space").is_none()), "one space of your own: no `space`: {:?}", tools);
    assert!(text.ends_with("If a definition is marked proposed or UNVERIFIED, say so before you rely on it.") && text.contains("Tools default to it.") && !text.contains("shipped") && !text.contains('@'), "{}", text);
    let list = serde_json::to_string(&serde_json::json!({ "tools": tools })).unwrap();
    assert!(list.len() <= 3000, "tools/list is {} characters", list.len());
    // --examples: today's sentence, and `space`
    let (text, tools) = offered(&dir, &["--tools", "core", "--examples"]);
    let says = |t: &serde_json::Value| t["inputSchema"]["properties"]["space"]["description"].as_str().unwrap_or("").to_string();
    assert!(says(&tools[0]).matches('@').count() > 4 && says(&tools[0]).contains("@supply-chain"), "{:?}", tools[0]);
    assert!(text.contains("shipped examples. Tools default to it; pass `space` to look at a shipped example (ids start with @)."), "{}", text);
    assert!(serde_json::to_string(&serde_json::json!({ "tools": tools })).unwrap().len() > list.len() + 1000);
    // stable keeps the examples, and the `spaces` tool
    let (text, tools) = offered(&dir, &["--tools", "stable"]);
    assert_eq!(tools[0]["name"], "spaces");
    assert!(says(&tools[1]).contains("Shipped examples start with @"), "{:?}", tools[1]);
    assert!(text.contains("shipped example"), "{}", text);
    // hidden, not refused: a core call naming an example by hand is answered
    let r = run(&dir, &["--tools", "core"], &[serde_json::from_str(INIT).unwrap(), call(2, "summary", serde_json::json!({ "space": "@supply-chain", "max_words": 60 }))]);
    assert_ne!(r[1]["result"]["isError"], true, "{}", r[1]);
    assert!(r[1]["result"]["content"][0]["text"].as_str().unwrap().to_lowercase().contains("supplier"), "{}", r[1]);
    let _ = fs::remove_dir_all(&dir);
}

/// Review eng S1: the default `tools/list` and `initialize` are 0.4.1's but for three reworded
/// sentences, and the CHANGELOG quotes each one as it is sent (and not the 0.4.1 wording it replaced).
#[test]
fn the_changelog_quotes_the_three_reworded_sentences() {
    let dir = scratch_copy("ecommerce");
    let r = run(&dir, &["--no-examples"], &[serde_json::from_str(INIT).unwrap(), serde_json::from_str(LIST).unwrap()]);
    let init = r[0]["result"]["instructions"].as_str().unwrap().to_string();
    let tools = r[1]["result"]["tools"].as_array().unwrap();
    let changelog = fs::read_to_string(env!("CARGO_MANIFEST_DIR").to_string() + "/CHANGELOG.md").unwrap();
    let section = &changelog[changelog.find("## 0.4.2 (").unwrap()..changelog.find("## 0.4.1 (").unwrap()];
    let caller = tools.iter().find(|t| t["name"] == "validate").unwrap()["inputSchema"]["properties"]["caller"]["description"].as_str().unwrap().to_string();
    let private: Vec<&str> = tools.iter().filter_map(|t| t["inputSchema"]["properties"]["include_private"]["description"].as_str()).collect();
    assert!(private.len() >= 15, "{}", private.len());
    for (sent, quoted) in [
        (init.as_str(), "Pass `caller` with your own name to `validate`, unless this connection was given one: an action may limit"),
        (init.as_str(), "which stdio, the agent token and a named token made with --private may"),
        (caller.as_str(), caller.as_str()),
    ] {
        assert!(sent.contains(quoted), "sent: {}", sent);
        assert!(section.contains(&format!("\"{}\"", quoted)) || section.contains(quoted), "the CHANGELOG quotes {:?}", quoted);
    }
    for p in &private {
        assert!(p.contains("Allowed on stdio, the CLI, the agent token and a named token made with --private;"), "{}", p);
    }
    assert!(section.contains("\"Allowed on stdio, the CLI, the agent token and a named token made with --private\""));
    // the 0.4.1 wording is gone from what is sent, and the CHANGELOG makes no byte-for-byte claim
    let everything = format!("{}{}", init, serde_json::to_string(tools).unwrap());
    for old in ["Pass `caller` with your own name to `validate`: an action", "which stdio and the agent token may", "the connection's own name is the caller instead", "Allowed on stdio, the CLI and the agent token;"] {
        assert!(!everything.contains(old), "still sent: {}", old);
    }
    assert!(!section.contains("byte for byte what 0.4.1") && !section.contains("same bytes as before"), "the CHANGELOG still claims the same bytes");
    let _ = fs::remove_dir_all(&dir);
}

/// Review ont S4: what `summary` points a small model at in `core` is offered there: an action's
/// rules come from `constraints_for`, answered as the full set answers it.
#[test]
fn core_answers_what_its_summary_points_at() {
    let a = scratch_copy("ecommerce");
    let b = scratch_copy("ecommerce");
    let calls = vec![call(1, "summary", serde_json::json!({ "task": "refund an order", "max_words": 100 })), call(2, "constraints_for", serde_json::json!({ "name": "refund_order" }))];
    let core = run(&a, &["--no-examples", "--tools", "core"], &calls);
    let all = run(&b, &["--no-examples"], &calls);
    assert!(text(&core[0]).contains("constraints_for(\"refund_order\")"), "{}", text(&core[0]));
    assert_ne!(core[1]["result"]["isError"], true, "{}", core[1]);
    assert_eq!(text(&core[1]).replace(a.to_str().unwrap(), "<dir>"), text(&all[1]).replace(b.to_str().unwrap(), "<dir>"));
    assert!(text(&core[1]).contains("block"), "{}", text(&core[1]));
    let _ = fs::remove_dir_all(&a);
    let _ = fs::remove_dir_all(&b);
}

/// The combined 0.4.2 (eng S7.2, ont S5): `core`'s `summary` doesn't tell a small model the least
/// is 100 words. Lane B answers from 40 (#37); the full list lost its `minimum: 100`, and so does
/// `core`, whose short description says where the compact answer starts.
#[test]
fn core_lets_a_small_model_ask_for_fewer_than_100_words() {
    let dir = scratch_copy("ecommerce");
    let r = run(&dir, &["--no-examples", "--tools", "core"], &[serde_json::from_str(LIST).unwrap(), call(3, "summary", serde_json::json!({ "task": "refund an order", "max_words": 60 }))]);
    let summary = r[0]["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "summary").unwrap().clone();
    let max_words = &summary["inputSchema"]["properties"]["max_words"];
    assert_eq!(max_words["type"], "integer", "{}", max_words);
    assert!(max_words.get("minimum").is_none(), "core still sends a floor: {}", max_words);
    assert!(max_words["description"].as_str().is_some_and(|d| d.contains("Under 100") && d.contains("40")), "{}", max_words);
    assert_ne!(r[1]["result"]["isError"], true, "{}", r[1]);
    assert!(text(&r[1]).lines().next().unwrap().ends_with(" of 60 words)"), "{}", text(&r[1]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_tool_left_out_is_refused_by_name() {
    let dir = scratch_copy("ecommerce");
    let bundle = serde_json::json!({ "files": [{ "path": "glossary/extra.yaml", "content": "terms:\n  - term: zz-refused\n    means: Order\n" }], "reason": "r" });
    let r = run(&dir, &["--no-examples", "--tools", "core", "--allow-edit"], &[call(1, "search", serde_json::json!({ "query": "order" })), call(2, "query", serde_json::json!({ "sql": "select 1" })), call(3, "propose_bundle", bundle)]);
    for (one, name) in r.iter().zip(["search", "query", "propose_bundle"]) {
        assert_eq!(one["result"]["isError"], true, "{}", one);
        assert_eq!(text(one), format!("`{}` is not offered here: this server was started with --tools core. It offers: summary, where_is, constraints_for, validate, propose_patch.", name));
    }
    assert!(proposals_of(&dir).is_empty(), "nothing ran: nothing queued");
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap_or_default().contains("zz-refused") && !dir.join("glossary/extra.yaml").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn core_tools_take_every_argument_they_always_took() {
    let a = scratch_copy("ecommerce");
    let b = scratch_copy("ecommerce");
    let calls = vec![
        call(1, "validate", serde_json::json!({ "action": "cancel_order", "inputs": { "order": "ORD-1001" }, "kinds": {}, "metrics": { "managed_starts": 7 }, "caller": "support-agent" })),
        call(2, "summary", serde_json::json!({ "area": "Fulfilment", "include_private": true })),
        call(3, "where_is", serde_json::json!({ "type": "Order", "include_private": true })),
        call(4, "constraints_for", serde_json::json!({ "name": "refund_order", "offset": 1, "limit": 2, "include_private": true })),
        call(5, "propose_patch", serde_json::json!({ "op": "add_property", "type": "Order", "property": "gift_note", "datatype": "string", "description": "A note for a gift.", "reason": "The user said so.", "include_private": true })),
    ];
    let core = run(&a, &["--no-examples", "--tools", "core"], &calls);
    let all = run(&b, &["--no-examples"], &calls);
    for i in 0..4 {
        // each copy answers with its own folder in it
        let (one, two) = (text(&core[i]).replace(a.to_str().unwrap(), "<dir>"), text(&all[i]).replace(b.to_str().unwrap(), "<dir>"));
        assert_eq!(one, two, "call {} answers the same in core", i + 1);
    }
    assert_eq!(core[4]["result"]["isError"], all[4]["result"]["isError"], "{}", core[4]);
    let (pa, pb) = (proposals_of(&a), proposals_of(&b));
    assert_eq!(pa.len(), 1, "an op outside core's four still works: {}", text(&core[4]));
    assert_eq!((pa[0]["file"].clone(), pa[0]["summary"].clone()), (pb[0]["file"].clone(), pb[0]["summary"].clone()));
    let _ = fs::remove_dir_all(&a);
    let _ = fs::remove_dir_all(&b);
}

#[test]
fn tools_stable_sends_the_stable_tools_in_full() {
    let dir = scratch_copy("ecommerce");
    let (_, every) = offered(&dir, &["--no-examples"]);
    let (text_stable, stable) = offered(&dir, &["--no-examples", "--tools", "stable"]);
    const STABLE: [&str; 11] = ["spaces", "summary", "search", "list", "describe", "constraints_for", "validate", "where_is", "match_file", "learn_file", "propose_patch"];
    let want: Vec<String> = names_of(&every).into_iter().filter(|n| STABLE.contains(&n.as_str())).collect();
    assert_eq!(names_of(&stable), want, "the stable tools, in the order the full list gives them");
    assert_eq!(stable.len(), 10, "the 11 stable tools less `spaces`, on one space: {:?}", names_of(&stable));
    for t in &stable {
        assert_eq!(Some(t), every.iter().find(|x| x["name"] == t["name"]), "{} is sent in full", t["name"]);
    }
    assert!(text_stable.ends_with(&format!(" This server offers only these tools: {}.", names_of(&stable).join(", "))), "{}", text_stable);
    // with the shipped examples beside it, `spaces` is one of them
    let (_, two) = offered(&dir, &["--tools", "stable"]);
    assert_eq!(two.len(), 11);
    assert!(names_of(&two).contains(&"spaces".to_string()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_list_sends_exactly_those_tools() {
    let dir = scratch_copy("ecommerce");
    let (_, tools) = offered(&dir, &["--no-examples", "--tools", "validate,summary"]);
    assert_eq!(names_of(&tools), ["validate", "summary"], "in the order given");
    let r = run(&dir, &["--no-examples", "--tools", "summary,validate"], &[call(1, "where_is", serde_json::json!({ "type": "Order" }))]);
    assert_eq!(r[0]["result"]["isError"], true);
    assert_eq!(text(&r[0]), "`where_is` is not offered here: this server was started with --tools summary,validate. It offers: summary, validate.");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_set_without_a_propose_tool_cannot_propose() {
    let dir = scratch_copy("ecommerce");
    let before = fs::read_to_string(dir.join("types/order.yaml")).ok();
    let r = run(&dir, &["--no-examples", "--allow-edit", "--tools", "summary,where_is,validate"], &[call(1, "propose_patch", serde_json::json!({ "op": "add_term", "term": "zz-basket", "means": "Order", "reason": "r" }))]);
    assert_eq!(r[0]["result"]["isError"], true, "{}", r[0]);
    assert!(text(&r[0]).starts_with("`propose_patch` is not offered here"), "{}", text(&r[0]));
    assert!(proposals_of(&dir).is_empty());
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap_or_default().contains("zz-basket"));
    assert_eq!(fs::read_to_string(dir.join("types/order.yaml")).ok(), before);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn without_tools_nothing_changes() {
    let dir = scratch_copy("ecommerce");
    let plain = run(&dir, &["--no-examples"], &[serde_json::from_str(INIT).unwrap(), serde_json::from_str(LIST).unwrap()]);
    let all = run(&dir, &["--no-examples", "--tools", "all"], &[serde_json::from_str(INIT).unwrap(), serde_json::from_str(LIST).unwrap()]);
    assert_eq!(plain, all, "--tools all is the default, byte for byte");
    let tools = plain[1]["result"]["tools"].as_array().unwrap();
    // a build without DuckDB offers no `query` or `tables` (0.4.21)
    let want: Vec<&str> = ALL_ON_ONE_SPACE.iter().copied().filter(|t| cfg!(feature = "duckdb") || !matches!(*t, "query" | "tables")).collect();
    assert_eq!(names_of(tools), want);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn core_on_two_spaces_takes_space_and_sends_no_spaces_tool() {
    let dir = scratch_copy("ecommerce");
    // your space and the built-in examples: core offers the examples only with --examples (#57)
    let (_, tools) = offered(&dir, &["--tools", "core", "--examples"]);
    assert_eq!(names_of(&tools), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
    for t in &tools {
        let space = &t["inputSchema"]["properties"]["space"];
        assert!(space.is_object() && space.get("enum").is_none(), "{} takes `space`: {}", t["name"], t);
        assert!(space["description"].as_str().unwrap().starts_with("Which space"), "{}", space);
    }
    let _ = fs::remove_dir_all(&dir);
}
