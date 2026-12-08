//! Grades for entities, links, actions, functions and sources (format 5 spec D5 and E3, build step
//! 10c), end to end with the real binary on made-up spaces written in a temp folder: Accept and
//! Mark as checked write each kind's section of `trust.yaml`; a change made behind a grade's back
//! is W113; a check keeps who first accepted (`accepted_by`, `accepted_at`); a 1.0 build reads a
//! file with all nine sections and writes them all back; a person's word-only edit keeps a checked
//! action checked; an agent's action reads proposed; and grades 0.3.6 wrote for the four first
//! kinds in a format 4 space still match after `lorefile migrate`.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A made-up space in its own temp folder, removed when the test ends.
struct Space(PathBuf);

impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-grades5-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let sp = Space(d);
        for (rel, text) in files {
            sp.write(rel, text);
        }
        sp
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
    /// Change a file by hand, behind every grade's back.
    fn edit(&self, rel: &str, from: &str, to: &str) {
        let t = self.read(rel);
        assert!(t.contains(from), "{} has no `{}`: {}", rel, from, t);
        self.write(rel, &t.replacen(from, to, 1));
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

/// `lorefile <args>` on the space: (ok, stdout, stderr).
fn run(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let o = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// `lorefile <args>` that must succeed; its stderr (where a grade's ✓ line goes).
fn ok(dir: &Path, args: &[&str]) -> String {
    let (ok, out, err) = run(dir, args);
    assert!(ok, "{:?}: {}{}", args, out, err);
    err
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let o = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

/// trust.yaml as "section:name" → its line ("actions:refund_order" → "{ grade: accepted, … }").
fn trust_lines(dir: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(dir.join("trust.yaml")).unwrap_or_default();
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        if let Some(k) = line.strip_prefix("  ").filter(|l| !l.starts_with(' ') && l.ends_with(':')) {
            section = k.trim_end_matches(':').to_string();
        } else if let Some(rest) = line.strip_prefix("    ").filter(|r| !r.starts_with("- ")) {
            if let Some((name, v)) = rest.split_once(": ") {
                out.insert(format!("{}:{}", section, name.trim_matches('"')), v.to_string());
            }
        }
    }
    out
}

/// The `of:` of a trust.yaml line.
fn of(line: &str) -> String {
    line.split("of: \"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_string()
}

/// A small shop in format 5: one of each kind that carries a grade, a website source among them.
fn shop() -> Vec<(&'static str, &'static str)> {
    vec![
        ("ontology.yaml", "name: shop\nformat: 5\nareas:\n  - name: Orders\n    description: What the shop sells.\n    entities: [Order, Customer]\n"),
        ("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\ndescription: The shop's exports.\nowner: Sam\n"),
        (
            "sources/social.yaml",
            "connection: social\nkind: website\ndescription: The shop's page on a social network.\nurl: https://social.example\naccount: Acme Shop\npages:\n  posts: /acme/posts/*\nnotes:\n  - The account switcher is the avatar, top right.\n",
        ),
        (
            "types/order.yaml",
            "entity: Order\ndescription: One order from the shop.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  total: { type: number, description: What it cost. }\n  customer_id: string\nsource:\n  connection: shop\n  table: orders\n",
        ),
        (
            "types/customer.yaml",
            "entity: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true, description: The id. }\nrelationships:\n  places: { to: Order, cardinality: one-to-many, description: The orders they placed. }\n",
        ),
        ("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\napprovals: [{ by: Owner }]\ndoes: send_refund\n"),
        ("functions/send_refund.yaml", "function: send_refund\ndescription: Sends the refund through the payments tool.\ninputs: { order: Order }\nruns: { kind: manual }\nowner: Sam\n"),
        ("logic/metrics.yaml", "metrics:\n  - metric: money_taken\n    description: Money taken.\n    owner: Sam\n    source: { connection: shop, table: orders, measure: sum(total) }\n"),
        ("glossary.yaml", "terms:\n  - term: purchase\n    means: Order\n"),
        (
            "constraints/rules.yaml",
            "constraints:\n  - id: ORD-001\n    name: An order costs something\n    applies_to: Order\n    rule: total > 0\n    severity: block\n    rationale: A zero order is a test order.\n    owner: Sam\n",
        ),
        ("data/orders.csv", "order_id,total,customer_id\no1,10,c1\n"),
    ]
}

/// The five kinds format 5 grades, as (kind, a name in `shop()`, its section in trust.yaml).
const FIVE: [(&str, &str, &str); 5] = [("entity", "Order", "entities"), ("link", "Customer.places", "links"), ("action", "refund_order", "actions"), ("function", "send_refund", "functions"), ("source", "social", "sources")];

#[test]
fn each_new_kind_is_accepted_into_its_section_and_a_change_behind_its_back_is_w113() {
    let sp = Space::new("accept", &shop());
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", errors(&ds));
    // the old spelling still finds the entity's binding; the entity itself is asked for by its kind
    assert!(ok(&sp.0, &["trust", "accept", "Order", "--by", "Sam"]).contains("source of Order is accepted, by Sam via CLI"));
    for (kind, name, _) in FIVE {
        let err = ok(&sp.0, &["trust", "accept", name, "--kind", kind, "--by", "Sam"]);
        assert!(err.contains(&format!("{} {} is accepted, by Sam via CLI", kind, name)), "{}", err);
    }
    let lines = trust_lines(&sp.0);
    for (_, name, section) in FIVE.iter().copied().chain([("binding", "Order", "bindings")]) {
        let line = lines.get(&format!("{}:{}", section, name)).unwrap_or_else(|| panic!("no {}:{} in {}", section, name, sp.read("trust.yaml")));
        assert!(line.starts_with("{ grade: accepted, by: \"Sam via CLI\", at: \"") && of(line).len() == 12, "{}", line);
    }
    let t = cli(&sp.0, &["trust"]);
    assert_eq!(t["by_kind"]["action"]["accepted"], 1, "{}", t["by_kind"]);
    assert!(coded(&diags(&sp.0), "W113").is_empty());

    // each changed by hand, behind its grade's back
    sp.edit("actions/refund.yaml", "by: Owner", "by: Store manager");
    sp.edit("types/order.yaml", "  customer_id: string\n", "  customer_id: string\n  note: string\n");
    sp.edit("types/customer.yaml", "one-to-many", "many-to-many");
    sp.edit("functions/send_refund.yaml", "owner: Sam\n", "owner: Sam\noutputs: { refund_id: string }\n");
    // a website's pages and notes are graded with the source
    sp.edit("sources/social.yaml", "notes:\n", "notes:\n  - Refunds show under Payments, not Orders.\n");
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", errors(&ds));
    let w = coded(&ds, "W113");
    for (kind, name, _) in FIVE {
        assert!(w.iter().any(|m| m.starts_with(&format!("{} {} changed since it was accepted (Sam, ", kind, name))), "{} {}: {:?}", kind, name, w);
    }
    // a field is graded with its entity; the entity's binding is graded on its own, and still counts
    assert!(!w.iter().any(|m| m.starts_with("source of Order")), "{:?}", w);
    assert_eq!(w.len(), 5, "{:?}", w);
    let link = ds.iter().find(|d| d["code"] == "W113" && d["message"].as_str().unwrap_or("").starts_with("link ")).unwrap();
    assert_eq!(link["file"], "trust.yaml");
    let (_, out, _) = run(&sp.0, &["trust"]);
    assert!(out.contains("changed since a person graded it (5)") && out.contains("accepted (1)"), "{}", out);
    assert!(out.lines().any(|l| l.trim_start().starts_with("action ") && l.contains(" refund_order ") && l.contains("Changed since it was accepted on ")), "{}", out);
}

#[test]
fn a_check_replaces_an_accepted_record_and_keeps_who_first_accepted_it() {
    let sp = Space::new("check", &shop());
    ok(&sp.0, &["trust", "accept", "refund_order", "--kind", "action", "--by", "Sam"]);
    // the day it was accepted is kept, not the check's: date the acceptance back (`at` is no part
    // of what was graded, so the grade still counts)
    let line = trust_lines(&sp.0)["actions:refund_order"].clone();
    let at = line.split("at: \"").nth(1).and_then(|r| r.split('"').next()).unwrap().to_string();
    sp.write("trust.yaml", &sp.read("trust.yaml").replace(&format!("at: \"{}\"", at), "at: \"2026-11-20\""));
    assert!(coded(&diags(&sp.0), "W113").is_empty());
    // no kind needed: no metric, binding, word or guardrail is called refund_order
    let err = ok(&sp.0, &["trust", "check", "refund_order", "--against", "shop", "--note", "Ran it on o1: the refund matched the till.", "--by", "Priya"]);
    assert!(err.contains("action refund_order is checked against shop, by Priya via CLI"), "{}", err);
    let line = trust_lines(&sp.0)["actions:refund_order"].clone();
    assert!(line.starts_with(&format!("{{ grade: checked, by: \"Priya via CLI\", at: \"{}\"", at)), "{}", line);
    assert!(line.ends_with("against: \"shop\", note: \"Ran it on o1: the refund matched the till.\", accepted_by: \"Sam via CLI\", accepted_at: \"2026-11-20\" }"), "{}", line);
    // checked again by someone else: who first accepted it stays
    ok(&sp.0, &["trust", "check", "refund_order", "--kind", "action", "--against", "shop", "--note", "Again for December.", "--by", "Lee"]);
    let line = trust_lines(&sp.0)["actions:refund_order"].clone();
    assert!(line.starts_with("{ grade: checked, by: \"Lee via CLI\"") && line.contains("accepted_by: \"Sam via CLI\", accepted_at: \"2026-11-20\""), "{}", line);
    // the list says both
    let t = cli(&sp.0, &["trust"]);
    let row = t["items"].as_array().unwrap().iter().find(|i| i["kind"] == "action" && i["name"] == "refund_order").cloned().unwrap();
    assert_eq!((row["grade"].as_str(), row["by"].as_str(), row["accepted_by"].as_str(), row["accepted_at"].as_str()), (Some("checked"), Some("Lee via CLI"), Some("Sam via CLI"), Some("2026-11-20")), "{}", row);
    // the same for a guardrail, one of the four first kinds, and a source
    ok(&sp.0, &["trust", "accept", "ORD-001", "--by", "Sam"]);
    ok(&sp.0, &["trust", "check", "ORD-001", "--against", "shop", "--note", "No zero orders in November.", "--by", "Priya"]);
    assert!(trust_lines(&sp.0)["guardrails:ORD-001"].contains(&format!("accepted_by: \"Sam via CLI\", accepted_at: \"{}\"", at)));
    ok(&sp.0, &["trust", "accept", "shop", "--kind", "source", "--by", "Sam"]);
    ok(&sp.0, &["trust", "check", "shop", "--kind", "source", "--against", "shop", "--note", "The export holds every order.", "--by", "Priya"]);
    assert!(trust_lines(&sp.0)["sources:shop"].starts_with("{ grade: checked, by: \"Priya via CLI\""));
    // a check still needs an acceptance first
    let (ok_, _, err) = run(&sp.0, &["trust", "check", "send_refund", "--against", "shop", "--note", "x", "--by", "Priya"]);
    assert!(!ok_ && err.contains("function send_refund is ungraded; a person accepts it first"), "{}", err);
    assert!(coded(&diags(&sp.0), "W113").is_empty());
    assert!(coded(&diags(&sp.0), "E018").is_empty());
}

#[test]
fn a_1_0_build_reads_all_nine_sections_and_writes_them_all_back() {
    // one of each of the nine kinds, accepted here: listed by kind
    let sp = Space::new("nine", &shop());
    for (name, kind) in [("money_taken", "metric"), ("Order", "binding"), ("purchase", "word"), ("ORD-001", "guardrail")] {
        ok(&sp.0, &["trust", "accept", name, "--kind", kind, "--by", "Sam"]);
    }
    for (kind, name, _) in FIVE {
        ok(&sp.0, &["trust", "accept", name, "--kind", kind, "--by", "Sam"]);
    }
    let text = sp.read("trust.yaml");
    let sections: Vec<&str> = text.lines().filter(|l| l.starts_with("  ") && !l.starts_with("   ") && l.ends_with(':')).map(|l| l.trim().trim_end_matches(':')).collect();
    assert_eq!(sections, ["metrics", "bindings", "terms", "guardrails", "entities", "links", "actions", "functions", "sources"], "in the file's order: {}", text);
    let t = cli(&sp.0, &["trust"]);
    let kinds: Vec<&str> = t["by_kind"].as_object().unwrap().keys().map(|k| k.as_str()).collect();
    assert_eq!(kinds, ["metric", "binding", "term", "guardrail", "entity", "link", "action", "function", "source"], "{}", t["by_kind"]);
    assert_eq!(t["counts"]["accepted"], 4, "the summary's counts stay the four first kinds': {}", t["counts"]);
    assert_eq!(t["items"].as_array().unwrap().iter().filter(|i| i["grade"] == "accepted").count(), 9);
    let (_, out, _) = run(&sp.0, &["trust"]);
    assert!(out.contains("accepted (9)"), "{}", out);
    for word in ["metric ", "data binding ", "word ", "guardrail ", "entity ", "link ", "action ", "function ", "source "] {
        assert!(out.lines().any(|l| l.trim_start().starts_with(word) && l.contains("Accepted by Sam on")), "{}: {}", word, out);
    }

    // a trust.yaml written elsewhere with all nine sections (the everything fixture's): every line
    // read, each naming something this space lacks (W114), and every one written back on a save
    let other = Space::new("nine-read", &shop());
    let fixture = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format5-everything/trust.yaml")).unwrap();
    other.write("trust.yaml", &fixture);
    let w = coded(&diags(&other.0), "W114");
    for words in ["metric revenue is accepted", "source of Project is accepted", "also-called word \"job\" is accepted", "guardrail PR-001 is checked", "entity Supplier is accepted", "link Supplier.supplies is proposed", "action refund_client is accepted", "function email_supplier is accepted", "source finance is checked"] {
        assert!(w.iter().any(|m| m.starts_with(words)), "{}: {:?}", words, w);
    }
    let (_, out, _) = run(&other.0, &["trust"]);
    assert!(out.contains("no longer exists: action refund_client (accepted in trust.yaml)") && out.contains("no longer exists: link Supplier.supplies (proposed in trust.yaml)"), "{}", out);
    let before = trust_lines(&other.0);
    assert_eq!(before.len(), 9, "{:?}", before);
    ok(&other.0, &["trust", "accept", "send_refund", "--by", "Sam"]);
    let after = trust_lines(&other.0);
    for (k, v) in &before {
        assert_eq!(after.get(k), Some(v), "{} is written back as it was", k);
    }
    assert!(after["functions:send_refund"].starts_with("{ grade: accepted, by: \"Sam via CLI\""));
    assert!(after["sources:finance"].ends_with("accepted_by: \"Studio lead via page\", accepted_at: \"2026-12-02\" }"), "{}", after["sources:finance"]);
}

// ---------------------------------------------------------------------------
// A person's edit from the page, and an agent's over MCP
// ---------------------------------------------------------------------------

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = bin()
        .args(["serve", "--dir", dir.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-auth", "--allow-edit", "--no-examples"])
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

/// One request: (status, body as JSON).
fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nX-Lorefile: write\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&text);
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

/// A person saves a file from the page (straight to the space, as a script's write is).
fn page_edit(port: u16, sp: &Space, rel: &str, from: &str, to: &str, by: &str) {
    let text = sp.read(rel);
    assert!(text.contains(from), "{}: {}", rel, text);
    let (status, r) = http(port, "POST", "/api/edit", Some(&json!({ "file": rel, "content": text.replacen(from, to, 1), "by": by })));
    assert!(status == 200 && r["written"] == true, "{}: {}", status, r);
}

#[test]
fn a_word_only_edit_keeps_a_checked_action_checked_as_for_a_guardrail() {
    let sp = Space::new("words", &shop());
    for name in ["refund_order", "ORD-001"] {
        ok(&sp.0, &["trust", "accept", name, "--by", "Sam"]);
        ok(&sp.0, &["trust", "check", name, "--against", "shop", "--note", "Ran it on o1.", "--by", "Priya"]);
    }
    let before = trust_lines(&sp.0);
    let srv = serve(&sp.0, 7971);
    // a person changes only words: the action's description, the guardrail's rationale
    page_edit(7971, &sp, "actions/refund.yaml", "description: Give money back.", "description: Give the money back to the customer.", "Lee");
    page_edit(7971, &sp, "constraints/rules.yaml", "rationale: A zero order is a test order.", "rationale: A zero order is one the till made to test itself.", "Lee");
    let after = trust_lines(&sp.0);
    for k in ["actions:refund_order", "guardrails:ORD-001"] {
        let (was, now) = (&before[k], &after[k]);
        assert!(now.starts_with("{ grade: checked, by: \"Priya via CLI\"") && now.contains("accepted_by: \"Sam via CLI\""), "{} stays checked: {}", k, now);
        assert_ne!(of(was), of(now), "{}: a fresh fingerprint for the new words", k);
        assert_eq!(was.split(", of: ").next(), now.split(", of: ").next(), "{}: the same record otherwise", k);
    }
    let (_, t) = http(7971, "GET", "/api/trust", None);
    let row = t["items"].as_array().unwrap().iter().find(|i| i["kind"] == "action" && i["name"] == "refund_order").cloned().unwrap();
    assert_eq!((row["grade"].as_str(), row["accepted_by"].as_str()), (Some("checked"), Some("Sam via CLI")), "{}", row);
    assert_eq!(t["by_kind"]["action"]["checked"], 1, "{}", t["by_kind"]);
    // a change to what its check reads (who approves) makes it accepted, by the person who made it
    page_edit(7971, &sp, "actions/refund.yaml", "by: Owner", "by: Store manager", "Lee");
    let line = trust_lines(&sp.0)["actions:refund_order"].clone();
    assert!(line.starts_with("{ grade: accepted, by: \"Lee via page\"") && !line.contains("accepted_by"), "{}", line);
    drop(srv);
    assert!(coded(&diags(&sp.0), "W113").is_empty());
}

#[test]
fn a_review_date_keeps_every_grade_and_its_fingerprint() {
    // #77: `review_by` is left out of what was graded, so a person setting one resets nothing
    let mut files = shop();
    files[0] = ("ontology.yaml", "name: shop\nformat: 5\npreview: [review-by]\nareas:\n  - name: Orders\n    description: What the shop sells.\n    entities: [Order, Customer]\n");
    let sp = Space::new("review-by", &files);
    for name in ["refund_order", "ORD-001", "money_taken"] {
        ok(&sp.0, &["trust", "accept", name, "--by", "Sam"]);
    }
    for name in ["refund_order", "ORD-001"] {
        ok(&sp.0, &["trust", "check", name, "--against", "shop", "--note", "Ran it on o1.", "--by", "Priya"]);
    }
    let before = trust_lines(&sp.0);
    let srv = serve(&sp.0, 8464);
    // by hand on the page, and through the op
    page_edit(8464, &sp, "actions/refund.yaml", "does: send_refund\n", "does: send_refund\nreview_by: 2027-06-30\n", "Lee");
    for (kind, name) in [("guardrail", "ORD-001"), ("metric", "money_taken"), ("entity", "Order")] {
        let (status, r) = http(8464, "POST", "/api/patch", Some(&json!({ "op": "set_review_by", "kind": kind, "name": name, "review_by": "2027-01-31", "by": "Lee" })));
        assert!(status == 200 && r["written"] == true, "{} {}: {}: {}", kind, name, status, r);
    }
    drop(srv);
    assert!(sp.read("constraints/rules.yaml").contains("review_by"), "{}", sp.read("constraints/rules.yaml"));
    assert_eq!(trust_lines(&sp.0), before, "every grade and fingerprint the same");
    assert!(coded(&diags(&sp.0), "W113").is_empty());
}

#[test]
fn an_action_an_agent_proposes_reads_proposed_and_an_agent_never_overwrites_an_accepted_one() {
    let sp = Space::new("agent", &shop());
    ok(&sp.0, &["trust", "accept", "refund_order", "--by", "Sam"]);
    let mut child = bin().args(["mcp", "--dir", sp.0.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let add = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_action","action":"cancel_order","description":"Cancel an order before it ships.","inputs":{"order":"Order"},"reason":"the user asked for it"}}});
        let change = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"propose_change","arguments":{"file":"actions/refund.yaml","content":"action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\napprovals: [{ by: Store manager }]\ndoes: send_refund\n","reason":"the user said so"}}});
        writeln!(stdin, "{}", add).unwrap();
        writeln!(stdin, "{}", change).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Json> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str::<Json>(l).ok()).collect();
    let text = |id: u64| -> Json { replies.iter().find(|r| r["id"] == id).and_then(|r| r["result"]["content"][0]["text"].as_str()).and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Json::Null) };
    let added = text(1);
    assert_eq!(added["written"], true, "{}", added);
    let line = trust_lines(&sp.0)["actions:cancel_order"].clone();
    assert!(line.starts_with("{ grade: proposed, by: \"agent via MCP\""), "{}", line);
    // named wherever proposed things are: the list, and the check's grade
    let (_, list, _) = run(&sp.0, &["trust"]);
    assert!(list.contains("proposed by an agent, not reviewed (1)") && list.contains("Unverified: an agent proposed this action on"), "{}", list);
    // an accepted action: the agent's change waits for a person
    let changed = text(2);
    assert_eq!(changed["written"], false, "{}", changed);
    assert!(changed["note"].as_str().unwrap_or("").contains("action refund_order is accepted (Sam, "), "{}", changed);
    assert!(sp.read("actions/refund.yaml").contains("by: Owner"));
    // a person accepts the proposed one
    assert!(ok(&sp.0, &["trust", "accept", "cancel_order", "--by", "Sam"]).contains("action cancel_order is accepted, by Sam via CLI"));
}

// ---------------------------------------------------------------------------
// E3: grades survive the move
// ---------------------------------------------------------------------------

/// A shop in format 4, as Lorefile 0.3.6 read it.
fn shop4() -> Vec<(&'static str, &'static str)> {
    vec![
        ("ontology.yaml", "name: shop\nformat: 4\ndomains:\n  - name: Orders\n    description: What the shop sells.\n    types: [Order, Customer]\n"),
        ("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\ndescription: The shop's exports.\nowner: Sam\nauthority: system_of_record\n"),
        (
            "types/order.yaml",
            "type: Order\ndescription: One order from the shop.\ndomain: Orders\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  total: { type: number, unit: USD, description: What it cost. }\n  status: { type: string, values: [placed, paid, refunded] }\n  customer_id: string\nrelationships:\n  placed_by: { to: Customer, cardinality: many-to-one, via: customer_id, description: Who placed it. }\nsource:\n  connection: shop\n  table: orders\n  columns: { total: amount }\n",
        ),
        ("types/customer.yaml", "type: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true }\n  email: { type: string, sensitivity: personal }\nsource:\n  connection: shop\n  table: customers\n"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\nrequires_approval_from: Store manager\n"),
        (
            "logic/metrics.yaml",
            "metrics:\n  - metric: revenue\n    description: Money taken from paid orders.\n    owner: Finance lead\n    basis: transactional\n    source: { connection: shop, table: orders, filter: \"status == 'paid'\", measure: sum(amount) }\n    decided:\n      - { by: Finance lead, at: 2026-11-20, statement: Count paid orders only. }\n  - metric: orders_placed\n    description: Orders placed.\n    grain: day\n    source: { connection: shop, table: orders, measure: count(*) }\n    variants:\n      - when: \"region == 'eu'\"\n        description: The EU shop's table.\n        source: { connection: shop, table: orders_eu, measure: count(*) }\n",
        ),
        ("glossary.yaml", "terms:\n  - term: purchase\n    means: Order\n    description: What the till calls an order.\n  - term: buyer\n    means: Customer\n    in: Orders\n"),
        (
            "constraints/rules.yaml",
            "constraints:\n  - id: ORD-001\n    name: An order costs something\n    applies_to: Order\n    rule: total > 0\n    severity: block\n    rationale: A zero order is a test order.\n    owner: Finance lead\n    tags: [money]\n  - id: ORD-002\n    name: A refund needs a paid order\n    applies_to: refund_order\n    rule: order.status == \"paid\"\n    severity: block\n    rationale: Nothing to give back otherwise.\n",
        ),
        ("data/orders.csv", "order_id,amount,status,customer_id,region\no1,10,paid,c1,eu\n"),
        ("data/orders_eu.csv", "order_id,amount,status,customer_id,region\no2,12,paid,c1,eu\n"),
        ("data/customers.csv", "customer_id,email\nc1,a@example.com\n"),
        ("trust.yaml", TRUST_036),
    ]
}

/// What Lorefile 0.3.6 (file format 4) wrote for `shop4()` with `lorefile trust accept` and
/// `lorefile trust check`: two metrics, two bindings, two words and two guardrails, two of them
/// checked. The fingerprints are 0.3.6's own.
const TRUST_036: &str = "# trust.yaml · who stands behind what in this space.
# Written by Lorefile when a person accepts or checks something. Not edited by hand; agents cannot change it.
trust:
  metrics:
    revenue: { grade: checked, by: \"Sam via CLI\", at: \"2026-12-03\", of: \"f5f0c52a2de4\", against: \"shop\", note: \"Same as the till for 1-7 Nov.\" }
    orders_placed: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"b49b63d4c4ff\" }
  bindings:
    Order: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"b3f5e7407538\" }
    Customer: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"04008d170c24\" }
  terms:
    purchase: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"6965d065e9b7\" }
    buyer: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"6d0bdf0f09fe\" }
  guardrails:
    ORD-001: { grade: checked, by: \"Sam via CLI\", at: \"2026-12-03\", of: \"fcefdebad26c\", against: \"shop\", note: \"Ran it on last month's orders.\" }
    ORD-002: { grade: accepted, by: \"Priya via CLI\", at: \"2026-12-03\", of: \"fceb2b7a7150\" }
";

#[test]
fn grades_0_3_6_wrote_for_the_four_first_kinds_still_match_after_migrate() {
    let sp = Space::new("e3", &shop4());
    let graded = |dir: &Path| -> Vec<(String, String, String)> {
        let t = cli(dir, &["trust"]);
        let mut v: Vec<(String, String, String)> = t["items"].as_array().unwrap().iter().filter(|i| i["grade"] != "ungraded" || i.get("changed_since").is_some()).map(|i| (i["kind"].as_str().unwrap().to_string(), i["name"].as_str().unwrap().to_string(), i["grade"].as_str().unwrap().to_string())).collect();
        v.sort();
        v
    };
    let want: Vec<(String, String, String)> = {
        let mut v: Vec<(String, String, String)> = [("metric", "revenue", "checked"), ("metric", "orders_placed", "accepted"), ("binding", "Order", "accepted"), ("binding", "Customer", "accepted"), ("term", "purchase", "accepted"), ("term", "buyer", "accepted"), ("guardrail", "ORD-001", "checked"), ("guardrail", "ORD-002", "accepted")].iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect();
        v.sort();
        v
    };
    // in memory: the format 4 space, read through the steps, keeps every grade
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", errors(&ds));
    assert_eq!(coded(&ds, "W157").len(), 1, "{:?}", ds);
    assert!(coded(&ds, "W113").is_empty() && coded(&ds, "W114").is_empty(), "{:?}", ds);
    assert_eq!(graded(&sp.0), want);
    // on disk: the move needs no fingerprint written again, so the file is as 0.3.6 left it
    let (moved, out, err) = run(&sp.0, &["migrate"]);
    assert!(moved, "{}{}", out, err);
    assert!(sp.read("ontology.yaml").contains("format: 5") && sp.read("types/order.yaml").starts_with("entity: Order"), "{}", sp.read("types/order.yaml"));
    assert!(sp.read("actions/refund.yaml").contains("approvals:"), "{}", sp.read("actions/refund.yaml"));
    assert_eq!(sp.read("trust.yaml"), TRUST_036, "the four first kinds' fingerprints are 0.3.6's");
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W157").is_empty(), "{:?}", ds);
    assert!(coded(&ds, "W113").is_empty() && coded(&ds, "W114").is_empty(), "{:?}", ds);
    assert_eq!(graded(&sp.0), want);
    // and the moved space takes the new kinds' grades beside them, leaving the four as they were
    ok(&sp.0, &["trust", "accept", "refund_order", "--by", "Priya"]);
    ok(&sp.0, &["trust", "accept", "Order", "--kind", "entity", "--by", "Priya"]);
    let text = sp.read("trust.yaml");
    assert!(text.starts_with(TRUST_036), "{}", text);
    assert!(text.contains("\n  entities:\n    Order: { grade: accepted, by: \"Priya via CLI\"") && text.contains("\n  actions:\n    refund_order: { grade: accepted, by: \"Priya via CLI\""), "{}", text);
}
