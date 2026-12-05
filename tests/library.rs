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
use lorefile::{Change, Error, Inputs, Note, Space, SummaryAsk, Verdict};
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
    // refused in MCP's words
    for (ask, args) in [(SummaryAsk::new().max_words(50), json!({ "max_words": 50 })), (SummaryAsk::new().area("Nowhere"), json!({ "area": "Nowhere" })), (SummaryAsk::new().task("  "), json!({ "task": "  " }))] {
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
