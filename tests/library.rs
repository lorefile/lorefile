//! The library (`lorefile::Space`, specs/2026-12-03-library-crate.md, section 9) beside the
//! program: each function answers what the program answers for the same space (the binary is run
//! beside it and compared), `plan` writes nothing, and a proposal the library queues reaches a
//! person on the page and only a person accepts it. What needs no program (private definitions
//! held back, `plan`'s secrets, what `propose` refuses) is in tests/library_alone.rs, which CI also
//! runs with the library alone; the pinned verdicts are in tests/library_pins.rs (its own process:
//! they set the clock).
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;
#[path = "support/library_common.rs"]
mod common;

use agent::Agent;
use common::*;
use lorefile::{Change, Decider, Error, Inputs, Note, Space, SummaryAsk, Verdict};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const TOKEN: &str = "library-test-token-0123456789abcdef";
const AGENT: &str = "library-test-agent-token-0123456789abcdef";

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_AGENT_TOKEN");
    c
}

/// Every shipped folder: the examples and the packs.
fn folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if p.join("ontology.yaml").is_file() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn cli_json(dir: &Path, args: &[&str]) -> Json {
    let o = bin().arg("--json").args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

// ---------------- load and validate ----------------

#[test]
fn every_shipped_folder_loads_with_no_error_or_warning_and_validates_as_lorefile_validate_does() {
    for dir in folders() {
        let space = Space::load(&dir).unwrap_or_else(|e| panic!("{}: {}", dir.display(), e));
        let cli = cli_json(&dir, &["validate"]);
        let owner = space.include_private().validate();
        assert_eq!(serde_json::to_value(&owner).unwrap()["diagnostics"], cli["diagnostics"], "{}: the library's report is not `lorefile validate`'s", dir.display());
        assert_eq!(owner.ok(), cli["ok"].as_bool().unwrap(), "{}", dir.display());
        // every shipped folder is clean: no error and no warning, read either way
        assert!(space.validate().diagnostics().is_empty(), "{}: {:?}", dir.display(), space.validate().diagnostics());
        assert_eq!(space.dir(), dir.as_path());
        assert!(!space.includes_private() && space.include_private().includes_private());
    }
}

#[test]
fn load_refuses_what_it_cannot_read_and_says_e019_for_a_newer_format() {
    let s = Scratch::new("load");
    match Space::load(s.0.join("nowhere")) {
        Err(Error::NotFound { dir }) => assert_eq!(dir, s.0.join("nowhere")),
        other => panic!("a missing folder: {:?}", other.map(|_| ())),
    }
    assert!(matches!(Space::load(&s.0), Err(Error::NotFound { .. })), "a folder with no ontology.yaml");
    // a space in a format this copy doesn't read: no Space, and E019's sentence, as `lorefile validate` says it
    let (_s, dir) = Scratch::copy("newer", "examples/ecommerce", "shop");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap().replace("format: 5", "format: 6");
    fs::write(dir.join("ontology.yaml"), manifest).unwrap();
    let e = Space::load(&dir).expect_err("a format 6 space");
    let said = cli_json(&dir, &["validate"])["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == "E019").unwrap()["message"].as_str().unwrap().to_string();
    match &e {
        Error::NewerFormat { message } => assert_eq!(message, &said),
        other => panic!("not NewerFormat: {:?}", other),
    }
    assert_eq!(e.code(), Some("E019"));
    assert_eq!(e.to_string(), said);
    // and it carries into anything that takes a std error
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(e);
    assert!(boxed.to_string().contains("format 6"), "{}", boxed);
}

#[test]
fn uses_bases_resolve_as_in_the_program() {
    // a pack compiled into the crate, and a space beside the one loaded
    let s = Scratch::new("bases");
    let put = |rel: &str, text: &str| {
        let p = s.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("base/ontology.yaml", "name: base\nformat: 5\ndescription: What every client shares.\n");
    put("base/types/client.yaml", "entity: Client\ndescription: A client.\nproperties:\n  client_id: { type: string, key: true, description: The id. }\n");
    put("shop/ontology.yaml", "name: shop\nformat: 5\ndescription: A shop on Stripe.\nuses:\n  - { pack: stripe }\n  - { space: base }\n");
    let space = Space::load(s.0.join("shop")).unwrap();
    assert!(space.validate().ok(), "{:?}", space.validate().diagnostics());
    assert_eq!(space.where_is("StripeCharge").unwrap().entity, "StripeCharge");
    assert_eq!(space.where_is("Client").unwrap().entity, "Client");
    let cli = cli_json(&s.0.join("shop"), &["where", "StripeCharge"]);
    assert_eq!(space.where_is("StripeCharge").unwrap().detail, cli);
}

// ---------------- summary ----------------

#[test]
fn a_task_summary_that_names_a_row_is_the_programs_word_for_word() {
    // #69: the rows a task names are read through the same door in the library and the program
    let s = Scratch::new("task-rows");
    let put = |rel: &str, text: &str| {
        let p = s.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("ontology.yaml", "name: acme-shop\nformat: 5\ndescription: A small online shop.\n");
    put(
        "types/routine.yaml",
        "entity: Routine\ndescription: Something that happens on a schedule.\nproperties:\n  routine_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\n  schedule: { type: string, description: In words. }\n  owner_email: { type: string, sensitivity: personal, description: Who runs it. }\n  steps: { type: string, description: What it does in order. }\ninstances:\n  - { routine_id: restock-report, name: Restock report, schedule: every Monday 8am, owner_email: sam@acme.example, steps: \"1. Export low stock. 2. Email the supplier. 3. Log the order.\" }\n",
    );
    put("actions/run_routine.yaml", "action: run_routine\ndescription: Run one of the routines now.\ninputs:\n  routine: Routine\napprovals:\n  - by: Sam\n");
    let space = Space::load(&s.0).unwrap();
    for max in [150, 60] {
        let text = space.summary(&SummaryAsk::new().task("run the restock report").max_words(max)).unwrap();
        assert!(text.contains("\nRows\n  Routine restock-report: Restock report"), "{}", text);
        assert!(!text.contains("sam@acme.example"), "{}", text);
        let o = bin().args(["summary", "--task", "run the restock report", "--max-words", &max.to_string(), "--no-examples", "--dir"]).arg(&s.0).output().unwrap();
        assert_eq!(text, String::from_utf8_lossy(&o.stdout), "{} words: the task summary is not `lorefile summary --task`'s", max);
    }
}

#[test]
fn summary_is_mcps_without_the_history_line_and_the_task_summary_is_word_for_word() {
    for name in ["ecommerce", "supply-chain"] {
        let dir = root().join("examples").join(name);
        let space = Space::load(&dir).unwrap();
        let mut a = Agent::start(&dir);
        let plain = space.summary(&SummaryAsk::new()).unwrap();
        assert!(!plain.contains("History: "), "{}", plain);
        assert_eq!(without_history(&plain), without_history(&a.summary(json!({}))), "{}: the plain summary is not MCP's", name);
        let task = space.summary(&SummaryAsk::new().task("refund an order").max_words(300)).unwrap();
        assert_eq!(task, a.summary(json!({ "task": "refund an order", "max_words": 300 })), "{}: the task summary is not MCP's", name);
        let o = bin().args(["summary", "--task", "refund an order", "--max-words", "300", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
        assert_eq!(task, String::from_utf8_lossy(&o.stdout), "{}: the task summary is not `lorefile summary --task`'s", name);
    }
    let space = Space::load(root().join("examples/ecommerce")).unwrap();
    let mut a = Agent::start(&root().join("examples/ecommerce"));
    assert_eq!(space.summary(&SummaryAsk::new().area("Fulfilment")).unwrap().trim_end(), without_history(&a.summary(json!({ "area": "Fulfilment" }))));
    // under 100 words answers (#37), the library's text MCP's
    assert_eq!(space.summary(&SummaryAsk::new().max_words(50)).unwrap().trim_end(), without_history(&a.summary(json!({ "max_words": 50 }))));
    // refused in MCP's words
    for (ask, args) in [(SummaryAsk::new().area("Nowhere"), json!({ "area": "Nowhere" })), (SummaryAsk::new().task("  "), json!({ "task": "  " }))] {
        let (said, error) = a.call("summary", args.clone());
        assert!(error, "{}", args);
        match space.summary(&ask) {
            Err(Error::Refused { message }) => assert_eq!(message, said, "{}", args),
            other => panic!("{}: {:?}", args, other),
        }
    }
}

// ---------------- check ----------------

#[test]
fn check_gives_the_verdict_and_lines_lorefile_check_gives() {
    let dir = root().join("examples/ecommerce");
    let space = Space::load(&dir).unwrap();
    for customer in ["CUS-0107", "CUS-0103"] {
        let check = space.check("refund_order", &Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card()).set("customer", customer)).unwrap();
        let pm = format!("payment_method={}", card());
        let cust = format!("customer={}", customer);
        let cli = cli_json(&dir, &["check", "refund_order", "order=ORD-1007", "rma=RET-501", &pm, &cust]);
        // the whole answer, every field, with the CLI's names and values
        assert_eq!(serde_json::to_value(&check).unwrap(), cli, "{}", customer);
        assert_eq!(check.approval.as_ref().map(|a| a.of), Some(4));
    }
    // RT-005: the order's own customer passes, another customer fails on it alone
    let other = space.check("refund_order", &Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card()).set("customer", "CUS-0103")).unwrap();
    assert_eq!(other.verdict, Verdict::Fail);
    assert_eq!(other.results.iter().filter(|r| !r.passed).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["RT-005"]);
    // a caller said, and the kinds and metrics an input needs, reach the check as MCP takes them
    let said = space.check("cancel_order", &Inputs::new().set("order", json!({ "order_id": "O-9", "status": "placed", "total_usd": 50.0, "is_first_order": true })).caller("support-agent")).unwrap();
    assert_eq!(said.verdict, Verdict::Pass);
    let c = said.caller.as_ref().expect("the caller is said back");
    assert_eq!((c.name.as_str(), c.known_by.as_str()), ("support-agent", "said"));
    // an action that isn't there is refused
    assert!(matches!(space.check("refund_everything", &Inputs::new()), Err(Error::Refused { .. })));
}

#[test]
fn validate_gives_every_field_lorefile_validate_gives_and_a_pair_names_nothing_private() {
    let s = Scratch::new("pair");
    let fields = "properties:\n  id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\n  email: { type: string, description: The email. }\n  city: { type: string, description: The city. }\n  joined_on: { type: date, description: When they joined. }\n";
    fs::create_dir_all(s.0.join("types")).unwrap();
    fs::write(s.0.join("ontology.yaml"), "name: twins\nformat: 5\ndescription: Two names for one thing.\n").unwrap();
    fs::write(s.0.join("types/client.yaml"), format!("entity: Client\ndescription: Who buys.\n{}", fields)).unwrap();
    fs::write(s.0.join("types/customer.yaml"), format!("entity: Customer\ndescription: Who buys, again.\n{}", fields)).unwrap();
    let space = Space::load(&s.0).unwrap();
    let report = space.validate();
    assert!(report.diagnostics().iter().any(|d| d.code == "W116" && d.pair.as_ref().is_some_and(|p| p.iter().any(|x| x == "entity:Customer"))), "{:?}", report.diagnostics());
    assert_eq!(serde_json::to_value(&report).unwrap()["diagnostics"], cli_json(&s.0, &["validate"])["diagnostics"]);
    // either of the two private: a caller who didn't ask reads no name of it, the pair included
    for private in ["client", "customer"] {
        let other = if private == "client" { "customer" } else { "client" };
        fs::write(s.0.join(format!("types/{}.yaml", other)), format!("entity: {}\ndescription: Who buys.\n{}", if other == "client" { "Client" } else { "Customer" }, fields)).unwrap();
        let name = if private == "client" { "Client" } else { "Customer" };
        fs::write(s.0.join(format!("types/{}.yaml", private)), format!("entity: {}\ndescription: Who buys.\nprivate: true\n{}", name, fields)).unwrap();
        let space = Space::load(&s.0).unwrap();
        let text = serde_json::to_string(&space.validate()).unwrap();
        assert!(text.contains("W116") && !text.contains(name), "{} private: {}", name, text);
        let shown = serde_json::to_string(&space.include_private().validate()).unwrap();
        assert!(shown.contains(&format!("entity:{}", name)), "{}", shown);
    }
}

// ---------------- where_is ----------------

#[test]
fn where_is_answers_as_lorefile_where() {
    let dir = root().join("examples/ecommerce");
    let space = Space::load(&dir).unwrap();
    for entity in ["Order", "PaymentMethod"] {
        let w = space.where_is(entity).unwrap();
        let cli = cli_json(&dir, &["where", entity]);
        assert_eq!(w.detail, cli, "{}", entity);
        assert_eq!(w.entity, cli["type"].as_str().unwrap());
        assert_eq!(w.connection.as_deref(), cli["connection"].as_str());
        assert_eq!(w.source_kind.as_deref(), cli["kind"].as_str());
        assert_eq!(w.table.as_deref(), cli["table"].as_str());
        assert_eq!(w.readable_here, cli["readable_here"].as_bool());
        assert_eq!(w.hint.as_deref(), cli["hint"].as_str());
    }
    assert_eq!(space.where_is("PaymentMethod").unwrap().readable_here, Some(false));
    assert!(matches!(space.where_is("Nothing"), Err(Error::Refused { .. })));
}

// ---------------- plan and propose ----------------

#[test]
fn plan_writes_nothing_and_plans_what_propose_patch_queues() {
    let (_s, dir) = Scratch::copy("plan", "examples/ecommerce", "shop");
    let before = snapshot(&dir);
    let space = Space::load(&dir).unwrap();
    let plan = space.plan(&shopper()).unwrap();
    assert!(plan.ok, "{:?}", plan.diagnostics);
    assert_eq!(plan.files.len(), 1);
    assert!(plan.files[0].after.contains("shopper") && !plan.files[0].before.contains("shopper"), "{:?}", plan.files[0]);
    assert_eq!(plan.files[0].before, fs::read_to_string(dir.join(&plan.files[0].path)).unwrap());
    assert!(plan.summary.contains("shopper"), "{}", plan.summary);
    assert_eq!(snapshot(&dir), before, "plan changed the folder");
    assert!(!dir.join(".lorefile").exists(), "plan made .lorefile/");
    // what MCP propose_patch queues for the same op, on another copy
    let (_t, other) = Scratch::copy("plan-mcp", "examples/ecommerce", "shop");
    let mut a = Agent::start(&other);
    let said: Json = serde_json::from_str(&a.tool("propose_patch", json!({ "ops": [{ "op": "add_term", "term": "shopper", "means": "Customer", "description": "What the storefront team calls a customer." }], "reason": "r" }))).unwrap();
    let id = said["queued"].as_str().unwrap();
    let p: Json = serde_json::from_str(&fs::read_to_string(other.join(".lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap();
    let queued_text = if p["files"].as_array().is_some_and(|f| !f.is_empty()) { p["files"][0]["content"].clone() } else { p["content"].clone() };
    assert_eq!(json!(plan.files[0].after), queued_text);
    // an op that doesn't plan is refused, and nothing is written
    match space.plan(&Change::ops([json!({ "op": "add_term", "term": "x" })])) {
        Err(Error::Refused { message }) => assert!(message.contains("nothing was written"), "{}", message),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(snapshot(&dir), before);
}

/// A server this test started, stopped when dropped (a failed assertion included).
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = bin().args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-commit-edits", "--token", TOKEN, "--agent-token", AGENT]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

/// One HTTP/1.1 request: (status, headers, body).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    // a chunked body: the chunks joined
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut rest = body;
        while let Some((size, tail)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 || tail.len() < n {
                break;
            }
            out.push_str(&tail[..n]);
            rest = tail[n..].trim_start_matches("\r\n");
        }
        out
    } else {
        body.to_string()
    };
    (status, head.to_string(), body)
}

#[test]
fn a_proposal_the_library_queues_reaches_a_person_and_only_a_person_accepts_it() {
    let (_s, dir) = Scratch::copy("propose", "examples/ecommerce", "shop");
    let yaml_before: BTreeMap<PathBuf, Vec<u8>> = snapshot(&dir);
    let space = Space::load(&dir).unwrap();
    let queued = space.propose(&shopper(), &Note::new("Support asked what this means").from_agent("shop-assistant")).unwrap();
    assert!(queued.id.starts_with("p-"), "{:?}", queued);
    assert_eq!(queued.path, dir.join(".lorefile/proposals").join(format!("{}.json", queued.id)));
    assert!(queued.path.is_file());
    assert!(queued.note.contains("queued for review"), "{}", queued.note);
    assert_eq!(queued.files, ["glossary.yaml"]);
    // no YAML file changed: only .lorefile/ is new
    let after = snapshot(&dir);
    for (p, bytes) in &yaml_before {
        assert_eq!(after.get(p), Some(bytes), "{} changed", p.display());
    }
    assert!(after.keys().filter(|p| !yaml_before.contains_key(*p)).all(|p| p.starts_with(".lorefile")), "{:?}", after.keys().collect::<Vec<_>>());
    let p: Json = serde_json::from_str(&fs::read_to_string(&queued.path).unwrap()).unwrap();
    assert_eq!(p["status"], "pending");
    assert_eq!(p["via"], "agent via library (shop-assistant)");
    assert_eq!(p["reason"], "Support asked what this means");

    // the page lists it, the agent's token can't accept it, a person signed in can
    let port = 7750;
    let srv = serve(&dir, port);
    let (status, head, body) = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    assert_eq!(status, 200, "{}", body);
    let cookie = head.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap().split_once(':').unwrap().1.trim().split(';').next().unwrap().to_string();
    let (status, _, list) = http(port, "GET", "/api/proposals", &[("Cookie", &cookie)], "");
    assert_eq!(status, 200, "{}", list);
    let listed: Json = serde_json::from_str(&list).unwrap_or_else(|_| panic!("{}", list));
    let all = listed.as_array().cloned().or_else(|| listed["proposals"].as_array().cloned()).unwrap_or_default();
    let mine = all.iter().find(|x| x["id"] == queued.id.as_str()).unwrap_or_else(|| panic!("{} not listed: {}", queued.id, list));
    assert_eq!(mine["status"], "pending");
    assert_eq!(mine["via"], "agent via library (shop-assistant)");
    let accept = json!({ "id": queued.id, "by": "Sam" }).to_string();
    let bearer = format!("Bearer {}", AGENT);
    let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Authorization", &bearer), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &accept);
    assert_eq!(status, 403, "the agent token never accepts: {}", r);
    assert!(!fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("shopper"));
    let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &accept);
    assert_eq!(status, 200, "{}", r);
    assert!(r.contains("\"written\":true"), "{}", r);
    drop(srv);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("shopper"));
}

/// What `propose` refuses, and that the author is always an agent, is in tests/library_alone.rs:
/// here, the refusal of a format 4 space in the words MCP says.
#[test]
fn a_format_4_space_is_refused_in_mcps_words() {
    let (_t, old) = Scratch::copy("older", "tests/fixtures/format4-everything", "old");
    let before = snapshot(&old);
    let old_space = Space::load(&old).unwrap();
    let mut a = Agent::start(&old);
    let op = json!({ "op": "add_term", "term": "gig", "means": "Project", "description": "What the team calls a project." });
    let (said, error) = a.call("propose_patch", json!({ "ops": [op.clone()], "reason": "r" }));
    assert!(error, "{}", said);
    for e in [old_space.propose(&Change::ops([op.clone()]), &Note::new("r")).map(|_| ()), old_space.plan(&Change::ops([op])).map(|_| ())] {
        match e {
            Err(Error::Refused { message }) => assert_eq!(message, said),
            other => panic!("{:?}", other),
        }
    }
    drop(a);
    let mut now = snapshot(&old);
    now.retain(|p, _| !p.starts_with(".lorefile"));
    assert_eq!(now, before, "nothing written to the format 4 space");
}

// ---------------- private definitions ----------------

/// That no private definition reaches an answer unless asked for is in tests/library_alone.rs:
/// here, that the library's answers on the private fixture are MCP's, word for word.
#[test]
fn private_answers_are_mcps_word_for_word() {
    let (_s, dir) = Scratch::copy("private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let mut a = Agent::start(&dir);
    // summary: MCP's, with its footer; with include_private, MCP's with its "Private here" line
    let summary = space.summary(&SummaryAsk::new()).unwrap();
    assert_eq!(without_history(&summary), without_history(&a.summary(json!({}))));
    let full = owner.summary(&SummaryAsk::new()).unwrap();
    assert_eq!(without_history(&full), without_history(&a.summary(json!({ "include_private": true }))));
    // check: the summary MCP gives a caller who didn't ask
    let held = space.check("log_hours", &Inputs::new().set("engagement", "E-1").set("payer", "P-1")).unwrap();
    let mcp_held: Json = serde_json::from_str(&a.tool("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" } }))).unwrap();
    assert_eq!(serde_json::to_value(&held).unwrap()["summary"], mcp_held["summary"]);
}

// ---------------- the demo ----------------

#[test]
fn the_demo_program_runs_and_says_nothing_on_stderr() {
    // Cargo puts examples beside the program, in target/<profile>/examples/ (a test binary itself may
    // sit elsewhere: newer Cargo keeps them under target/<profile>/build/)
    let program = PathBuf::from(env!("CARGO_BIN_EXE_lorefile"));
    let exe = program.parent().unwrap().join("examples").join(format!("check_refund{}", std::env::consts::EXE_SUFFIX));
    // a run that picks targets (`cargo test --test library`) builds no example; CI's `cargo test` builds them all
    if !exe.is_file() && std::env::var_os("CI").is_none() {
        eprintln!("skipped: {} is not built (`cargo test` builds it with the other targets, or `cargo build --example check_refund`)", exe.display());
        return;
    }
    assert!(exe.is_file(), "{} is missing: `cargo test` builds it with the other targets", exe.display());
    let o = Command::new(&exe).arg(root().join("examples/ecommerce")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("CUS-0107: Pass") && out.contains("CUS-0103: Fail") && out.contains("RT-005"), "{}", out);
    assert!(out.contains("the app may refund now"), "{}", out);
    // a fraud-flagged customer: the rules hold and Risk must agree first, so the app doesn't refund yet
    let (_s, flagged) = Scratch::copy("demo-flagged", "examples/ecommerce", "shop");
    let rows = fs::read_to_string(flagged.join("data/customers.csv")).unwrap();
    let rows = rows.replace("CUS-0107,Grace Kim,grace@example.com,US,regular,2023-09-08,5,1021.0,false", "CUS-0107,Grace Kim,grace@example.com,US,regular,2023-09-08,5,1021.0,true");
    fs::write(flagged.join("data/customers.csv"), rows).unwrap();
    let o = Command::new(&exe).arg(&flagged).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("CUS-0107: Pass") && out.contains("ask first: Risk") && !out.contains("the app may refund now"), "{}", out);
}

/// #38: an MCP session inside an app answers as `lorefile mcp --no-examples --dir <space> --space
/// <id>` does, byte for byte, for the tools an agent reads with.
#[test]
fn a_session_answers_as_lorefile_mcp() {
    use lorefile::{McpOptions, McpSession};
    let (_s, dir) = Scratch::copy("session-vs-mcp", "examples/ecommerce", "shop");
    let lines: Vec<Json> = vec![
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "Test Client", "version": "1" }, "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Order" } } }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "search", "arguments": { "query": "refund" } } }),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "validate", "arguments": { "action": "cancel_order", "inputs": { "order": "ORD-1001" } } } }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "where_is", "arguments": { "type": "Order" } } }),
    ];
    let input: String = lines.iter().map(|l| format!("{}\n", l)).collect();
    let mut child = bin().args(["mcp", "--no-examples", "--space", "shop", "--dir"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let program = child.wait_with_output().unwrap().stdout;
    let mut session = McpSession::open(&dir, &McpOptions::new()).unwrap();
    let mut inside = Vec::new();
    session.run(std::io::Cursor::new(input), &mut inside).unwrap();
    assert_eq!(String::from_utf8(inside).unwrap(), String::from_utf8(program).unwrap());
}

/// #55: a session opened with `tools(Core)` and `acts_as` answers as `lorefile mcp --tools core
/// --as <caller>` does, byte for byte: the same core text, the same five tools, the same caller line.
#[test]
fn a_core_session_acting_as_a_caller_answers_as_lorefile_mcp_tools_core_as() {
    use lorefile::{McpOptions, McpSession, ToolSet};
    let (_s, dir) = Scratch::copy("session-core-vs-mcp", "tests/fixtures/verdicts/spaces/callers", "callers");
    let validate = |id: u64, caller: Option<&str>| {
        let mut args = json!({ "action": "send_report", "inputs": { "report": { "report_id": "R-1", "status": "final" } } });
        if let Some(c) = caller {
            args["caller"] = json!(c);
        }
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "validate", "arguments": args } })
    };
    let lines: Vec<Json> = vec![
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "Test Client", "version": "1" }, "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        validate(3, None),
        validate(4, Some("marketing-agent")),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "describe", "arguments": { "name": "Report" } } }),
    ];
    let input: String = lines.iter().map(|l| format!("{}\n", l)).collect();
    let mut child = bin().args(["mcp", "--no-examples", "--tools", "core", "--as", "reporting-agent", "--space", "callers", "--dir"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let program = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let mut session = McpSession::open(&dir, &McpOptions::new().tools(ToolSet::Core).acts_as("reporting-agent")).unwrap();
    let mut inside = Vec::new();
    session.run(std::io::Cursor::new(input), &mut inside).unwrap();
    let inside = String::from_utf8(inside).unwrap();
    // the refusal names who chose the set: the program's server, the app's session
    assert_eq!(inside, program.replace("this server was started with --tools core", "this session was opened with --tools core"));
    let replies: Vec<Json> = inside.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let checked = |n: usize| -> Json { serde_json::from_str(replies[n]["result"]["content"][0]["text"].as_str().unwrap()).unwrap() };
    assert_eq!(checked(2)["caller"], json!({ "name": "reporting-agent", "known_by": "connection", "allowed": true }));
    assert!(checked(3)["notes"].as_array().unwrap().iter().any(|n| n == "caller \"marketing-agent\" ignored: this connection is reporting-agent"), "{}", checked(3));
    assert!(inside.contains("`describe` is not offered here: this session was opened with --tools core."), "{}", inside);
}

// ---------------- learn_run (#32) ----------------

/// A newsletter space (tests/learn_run.rs): a Draft, and the action that sends it.
fn newsletter(tag: &str) -> (Scratch, PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("newsletter");
    for (rel, text) in [
        ("ontology.yaml", "name: newsletter\nversion: 0.1.0\nformat: 5\ndescription: A weekly newsletter.\n"),
        ("types/draft.yaml", "entity: Draft\ndescription: A newsletter being written.\nproperties:\n  draft_id: { type: string, key: true }\n  list_size: integer\n"),
        ("actions/send_newsletter.yaml", "# who may send, and when\naction: send_newsletter\ndescription: Send the week's newsletter.\ninputs:\n  draft: Draft\napprovals: [{ by: Editor }]\n"),
    ] {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    (s, dir)
}

/// tests/learn_run.rs's example call, as the tool's arguments and as a `Run`.
fn weekly(answers: Option<(&str, Vec<usize>)>) -> (Json, lorefile::Run) {
    let steps = [(14, "send_newsletter", "Refused: lists over 500 need approval"), (22, "observe", "Draft saved automatically (every 30s)"), (30, "observe", "Nothing cites this step, so it is never kept")];
    let claims = [
        json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "draft.list_size <= 500", "severity": "block", "rationale": "Big sends go to the manager first.", "evidence_step": 14 }),
        json!({ "op": "set_type_description", "type": "Draft", "text": "A newsletter being written. It autosaves every 30 seconds.", "evidence_step": 22 }),
    ];
    let mut args = json!({ "run_name": "weekly newsletter, 5 Dec", "run_at": "2026-11-28", "steps": steps.iter().map(|(n, a, r)| json!({ "n": n, "action": a, "result": r })).collect::<Vec<_>>(), "claims": claims, "reason": "Learned during the weekly newsletter run." });
    let mut run = lorefile::Run::new("weekly newsletter, 5 Dec", "2026-11-28");
    for (n, a, r) in steps {
        run = run.step(n, a, r);
    }
    for c in claims {
        run = run.claim(c);
    }
    run = run.reason("Learned during the weekly newsletter run.");
    if let Some((by, confirmed)) = answers {
        args["answers"] = json!({ "by": by, "confirmed": confirmed });
        run = run.answers(by, confirmed);
    }
    (args, run)
}

#[test]
fn learn_run_answers_as_mcp_learn_run() {
    let (_a, lib_dir) = newsletter("learn-lib");
    let (_b, mcp_dir) = newsletter("learn-mcp");
    let space = Space::load(&lib_dir).unwrap();
    let mut agent = Agent::start(&mcp_dir);
    // the dry run: the whole answer, exactly
    let (args, run) = weekly(None);
    let asked = space.learn_run(&run).unwrap();
    let said: Json = serde_json::from_str(&agent.tool("learn_run", args)).unwrap();
    assert_eq!(asked.detail, said);
    // saved: the same once the ids (they carry the time) are taken out
    let (args, run) = weekly(Some(("Dana", vec![1])));
    let mut learned = space.learn_run(&run).unwrap().detail;
    let mut saved: Json = serde_json::from_str(&agent.tool("learn_run", args)).unwrap();
    assert!(learned["queued"].is_string() && saved["queued"].is_string(), "{} {}", learned, saved);
    learned.as_object_mut().unwrap().remove("queued");
    saved.as_object_mut().unwrap().remove("queued");
    assert_eq!(learned, saved);
    // refused whole: the same sentence
    let (mut args, _) = weekly(Some(("Dana", vec![1])));
    args["run_at"] = json!("2099-01-01");
    let (text, error) = agent.call("learn_run", args);
    assert!(error, "{}", text);
    let future = lorefile::Run::new("weekly newsletter, 5 Dec", "2099-01-01").step(14, "send_newsletter", "Refused: lists over 500 need approval").step(22, "observe", "Draft saved automatically (every 30s)").step(30, "observe", "Nothing cites this step, so it is never kept");
    let (full, _) = weekly(None);
    let future = full["claims"].as_array().unwrap().iter().fold(future, |r, c| r.claim(c.clone())).reason("Learned during the weekly newsletter run.").answers("Dana", [1]);
    match space.learn_run(&future) {
        Err(Error::Refused { message }) => assert_eq!(message, text),
        other => panic!("{:?}", other),
    }
}

#[test]
fn a_run_the_library_queued_reaches_a_person_and_only_a_person_accepts_it() {
    let (_s, dir) = newsletter("learn-accept");
    let space = Space::load(&dir).unwrap();
    let (_, run) = weekly(Some(("Dana", vec![1])));
    let learned = space.learn_run(&run.from_agent("shop-assistant")).unwrap();
    let id = learned.queued.expect("queued");
    assert!(!fs::read_to_string(dir.join("actions/send_newsletter.yaml")).unwrap().contains("Large lists"));

    let port = 7973;
    let srv = serve(&dir, port);
    let (status, head, body) = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    assert_eq!(status, 200, "{}", body);
    let cookie = head.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap().split_once(':').unwrap().1.trim().split(';').next().unwrap().to_string();
    // pending, with its claims and the steps they cite
    let (status, _, review) = http(port, "GET", &format!("/api/proposals/{}/review", id), &[("Cookie", &cookie)], "");
    assert_eq!(status, 200, "{}", review);
    let rv: Json = serde_json::from_str(&review).unwrap();
    assert_eq!(rv["run"]["by"], "Dana", "{}", rv);
    assert_eq!(rv["run"]["claims"][0]["steps"][0]["result"], "Refused: lists over 500 need approval", "{}", rv);
    let accept = json!({ "id": id, "by": "Sam", "seen": rv["fingerprint"] }).to_string();
    // the agent's token never accepts; a person signed in does
    let bearer = format!("Bearer {}", AGENT);
    let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Authorization", &bearer), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &accept);
    assert_eq!(status, 403, "{}", r);
    let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &accept);
    assert_eq!(status, 200, "{}", r);
    drop(srv);
    let mut all = String::new();
    for (p, bytes) in snapshot(&dir) {
        if p.extension().is_some_and(|x| x == "yaml") && !p.starts_with(".lorefile") {
            all.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    assert!(all.contains("Large lists need approval") && all.contains("weekly newsletter, 5 Dec#14"), "the guardrail, with its decision pointing at step 14: {}", all);
    assert!(!all.contains("Refused: lists over 500"), "no step text in a YAML file: {}", all);
}

#[test]
fn learn_run_on_a_format_4_space_asks_but_does_not_save() {
    let (_t, old) = Scratch::copy("learn-older", "tests/fixtures/format4-everything", "old");
    let before = snapshot(&old);
    let space = Space::load(&old).unwrap();
    let args = |answers: bool| {
        let mut j = json!({ "run_name": "audit, 2 Dec", "run_at": "2026-12-02", "steps": [{ "n": 1, "action": "observe", "result": "Projects open from the dashboard" }], "claims": [{ "op": "set_type_description", "type": "Project", "text": "A piece of work for a client, opened from the dashboard.", "evidence_step": 1 }] });
        if answers {
            j["answers"] = json!({ "by": "Sam", "confirmed": [] });
        }
        j
    };
    let run = lorefile::Run::new("audit, 2 Dec", "2026-12-02").step(1, "observe", "Projects open from the dashboard").claim(args(false)["claims"][0].clone());
    let asked = space.learn_run(&run).unwrap();
    assert!(!asked.saved && !asked.questions.is_empty(), "{:?}", asked);
    let mut agent = Agent::start(&old);
    let (said, error) = agent.call("learn_run", args(true));
    assert!(error, "{}", said);
    match space.learn_run(&run.answers("Sam", [])) {
        Err(Error::Refused { message }) => {
            assert_eq!(message, said, "MCP's sentence");
            assert!(message.starts_with("This space is format 4."), "{}", message);
        }
        other => panic!("{:?}", other),
    }
    drop(agent);
    let mut now = snapshot(&old);
    now.retain(|p, _| !p.starts_with(".lorefile"));
    assert_eq!(now, before, "nothing written to the format 4 space");
}

// ---------------- accept and dismiss (#31) ----------------

/// A git program on this machine (CI's `history` job takes it away to prove the built-in needs none).
fn git_here() -> bool {
    Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `lorefile serve` that commits each accept, as a space with its own history does.
fn serve_with_history(dir: &Path, port: u16) -> Server {
    let child = bin().args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--allow-edit", "--token", TOKEN, "--agent-token", AGENT]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

/// Signed in to the page: the cookie.
fn sign_in(port: u16) -> String {
    let (status, head, body) = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    assert_eq!(status, 200, "{}", body);
    head.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).unwrap().split_once(':').unwrap().1.trim().split(';').next().unwrap().to_string()
}

/// The same three proposals in a space: a word (the library), a whole file (MCP `propose_change`)
/// and what a run taught (the library's `learn_run`).
fn three_proposals(dir: &Path) {
    let space = Space::load(dir).unwrap();
    space.propose(&Change::ops([json!({ "op": "add_term", "term": "issue", "means": "Draft", "description": "What the team calls a draft." })]), &Note::new("The team says issue").from_agent("shop-assistant")).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let mut agent = Agent::start_with(dir, &["--no-commit-edits"]);
    let (said, error) = agent.call("propose_change", json!({ "file": "types/subscriber.yaml", "content": "entity: Subscriber\ndescription: Someone the newsletter goes to.\nproperties:\n  subscriber_id: { type: string, key: true, description: The subscriber's id. }\n", "reason": "Lists are made of subscribers." }));
    assert!(!error, "{}", said);
    drop(agent);
    std::thread::sleep(Duration::from_millis(1100));
    let (_, run) = weekly(Some(("Dana", vec![1])));
    assert!(space.learn_run(&run.from_agent("shop-assistant")).unwrap().saved);
}

/// Every YAML file of a space, `trust.yaml` included, by path.
fn yaml_files(dir: &Path) -> BTreeMap<PathBuf, String> {
    snapshot(dir).into_iter().filter(|(p, _)| p.extension().is_some_and(|x| x == "yaml") && !p.starts_with(".lorefile") && !p.starts_with(".git")).map(|(p, b)| (p, String::from_utf8(b).unwrap())).collect()
}

#[test]
fn the_library_and_the_page_accept_alike() {
    // it sets its histories up, and compares their logs, with the git program
    if !git_here() {
        return;
    }
    let (_a, page_dir) = newsletter("alike-page");
    let (_b, lib_dir) = newsletter("alike-lib");
    for dir in [&page_dir, &lib_dir] {
        git(dir, &["init", "-q"]);
        fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "first"]);
        three_proposals(dir);
    }
    // copy B: the library, as Sam
    let lib = Space::load(&lib_dir).unwrap();
    let waiting = lib.proposals().unwrap();
    assert_eq!(waiting.len(), 3, "{:?}", waiting.iter().map(|w| &w.summary).collect::<Vec<_>>());
    for w in &waiting {
        assert!(w.acceptable, "{:?}", w);
        lib.accept(w, &Decider::person("Sam")).unwrap();
    }
    // copy A: the page, as Sam, in the same order
    let port = 7974;
    let srv = serve_with_history(&page_dir, port);
    let cookie = sign_in(port);
    let mut ids: Vec<(String, String)> = fs::read_dir(page_dir.join(".lorefile/proposals")).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| { let j: Json = serde_json::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap(); (j["created_at"].as_str().unwrap().to_string(), j["id"].as_str().unwrap().to_string()) }).collect();
    ids.sort();
    assert_eq!(ids.len(), 3);
    for (_, id) in &ids {
        let (status, _, review) = http(port, "GET", &format!("/api/proposals/{}/review", id), &[("Cookie", &cookie)], "");
        assert_eq!(status, 200, "{}", review);
        let rv: Json = serde_json::from_str(&review).unwrap();
        let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &json!({ "id": id, "by": "Sam", "seen": rv["fingerprint"] }).to_string());
        assert_eq!(status, 200, "{}", r);
    }
    drop(srv);
    // the same files, byte for byte; trust.yaml records who accepted each grade, so it differs only
    // in "Sam via page" against "Sam via library", as the record and the committer do
    let (page_files, lib_files) = (yaml_files(&page_dir), yaml_files(&lib_dir));
    assert_eq!(page_files.keys().collect::<Vec<_>>(), lib_files.keys().collect::<Vec<_>>());
    for (path, text) in &page_files {
        if path == Path::new("trust.yaml") {
            assert!(text.contains("by: \"Sam via page\"") && !text.contains("via library"), "{}", text);
            assert_eq!(text.replace("Sam via page", "Sam via library"), lib_files[path], "trust.yaml differs in more than who accepted");
            continue;
        }
        assert_eq!(text, &lib_files[path], "{} differs between the page's accept and the library's", path.display());
    }
    assert!(page_files.contains_key(Path::new("trust.yaml")));
    // the same commits: message and author (a run's accept is the person's own, as on the page, so
    // its author is the person too); the committer is the person, via page or via library
    let log = |dir: &Path, f: &str| git(dir, &["log", &format!("--format={}", f), "-3"]);
    assert_eq!(log(&page_dir, "%B%x00%an").replace("Sam via page", "Sam via library"), log(&lib_dir, "%B%x00%an"));
    assert!(log(&lib_dir, "%an").contains("agent via library (shop-assistant)") && log(&lib_dir, "%an").contains("agent via MCP"), "{}", log(&lib_dir, "%an"));
    assert_eq!(log(&page_dir, "%cn"), "Sam via page\nSam via page\nSam via page");
    assert_eq!(log(&lib_dir, "%cn"), "Sam via library\nSam via library\nSam via library");
    for (_, id) in &ids {
        let r: Json = serde_json::from_str(&fs::read_to_string(page_dir.join(".lorefile/proposals").join(format!("{}.json", id))).unwrap()).unwrap();
        assert_eq!(r["accepted_by"], "Sam via page");
    }
    for w in &waiting {
        let r: Json = serde_json::from_str(&fs::read_to_string(lib_dir.join(".lorefile/proposals").join(format!("{}.json", w.id))).unwrap()).unwrap();
        assert_eq!(r["accepted_by"], "Sam via library");
    }
}

/// #58: a notes import (`lorefile import --from-markdown`), accepted whole by the library on one
/// copy of a space and by the page's "Accept all" on another, writes the same files and makes the
/// same merge of `imports/<id>` on `main`.
#[test]
fn the_library_and_the_page_accept_a_notes_import_alike() {
    // it sets its histories up, and compares their logs, with the git program
    if !git_here() {
        return;
    }
    let (a, page_dir) = newsletter("import-alike-page");
    let (_b, lib_dir) = newsletter("import-alike-lib");
    for dir in [&page_dir, &lib_dir] {
        git(dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "first"]);
    }
    let notes = a.0.join("vault");
    let o = bin().args(["export", "--markdown", "--out"]).arg(&notes).args(["--no-examples", "--dir"]).arg(&lib_dir).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let note = notes.join("entities/Draft.md");
    let text = fs::read_to_string(&note).unwrap();
    fs::write(&note, text.replacen("A newsletter being written.", "A newsletter being written, sent on Fridays.", 1)).unwrap();
    for dir in [&page_dir, &lib_dir] {
        let o = bin().args(["import", "--from-markdown"]).arg(&notes).arg("--into").arg(dir).args(["--by", "Sam"]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    // copy B: the library, as Sam
    let lib = Space::load(&lib_dir).unwrap();
    let w = lib.proposals().unwrap().remove(0);
    assert!(w.acceptable && w.definitions == Some(1), "{:?}", w);
    let lib_id = w.id.clone();
    lib.accept(&w, &Decider::person("Sam")).unwrap();
    // copy A: the page's Accept all, as Sam
    let page_id = fs::read_dir(page_dir.join(".lorefile/proposals")).unwrap().filter_map(|e| e.ok()).find(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| e.path().file_stem().unwrap().to_string_lossy().to_string()).unwrap();
    let port = 7987;
    let srv = serve_with_history(&page_dir, port);
    let cookie = sign_in(port);
    let (status, _, review) = http(port, "GET", &format!("/api/proposals/{}/review", page_id), &[("Cookie", &cookie)], "");
    assert_eq!(status, 200, "{}", review);
    let rv: Json = serde_json::from_str(&review).unwrap();
    assert_eq!(rv["large"], json!(true), "the page reviews an import summary first: {}", rv);
    let (status, _, r) = http(port, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &json!({ "id": page_id, "by": "Sam", "seen": rv["fingerprint"] }).to_string());
    assert_eq!(status, 200, "{}", r);
    drop(srv);
    // the same files, byte for byte (who accepted aside)
    let (page_files, lib_files) = (yaml_files(&page_dir), yaml_files(&lib_dir));
    assert_eq!(page_files.keys().collect::<Vec<_>>(), lib_files.keys().collect::<Vec<_>>());
    for (path, text) in &page_files {
        assert_eq!(&text.replace("Sam via page", "Sam via library"), &lib_files[path], "{} differs between the page's Accept all and the library's accept", path.display());
    }
    assert!(lib_files[Path::new("types/draft.yaml")].contains("sent on Fridays"));
    // the same history: one merge of the import's branch on main, the branch closed
    for (dir, id) in [(&page_dir, &page_id), (&lib_dir, &lib_id)] {
        assert_eq!(git(dir, &["rev-list", "--count", "--first-parent", "main"]), "2", "one commit on main");
        assert_eq!(git(dir, &["log", "-1", "--format=%P", "main"]).split_whitespace().count(), 2, "a merge");
        assert_eq!(git(dir, &["branch", "--list", &format!("imports/{}", id)]), "", "the branch is closed");
    }
    let message = |dir: &Path, f: &str| git(dir, &["log", "-1", &format!("--format={}", f), "main"]);
    assert_eq!(message(&page_dir, "%B%x00%an").replace("Sam via page", "Sam via library").replace(&page_id, &lib_id), message(&lib_dir, "%B%x00%an"));
    assert_eq!((message(&page_dir, "%cn"), message(&lib_dir, "%cn")), ("Sam via page".to_string(), "Sam via library".to_string()));
}

#[test]
fn the_page_shows_and_can_take_back_what_the_library_accepted() {
    let (_s, dir) = newsletter("take-back");
    let space = Space::load(&dir).unwrap();
    space.propose(&Change::ops([json!({ "op": "add_term", "term": "issue", "means": "Draft", "description": "What the team calls a draft." })]), &Note::new("The team says issue")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    assert_eq!(accepted.commit, None, "no history here");
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("issue"));
    let port = 7975;
    let srv = serve(&dir, port);
    let cookie = sign_in(port);
    let (status, _, list) = http(port, "GET", "/api/proposals", &[("Cookie", &cookie)], "");
    assert_eq!(status, 200, "{}", list);
    let listed: Json = serde_json::from_str(&list).unwrap();
    let mine = listed["proposals"].as_array().unwrap().iter().find(|p| p["id"] == w.id.as_str()).unwrap_or_else(|| panic!("{}", list)).clone();
    assert_eq!((mine["status"].as_str(), mine["accepted_by"].as_str()), (Some("accepted"), Some("Sam via library")), "{}", mine);
    let (status, _, r) = http(port, "POST", "/api/proposals/take_back", &[("Cookie", &cookie), ("Content-Type", "application/json"), ("X-Lorefile", "write")], &json!({ "id": w.id, "by": "Sam" }).to_string());
    assert_eq!(status, 200, "{}", r);
    drop(srv);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).map(|g| !g.contains("issue")).unwrap_or(true), "Take it back restored the files");
}

#[test]
fn mcp_still_has_no_accept() {
    let (_s, dir) = newsletter("no-accept-tool");
    let mut agent = Agent::start(&dir);
    let tools = agent.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(!names.is_empty());
    assert!(!names.iter().any(|n| n.contains("accept") || n.contains("dismiss")), "an agent over MCP can't accept: {:?}", names);
}

// ---------------- the Markdown view (#59) ----------------

/// Every file under a notes folder, by its path with `/`, with its bytes.
fn notes_in(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    snapshot(dir).into_iter().map(|(p, b)| (p.to_string_lossy().replace('\\', "/"), b)).collect()
}

fn export_with_the_program(space: &Path, out: &Path, extra: &[&str]) -> Json {
    let o = bin().arg("--json").args(["export", "--markdown", "--out"]).arg(out).args(["--no-examples", "--dir"]).arg(space).args(extra).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// #59: the library's export is `lorefile export --markdown`'s, byte for byte, with private
/// definitions left out or shown alike, and `markdown_notes` is the same notes as data.
#[test]
fn the_librarys_markdown_export_is_the_programs_byte_for_byte() {
    for (from, name) in [("examples/ecommerce", "shop"), ("tests/fixtures/private", "consultant")] {
        let (s, dir) = Scratch::copy(&format!("md-same-{}", name), from, name);
        let space = Space::load(&dir).unwrap();
        for private in [false, true] {
            let tag = if private { "private" } else { "public" };
            let (by_program, by_library) = (s.0.join(format!("program-{}", tag)), s.0.join(format!("library-{}", tag)));
            let said = export_with_the_program(&dir, &by_program, if private { &["--include-private"] } else { &[] });
            let view = if private { space.include_private() } else { space.clone() };
            let done = view.export_markdown(&by_library, &lorefile::MarkdownOptions::new()).unwrap();
            let (a, b) = (notes_in(&by_program), notes_in(&by_library));
            assert!(!a.is_empty());
            assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "{} {}: the same notes", name, tag);
            for (path, bytes) in &a {
                assert_eq!(bytes, &b[path], "{} {}: {} differs", name, tag, path);
            }
            let mut written: Vec<String> = done.written.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
            written.sort();
            let mut theirs: Vec<String> = said["written"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
            theirs.sort();
            assert_eq!(written, theirs, "{} {}", name, tag);
            // the notes as data: the same texts
            let notes = view.markdown_notes(&lorefile::MarkdownOptions::new()).unwrap();
            assert_eq!(notes.len(), a.len(), "{} {}", name, tag);
            for n in &notes {
                assert_eq!(n.text.as_bytes(), &a[&n.path.to_string_lossy().replace('\\', "/")][..], "{} {}: {}", name, tag, n.path.display());
            }
        }
    }
}

/// #59: the same edits in a notes folder, imported by the program (`--by Sam`) into one copy of a
/// space and by the library (`Import::by("Sam")`) into another, queue the same proposal: the same
/// files with the same texts, the same summary and the same sentence; only who it is from differs.
#[test]
fn the_librarys_markdown_import_queues_what_the_program_queues() {
    let (a, program_dir) = Scratch::copy("md-import-program", "examples/ecommerce", "shop");
    let (b, library_dir) = Scratch::copy("md-import-library", "examples/ecommerce", "shop");
    let edits = |vault: &Path| {
        let customer = vault.join("entities/Customer.md");
        let text = fs::read_to_string(&customer).unwrap();
        let first = text.split("\n\n").nth(2).unwrap().to_string();
        fs::write(&customer, text.replacen(&first, &format!("{} Every one has an account.", first), 1)).unwrap();
        let order = vault.join("entities/Order.md");
        let text = fs::read_to_string(&order).unwrap();
        assert!(text.contains("## Also called\n"), "{}", text);
        // "basket" is already Order's word in this example, so the new word is "trolley"
        fs::write(&order, text.replacen("## Also called\n", "## Also called\n\n- trolley", 1)).unwrap();
    };
    let (va, vb) = (a.0.join("vault"), b.0.join("vault"));
    export_with_the_program(&program_dir, &va, &[]);
    edits(&va);
    let o = bin().args(["import", "--from-markdown"]).arg(&va).arg("--into").arg(&program_dir).args(["--by", "Sam"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let space = Space::load(&library_dir).unwrap();
    space.export_markdown(&vb, &lorefile::MarkdownOptions::new()).unwrap();
    edits(&vb);
    let queued = space.import_markdown(&vb, &lorefile::Import::by("Sam")).unwrap();
    let only = |dir: &Path| -> Json {
        let ps: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| serde_json::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap()).collect();
        assert_eq!(ps.len(), 1);
        ps[0].clone()
    };
    let (p, l) = (only(&program_dir), only(&library_dir));
    assert_eq!(l["id"], json!(queued.id));
    let files = |j: &Json| j["files"].as_array().unwrap().iter().map(|f| (f["file"].clone(), f["content"].clone(), f["before"].clone())).collect::<Vec<_>>();
    assert!(!files(&p).is_empty());
    assert_eq!(files(&p), files(&l), "the same files, with the same texts");
    for k in ["kind", "summary", "reason", "name", "status", "branch"] {
        assert_eq!(p[k], l[k], "{}", k);
    }
    assert_eq!((p["via"].as_str(), l["via"].as_str()), (Some("Sam via CLI"), Some("Sam via library")));
    assert_eq!(queued.changes.len(), 2, "{:?}", queued.changes);
}
