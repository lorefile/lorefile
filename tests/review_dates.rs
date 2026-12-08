//! Review dates (preview `review-by@1`, #77) on the real binary: `review_by:` on definitions and
//! decided facts, W166 in `validate`, the "Past review" line in `summary` (whole, by area, as a map
//! and under a word budget), `describe`'s sentence, a check's note with the verdict untouched,
//! `set_review_by` from an agent (it waits) and from the page (it writes), and a private item's name
//! held back. Every space here is made up (Sam, a solo consultant with a day rate).
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-review-dates-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// September 2026: after the day rate's date, before the payment terms'.
const SEPTEMBER: &str = "2026-09-15T09:00:00Z";
/// May 2026: before every date here.
const MAY: &str = "2026-05-01T09:00:00Z";

fn bin(now: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.env("LOREFILE_NOW", now);
    c
}

fn text(dir: &Path, now: &str, args: &[&str]) -> String {
    let o = bin(now).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn cli(dir: &Path, now: &str, args: &[&str]) -> Json {
    let o = bin(now).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

fn diags(dir: &Path, now: &str) -> Vec<Json> {
    cli(dir, now, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

const MANIFEST: &str = "name: sam\nformat: 5\npreview: [review-by]\nareas:\n  - name: Billing\n    description: Invoices and rates.\n    entities: [Client, Invoice]\n  - name: Work\n    description: The jobs.\n    entities: [Job]\n";
const CLIENT: &str = "entity: Client\ndescription: Someone Sam works for.\nproperties:\n  client_id: { type: string, key: true, description: The id. }\n  payment_terms: { type: string, description: Days to pay., review_by: 2026-11-01 }\n";
const INVOICE: &str = "entity: Invoice\ndescription: A bill Sam sends.\nproperties:\n  invoice_id: { type: string, key: true }\n  amount: { type: number, description: What is owed. }\n";
const JOB: &str = "entity: Job\ndescription: One piece of work.\nproperties:\n  job_id: { type: string, key: true }\n  days: { type: number, description: Days worked. }\n";
const RULES: &str = "constraints:\n  - id: INV-001\n    name: An invoice is for something\n    applies_to: Invoice\n    rule: amount > 0\n    severity: block\n    review_by: 2026-06-01\n";
const ACTIONS: &str = "actions:\n  - action: send_invoice\n    description: Send an invoice to a client.\n    inputs: { invoice: Invoice }\n";
const WORDS: &str = "terms:\n  - term: day rate\n    means: Job\n    description: What one day costs.\n    decided:\n      - by: Sam\n        at: 2026-01-10\n        statement: The day rate is 900 dollars.\n        review_by: 2026-06-30\n";

fn sam(tag: &str) -> Space {
    Space::new(tag, &[("ontology.yaml", MANIFEST), ("types/client.yaml", CLIENT), ("types/invoice.yaml", INVOICE), ("types/job.yaml", JOB), ("constraints/invoices.yaml", RULES), ("actions/invoices.yaml", ACTIONS), ("glossary.yaml", WORDS)])
}

#[test]
fn w166_names_each_past_date_and_nothing_before_it() {
    let sp = sam("w166");
    let ds = diags(&sp.0, SEPTEMBER);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    let mut w = coded(&ds, "W166");
    w.sort();
    assert_eq!(
        w,
        vec![
            "decision 1 on word \"day rate\" is past its review date (2026-06-30). Look at it again, then set a new review_by.".to_string(),
            "guardrail \"INV-001\" is past its review date (2026-06-01). Look at it again, then set a new review_by.".to_string(),
        ]
    );
    let w166 = ds.iter().find(|d| d["code"] == "W166" && d["message"].as_str().unwrap_or("").contains("day rate")).unwrap();
    assert_eq!((w166["level"].as_str(), w166["file"].as_str()), (Some("warning"), Some("glossary.yaml")), "{}", w166);
    // the payment terms are due on 1 Nov: not yet in September; in December all three are past
    assert_eq!(coded(&diags(&sp.0, "2026-12-01T09:00:00Z"), "W166").len(), 3);
    assert!(coded(&diags(&sp.0, MAY), "W166").is_empty());
    // a review date that is no date is said once, and is never past
    fs::write(sp.0.join("constraints/invoices.yaml"), RULES.replace("2026-06-01", "next june")).unwrap();
    let w = coded(&diags(&sp.0, SEPTEMBER), "W166");
    assert!(w.iter().any(|m| m == "`review_by: next june` on guardrail \"INV-001\" is not a date like 2026-06-30, so it is never past. Write a date."), "{:?}", w);
}

#[test]
fn the_key_without_the_preview_is_e037_and_a_space_without_dates_says_nothing() {
    let sp = sam("e037");
    fs::write(sp.0.join("ontology.yaml"), MANIFEST.replace("preview: [review-by]\n", "")).unwrap();
    let e = errors(&diags(&sp.0, SEPTEMBER));
    assert!(e.iter().any(|m| m.starts_with("E037 `review_by:` on guardrail INV-001 is a preview. Turn it on with `lorefile preview on review-by`")), "{:?}", e);
    assert!(e.iter().any(|m| m.starts_with("E037 `review_by:` on decision 1 of word day rate is a preview.")), "{:?}", e);
    assert!(e.iter().any(|m| m.starts_with("E037 `review_by:` on field Client.payment_terms is a preview.")), "{:?}", e);
    // the preview on and no date anywhere: W154 (nothing uses it), no W166, no line
    let plain = Space::new("plain", &[("ontology.yaml", MANIFEST), ("types/invoice.yaml", INVOICE), ("types/client.yaml", &CLIENT.replace(", review_by: 2026-11-01", "")), ("types/job.yaml", JOB)]);
    let ds = diags(&plain.0, SEPTEMBER);
    assert!(coded(&ds, "W166").is_empty() && coded(&ds, "W154").len() == 1, "{:?}", ds);
    assert!(!text(&plain.0, SEPTEMBER, &["summary"]).contains("Past review"));
}

#[test]
fn summary_says_past_review_in_every_form_and_marks_each_line() {
    let sp = sam("summary");
    let whole = text(&sp.0, SEPTEMBER, &["summary"]);
    assert!(whole.contains("Past review (2): INV-001 (since 1 Jun), day rate (since 30 Jun). Say \"past review\" when you use one of them.\n"), "{}", whole);
    let line = |t: &str, start: &str| t.lines().find(|l| l.starts_with(start)).map(str::to_string).unwrap_or_else(|| panic!("no line {:?} in\n{}", start, t));
    assert!(line(&whole, "- **INV-001**").contains("(Invoice) [PAST REVIEW]:"), "{}", whole);
    assert!(line(&whole, "- \"day rate\"").ends_with("[PAST REVIEW]"), "{}", whole);
    assert!(!line(&whole, "- **Client**").contains("PAST REVIEW"), "not due until November: {}", whole);
    // in December the payment terms too, and the Client line is marked
    let december = text(&sp.0, "2026-12-01T09:00:00Z", &["summary"]);
    assert!(december.contains("Past review (3): Client.payment_terms (since 1 Nov), INV-001 (since 1 Jun), day rate (since 30 Jun)."), "{}", december);
    assert!(line(&december, "- **Client**").contains("[PAST REVIEW]"), "{}", december);
    // before every date: nothing
    assert!(!text(&sp.0, MAY, &["summary"]).contains("PAST REVIEW") && !text(&sp.0, MAY, &["summary"]).contains("Past review"));
    // an area's summary names only what is in the area (MCP's `summary(area=…)`)
    let r = mcp(&sp.0, SEPTEMBER, &[("summary", json!({ "area": "Work" })), ("summary", json!({ "area": "Billing" }))]);
    assert!(reply(&r[0]).contains("Past review (1): day rate (since 30 Jun)."), "{}", reply(&r[0]));
    assert!(reply(&r[1]).contains("Past review (1): INV-001 (since 1 Jun)."), "{}", reply(&r[1]));
    // under a word budget, in the header
    for words in ["300", "60"] {
        let t = text(&sp.0, SEPTEMBER, &["summary", "--task", "send an invoice", "--max-words", words]);
        assert!(t.contains("Past review (2): INV-001 (since 1 Jun), day rate (since 30 Jun)."), "{}: {}", words, t);
        let used: usize = t.split_whitespace().count();
        assert!(used <= words.parse::<usize>().unwrap(), "{} words for a budget of {}: {}", used, words, t);
    }
    // the map form of a large space carries the line beside the Trust line
    let many: String = (0..160).map(|i| format!("  - entity: Part{}\n    description: Part {}.\n    properties:\n      part_id: {{ type: string, key: true }}\n", i, i)).collect();
    let big = Space::new("map", &[("ontology.yaml", "name: big\nformat: 5\npreview: [review-by]\n"), ("types/parts.yaml", &format!("entities:\n{}", many)), ("glossary.yaml", "terms:\n  - term: widget\n    means: Part1\n    review_by: 2026-02-01\n")]);
    let r = mcp(&big.0, SEPTEMBER, &[("summary", json!({}))]);
    let map = reply(&r[0]);
    assert!(map.contains("too many to list in one answer") && map.contains("Past review (1): widget (since 1 Feb). Say \"past review\" when you use it."), "{}", map);
}

#[test]
fn describe_says_the_sentence_and_a_check_notes_it_with_the_same_verdict() {
    let sp = sam("describe");
    let rule = cli(&sp.0, SEPTEMBER, &["describe", "INV-001"]);
    assert_eq!(rule["review_by"], "2026-06-01", "{}", rule);
    assert_eq!(rule["past_review"], "Past its review date (2026-06-01): look at it again.", "{}", rule);
    let client = cli(&sp.0, SEPTEMBER, &["describe", "Client"]);
    let terms = client["properties"].as_array().unwrap().iter().find(|p| p["name"] == "payment_terms").cloned().unwrap();
    assert_eq!(terms["review_by"], "2026-11-01", "{}", terms);
    assert!(terms.get("past_review").is_none(), "not past in September: {}", terms);
    // a decision's review date is in its `words`, once past
    let r = mcp(&sp.0, SEPTEMBER, &[("list", json!({ "kind": "decision" }))]);
    assert!(reply(&r[0]).contains("word day rate · Sam, 2026-01-10"), "{}", reply(&r[0]));
    assert!(text(&sp.0, SEPTEMBER, &["describe", "INV-001"]).contains("Past its review date (2026-06-01): look at it again."));
    // a check: the rule it ran is past review; the verdict, the summary and the results are the same as with no date
    let check = |dir: &Path| cli(dir, SEPTEMBER, &["check", "send_invoice", "invoice={\"invoice_id\":\"i1\",\"amount\":0}"]);
    let with = check(&sp.0);
    let without = Space::new("no-dates", &[("ontology.yaml", MANIFEST), ("types/client.yaml", CLIENT), ("types/invoice.yaml", INVOICE), ("types/job.yaml", JOB), ("constraints/invoices.yaml", &RULES.replace("    review_by: 2026-06-01\n", "")), ("actions/invoices.yaml", ACTIONS), ("glossary.yaml", WORDS)]);
    let plain = check(&without.0);
    assert_eq!(with["verdict"], "fail", "{}", with);
    for k in ["verdict", "summary", "results"] {
        assert_eq!(with[k], plain[k], "{} differs", k);
    }
    let notes: Vec<&str> = with["notes"].as_array().unwrap().iter().filter_map(|n| n.as_str()).collect();
    assert!(notes.contains(&"guardrail \"INV-001\" is past its review date (2026-06-01)."), "{:?}", notes);
    assert!(!plain["notes"].to_string().contains("review date"));
}

#[test]
fn set_review_by_from_an_agent_waits_and_from_the_page_writes() {
    let sp = sam("set");
    // an agent's, even with edits on: a review date says a person looked again
    let r = mcp(&sp.0, SEPTEMBER, &[("propose_patch", json!({ "op": "set_review_by", "kind": "guardrail", "name": "INV-001", "review_by": "2027-06-01" }))]);
    let said = reply(&r[0]);
    assert!(said.contains("waits for a person") || said.contains("queued"), "{}", said);
    assert!(said.contains("only a person says a definition was looked at again"), "{}", said);
    assert!(sp.read("constraints/invoices.yaml").contains("review_by: 2026-06-01"), "{}", sp.read("constraints/invoices.yaml"));
    // a person's, through the page: written, and W166 goes
    let _srv = serve(&sp.0, 8463);
    let (status, j) = http(8463, "POST", "/api/patch", &json!({ "op": "set_review_by", "kind": "guardrail", "name": "INV-001", "review_by": "2027-06-01", "by": "Sam" }));
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["summary"], "set the review date of guardrail INV-001 to 2027-06-01", "{}", j);
    let rules = sp.read("constraints/invoices.yaml");
    assert!(rules.contains("review_by: 2027-06-01") || rules.contains("review_by: '2027-06-01'"), "{}", rules);
    // one decision by its id, and an empty date takes it out
    let words = sp.read("glossary.yaml").replace("      - by: Sam\n", "      - id: D-1\n        by: Sam\n");
    fs::write(sp.0.join("glossary.yaml"), words).unwrap();
    let _ = http(8463, "POST", "/api/reload", &json!({}));
    let (status, j) = http(8463, "POST", "/api/patch", &json!({ "op": "set_review_by", "kind": "word", "name": "day rate", "decision": "D-1", "review_by": "", "by": "Sam" }));
    assert_eq!(status, 200, "{}", j);
    assert!(!sp.read("glossary.yaml").contains("review_by"), "{}", sp.read("glossary.yaml"));
    let w = coded(&diags(&sp.0, SEPTEMBER), "W166");
    assert!(w.is_empty(), "{:?}", w);
    // not a date, and a space without the preview, are refused in words
    let (status, j) = http(8463, "POST", "/api/patch", &json!({ "op": "set_review_by", "kind": "guardrail", "name": "INV-001", "review_by": "soon", "by": "Sam" }));
    assert!(status >= 400 && j["error"].as_str().unwrap_or("").contains("is a date like 2026-06-30"), "{}: {}", status, j);
}

#[test]
fn a_private_items_review_line_is_held_back_without_include_private() {
    let sp = sam("private");
    fs::write(sp.0.join("constraints/invoices.yaml"), RULES.replace("    severity: block\n", "    severity: block\n    private: true\n")).unwrap();
    let public = text(&sp.0, SEPTEMBER, &["summary"]);
    assert!(public.contains("Past review (1): day rate (since 30 Jun).") && !public.contains("INV-001"), "{}", public);
    let all = text(&sp.0, SEPTEMBER, &["summary", "--include-private"]);
    assert!(all.contains("Past review (2): INV-001 (since 1 Jun), day rate (since 30 Jun)."), "{}", all);
}

// ---------------- helpers: MCP over stdio, a served space ----------------

fn mcp(dir: &Path, now: &str, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut child = bin(now).args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn reply(r: &Json) -> String {
    r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = bin(SEPTEMBER)
        .args(["serve", "--dir", dir.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-auth", "--allow-edit", "--no-examples", "--no-commit-edits"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, body: &Json) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let text = body.to_string();
    let req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nContent-Length: {}\r\n\r\n{}", method, path, port, text.len(), text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

fn dechunk(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}
