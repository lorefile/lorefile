//! The library (`lorefile::Space`, specs/2026-12-03-library-crate.md, section 9): the first test
//! that links the crate instead of running the binary. Each function answers what the program
//! answers for the same space (the binary is run beside it and compared), private definitions stay
//! private unless asked for, `plan` writes nothing, and a proposal the library queues reaches a
//! person on the page and only a person accepts it. The pinned verdicts run through the library in
//! tests/library_pins.rs (its own process: they set the clock).
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use lorefile::{Change, Error, Inputs, Level, Note, Space, SummaryAsk, Verdict};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const TOKEN: &str = "library-test-token-0123456789abcdef";
const AGENT: &str = "library-test-agent-token-0123456789abcdef";
/// The private fixture's names (tests/private.rs): none may reach an answer without include_private.
const PRIVATE_NAMES: [&str; 8] = ["Patron", "hourly_secret", "patrons must be vetted", "rate stays under the cap", "bill_quietly", "margin_secret", "secret_quote", "for_payer"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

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

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-library-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    /// A copy of a folder of the repository at `<scratch>/<name>`.
    fn copy(tag: &str, from: &str, name: &str) -> (Scratch, PathBuf) {
        let s = Scratch::new(tag);
        let dir = s.0.join(name);
        copy_dir(&root().join(from), &dir);
        (s, dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".lorefile" || name == ".git" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

/// Every file under a folder with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// A summary without its "History: …" line and the blank lines it stood between, and without
/// trailing space: what MCP answers on a server that keeps no history, as the library does.
fn without_history(text: &str) -> String {
    let mut out = text.lines().filter(|l| !l.starts_with("History: ")).collect::<Vec<_>>().join("\n").trim_end().to_string();
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out
}

fn leaks(text: &str) -> Vec<&'static str> {
    PRIVATE_NAMES.iter().copied().filter(|n| text.contains(n)).collect()
}

/// The ecommerce example's card row, as an agent fetches it from the payments warehouse.
fn card() -> Json {
    json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "kind": "card", "brand": "visa", "last4": "4242", "expires": "2028-09", "status": "active" })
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
fn a_note_names_a_rule_only_for_the_row_it_reads() {
    // RT-005 reads `customer.customer_id` and `order.customer_id`, never the card's: a card row without
    // `customer_id` (the README's) gets no note, and the rows RT-005 does read still do
    let space = Space::load(root().join("examples/ecommerce")).unwrap();
    let card = json!({ "payment_method_id": "PM-88213", "status": "active" });
    let check = space.check("refund_order", &Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card.clone()).set("customer", "CUS-0107")).unwrap();
    assert_eq!(check.verdict, Verdict::Pass);
    assert!(check.notes.is_empty(), "{:?}", check.notes);
    // `Approval::entry` counts from 1, as `lorefile check` says it: "approval: nobody (entry 4 of 4: otherwise)"
    let a = check.approval.as_ref().expect("refund_order has approvals");
    assert_eq!((a.entry, a.of, a.by.is_empty()), (Some(4), 4, true), "{:?}", a);
    let neither = space.check("refund_order", &Inputs::new().set("order", json!({ "order_id": "ORD-1007", "status": "delivered", "payment_status": "paid", "total_usd": 189.0, "is_first_order": false, "payment_method_id": "PM-88213" })).set("rma", "RET-501").set("payment_method", card).set("customer", json!({ "fraud_flag": false }))).unwrap();
    assert_eq!(neither.verdict, Verdict::Fail, "two rows that both leave out customer_id don't match");
    assert_eq!(neither.results.iter().filter(|r| !r.passed).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["RT-005"]);
    for input in ["order", "customer"] {
        assert!(neither.notes.iter().any(|n| n == &format!("`customer_id` is not in the row passed as `{}`; read as null (RT-005 reads it)", input)), "{}: {:?}", input, neither.notes);
    }
    assert!(!neither.notes.iter().any(|n| n.contains("payment_method")), "{:?}", neither.notes);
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

fn shopper() -> Change {
    Change::ops([json!({ "op": "add_term", "term": "shopper", "means": "Customer", "description": "What the storefront team calls a customer." })])
}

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

#[test]
fn propose_refuses_what_it_cannot_queue_and_the_author_is_always_an_agent() {
    let (_s, dir) = Scratch::copy("refuse", "examples/ecommerce", "shop");
    let space = Space::load(&dir).unwrap();
    // a change that would leave an error is not queued
    let broken = Change::ops([json!({ "op": "add_relationship", "type": "Order", "name": "shipped_from", "to": "Nowhere", "cardinality": "many-to-one", "description": "Where it left." })]);
    match space.propose(&broken, &Note::new("r")) {
        Err(Error::Invalid { diagnostics }) => {
            assert!(diagnostics.iter().any(|d| d.level == Level::Error), "{:?}", diagnostics);
            let e = Error::Invalid { diagnostics: diagnostics.clone() };
            assert!(e.code().is_some_and(|c| c.starts_with('E')), "{:?}", e.code());
        }
        Err(Error::Refused { message }) => assert!(message.contains("Nowhere"), "{}", message),
        other => panic!("{:?}", other.map(|q| q.id)),
    }
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing was queued");
    // a name outside the rule is refused; one that reads like a person stays an agent's
    assert!(matches!(space.propose(&shopper(), &Note::new("r").from_agent("Sam\"; via page")), Err(Error::Refused { .. })));
    let q = space.propose(&shopper(), &Note::new("r").from_agent("person via page")).unwrap();
    let p: Json = serde_json::from_str(&fs::read_to_string(&q.path).unwrap()).unwrap();
    assert!(p["via"].as_str().unwrap().starts_with("agent via library ("), "{}", p["via"]);
    let q = space.propose(&shopper(), &Note::new("r")).unwrap();
    let p: Json = serde_json::from_str(&fs::read_to_string(&q.path).unwrap()).unwrap();
    assert_eq!(p["via"], "agent via library");
    // a format 4 space is read, never saved to: W157's sentence, as MCP says it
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

#[test]
fn private_definitions_reach_no_answer_unless_asked_for() {
    let (_s, dir) = Scratch::copy("private", "tests/fixtures/private", "consultant");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let mut a = Agent::start(&dir);

    // summary: MCP's, with its footer; with include_private, MCP's with its "Private here" line
    let summary = space.summary(&SummaryAsk::new()).unwrap();
    assert!(leaks(&summary).is_empty(), "{:?}\n{}", leaks(&summary), summary);
    assert!(summary.contains("Not shown: "), "{}", summary);
    assert_eq!(without_history(&summary), without_history(&a.summary(json!({}))));
    let full = owner.summary(&SummaryAsk::new()).unwrap();
    assert!(full.contains("Patron") && full.contains("Private here"), "{}", full);
    assert_eq!(without_history(&full), without_history(&a.summary(json!({ "include_private": true }))));

    // check: the same verdict and lines either way; a private guardrail's line holds back its words
    let inputs = Inputs::new().set("engagement", "E-1").set("payer", "P-1");
    let held = space.check("log_hours", &inputs).unwrap();
    let shown = owner.check("log_hours", &inputs).unwrap();
    assert_eq!(held.verdict, Verdict::Fail);
    assert_eq!(held.verdict, shown.verdict, "private never changes a verdict");
    let ids = |c: &lorefile::Check| c.results.iter().map(|r| (r.id.clone(), r.passed)).collect::<Vec<_>>();
    assert_eq!(ids(&held), ids(&shown));
    let line = held.results.iter().find(|r| r.id == "EN-009").unwrap();
    assert!(line.private && line.name.is_empty() && line.rule.is_empty(), "{:?}", line);
    assert!(shown.results.iter().find(|r| r.id == "EN-009").is_some_and(|r| !r.private && r.name == "rate stays under the cap"));
    let mcp_held: Json = serde_json::from_str(&a.tool("validate", json!({ "action": "log_hours", "inputs": { "engagement": "E-1", "payer": "P-1" } }))).unwrap();
    assert_eq!(serde_json::to_value(&held).unwrap()["summary"], mcp_held["summary"]);

    // a private action, a private entity: refused in MCP's words; answered when asked
    let not_shown = |n: &str| format!("{} is private here. Ask with include_private: true on a local connection.", n);
    match space.check("bill_quietly", &Inputs::new().set("engagement", "E-1")) {
        Err(Error::Refused { message }) => assert_eq!(message, not_shown("bill_quietly")),
        other => panic!("{:?}", other.map(|c| c.verdict)),
    }
    assert!(owner.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).is_ok());
    match space.where_is("Patron") {
        Err(Error::Refused { message }) => assert_eq!(message, not_shown("Patron")),
        other => panic!("{:?}", other.map(|w| w.entity)),
    }
    assert_eq!(owner.where_is("Patron").unwrap().entity, "Patron");

    // a change that touches a private definition is refused before anything is planned or queued
    let before = snapshot(&dir);
    let touch = Change::ops([json!({ "op": "add_term", "term": "sponsor", "means": "Patron", "description": "Who pays." })]);
    assert!(matches!(space.plan(&touch), Err(Error::Refused { .. })));
    assert!(matches!(space.propose(&touch, &Note::new("r")), Err(Error::Refused { .. })));
    assert_eq!(snapshot(&dir), before, "nothing written");
    assert!(owner.plan(&touch).is_ok_and(|p| p.ok));

    // and no answer to a caller who didn't ask names a private definition
    let fine = Change::ops([json!({ "op": "add_term", "term": "assignment", "means": "Engagement", "description": "What the consultant calls a piece of work." })]);
    let answers = [
        serde_json::to_string(&held).unwrap(),
        serde_json::to_string(&space.where_is("Engagement").unwrap()).unwrap(),
        serde_json::to_string(&space.validate()).unwrap(),
        serde_json::to_string(&space.plan(&fine).unwrap()).unwrap(),
        space.summary(&SummaryAsk::new().task("log hours").max_words(200)).unwrap(),
    ];
    for text in &answers {
        assert!(leaks(text).is_empty(), "{:?} in {}", leaks(text), text);
    }
    // a planned file that holds a private definition shows no text
    let engagement = Change::ops([json!({ "op": "set_type_description", "type": "Engagement", "text": "One piece of paid work, by the hour." })]);
    let p = space.plan(&engagement).unwrap();
    assert!(p.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{:?}", p.files);
    assert!(owner.plan(&engagement).unwrap().files.iter().all(|f| !f.held_back && f.after.contains("hourly_secret")));
}

/// The private fixture with a private area, a private source and a source that writes its password,
/// a token and an address with a password in it (all made up): what `plan` must hold back.
fn private_with_sources(tag: &str) -> (Scratch, PathBuf) {
    let (s, dir) = Scratch::copy(tag, "tests/fixtures/private", "consultant");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    fs::write(dir.join("ontology.yaml"), format!("{}  - name: Hideout\n    description: Where the quiet work goes.\n    private: true\n", manifest)).unwrap();
    fs::create_dir_all(dir.join("sources")).unwrap();
    fs::write(dir.join("sources/books.yaml"), "connection: books\nkind: csv\npath: data\ndescription: The books, as files.\n").unwrap();
    fs::write(dir.join("sources/vault.yaml"), "connection: vault\nkind: postgres\ndescription: Where the quiet numbers are.\nprivate: true\n").unwrap();
    fs::write(dir.join("sources/wh.yaml"), "connection: wh\nkind: postgres\ndescription: The warehouse.\nhost: db.example.invalid\npassword: MADEUP-PW-4417\ntoken: MADEUP-TOKEN-5528\nurl: postgres://user:MADEUP-URLPW-6639@db.example.invalid/x\n").unwrap();
    (s, dir)
}

#[test]
fn plan_holds_back_what_every_other_answer_holds_back() {
    let (_s, dir) = private_with_sources("plan-private");
    let space = Space::load(&dir).unwrap();
    let owner = space.include_private();
    let private_here = ["Patron", "Hideout", "vault"];
    let named = |text: &str| private_here.iter().copied().filter(|n| text.contains(n)).collect::<Vec<_>>();

    // a file that only names a private definition (ontology.yaml's comment, log_hours's input type)
    // shows no text; asked with include_private, it does
    for op in [json!({ "op": "add_area", "name": "Admin", "description": "Paperwork." }), json!({ "op": "set_callers", "action": "log_hours", "may_be_called_by": ["support-agent"] })] {
        let change = Change::ops([op.clone()]);
        let p = space.plan(&change).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        assert!(named(&text).is_empty() && leaks(&text).is_empty(), "{} -> {:?} {:?} in {}", op, named(&text), leaks(&text), text);
        assert!(p.files.iter().all(|f| f.held_back && f.before.is_empty() && f.after.is_empty()), "{} -> {:?}", op, p.files);
        let shown = owner.plan(&change).unwrap();
        assert!(shown.files.iter().all(|f| !f.held_back && f.before.contains("Patron")), "{} -> {:?}", op, shown.files);
    }

    // a source file's secrets never show, to either caller, and its W130 still says so
    let info = Change::ops([json!({ "op": "set_source_info", "connection": "wh", "owner": "Sam" })]);
    for (who, s) in [("agent", &space), ("owner", &owner)] {
        let p = s.plan(&info).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        for secret in ["MADEUP-PW-4417", "MADEUP-TOKEN-5528", "MADEUP-URLPW-6639"] {
            assert!(!text.contains(secret), "{} sees {} in {}", who, secret, text);
        }
        let f = &p.files[0];
        assert!(!f.held_back && f.after.contains("owner: Sam") && f.after.contains("password: (not shown)") && f.before.contains("token: (not shown)"), "{}: {:?}", who, f);
        assert!(f.after.contains("url: (not shown)") && f.after.contains("host: db.example.invalid"), "{}: {}", who, f.after);
        assert!(p.diagnostics.iter().any(|d| d.code == "W130"), "{}: {:?}", who, p.diagnostics);
    }

    // a refusal names nothing private: `plan` says what `propose` says
    for op in [json!({ "op": "order_areas", "order": ["Work"] }), json!({ "op": "delete_area", "area": "Work" }), json!({ "op": "set_source_info", "connection": "nosuch", "owner": "Sam" })] {
        let change = Change::ops([op.clone()]);
        let planned = match space.plan(&change) {
            Err(Error::Refused { message }) => message,
            other => panic!("{} -> {:?}", op, other.map(|p| p.summary)),
        };
        assert!(named(&planned).is_empty(), "{} -> {}", op, planned);
        assert!(planned.contains("(private)"), "{} -> {}", op, planned);
        let proposed = match space.propose(&change, &Note::new("r")) {
            Err(Error::Refused { message }) => message,
            other => panic!("{} -> {:?}", op, other.map(|q| q.summary)),
        };
        assert_eq!(planned.trim_end_matches(" (nothing was written)"), proposed.trim_end_matches(" (nothing was written)"), "{}", op);
        // asked with include_private, the names are there
        match owner.plan(&change) {
            Err(Error::Refused { message }) => assert!(!named(&message).is_empty(), "{} -> {}", op, message),
            other => panic!("{} -> {:?}", op, other.map(|p| p.summary)),
        }
    }
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().next().is_none(), "a refused proposal was queued");
}

#[test]
fn validate_holds_back_a_private_files_words_and_says_no_change() {
    let (_s, dir) = Scratch::copy("validate-private", "tests/fixtures/private", "consultant");
    // a private file that doesn't parse: its words are a private file's words
    fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: school run\n    means: Preference\n    bogus_cassowary_key: 1\n").unwrap();
    // and a private guardrail with a warning (no rationale on a blocking rule is W102)
    let space = Space::load(&dir).unwrap();
    let report = space.validate();
    let text = serde_json::to_string(&report).unwrap();
    assert!(!text.contains("cassowary") && !text.contains("private/glossary") && leaks(&text).is_empty(), "{}", text);
    assert!(!text.contains("with this change"), "{}", text);
    let e001 = report.diagnostics().iter().find(|d| d.code == "E001").expect("the parse error keeps its code");
    assert_eq!(e001.message, "A private definition has an error; ask the owner.");
    assert_eq!(e001.level, Level::Error);
    assert!(!report.ok(), "a held-back error still counts");
    // asked with include_private, the words are there
    let shown = serde_json::to_string(&space.include_private().validate()).unwrap();
    assert!(shown.contains("bogus_cassowary_key") && shown.contains("private/glossary.yaml"), "{}", shown);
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
