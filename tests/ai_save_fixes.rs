//! What checking an AI's save on 0.4.33 found (0.4.34): JSON written into YAML files, a Publish screen that said
//! nothing changes when guardrails were added, an AI never told which of its own steps its new guardrails stop, a
//! corrected save's card still describing its first try, and `summary` telling a person's own AI it reads main. The
//! made-up business: acme buys from suppliers; Dana owns the server, Sam is on the team and connects Claude.
#![cfg(feature = "serve")]

use lorefile::{ServeOptions, Server, Team, TokenSpec, Tokens};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "ai-save-fixes-login-0123456789abcdefghijklmn";
const AGENT: &str = "ai-save-fixes-agent-0123456789abcdefghijklmn";
const SUPPLIER: &str = "entity: Supplier\ndescription: A company acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: Its number in the buying tool. }\n  name: { type: string, description: As on its invoices. }\n  country: { type: string, description: Where it is. }\n  verified: { type: boolean, description: Somebody at acme checked its papers. }\n";
const EXISTING: &str = "constraints:\n  - id: SUP-000\n    name: has_a_name\n    applies_to: Supplier\n    rule: filled(name)\n    severity: block\n    rationale: An invoice needs a name.\n  - id: SUP-009\n    name: has_a_country\n    applies_to: Supplier\n    rule: filled(country)\n    severity: warn\n    rationale: Tax depends on it.\n";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// acme's buying space, with a history of its own: Supplier, two guardrails on it, and two actions that take one.
fn acme(tag: &str) -> (Folder, PathBuf) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-ai-save-fixes-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    let dir = top.join("acme");
    put(&dir, "ontology.yaml", "name: acme\nformat: 5\ndescription: What acme buys, and from whom.\n");
    put(&dir, "types/supplier.yaml", SUPPLIER);
    put(&dir, "constraints/existing.yaml", EXISTING);
    put(&dir, "actions/onboard_supplier.yaml", "action: OnboardSupplier\ndescription: Set a new supplier up, checking its papers.\ninputs:\n  supplier: Supplier\n");
    put(&dir, "actions/go_live.yaml", "action: GoLive\ndescription: Start buying from a supplier.\ninputs:\n  supplier: Supplier\n");
    put(&dir, "glossary.yaml", "# what acme says\nterms:\n  - term: vendor\n    means: Supplier\n");
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    (Folder(top), dir)
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, String::from_utf8_lossy(&whole).into_owned())
}

/// A browser signed in with a token: its cookie.
struct Browser {
    addr: SocketAddr,
    cookie: String,
}

impl Browser {
    fn open(addr: SocketAddr, token: &str) -> Browser {
        let (status, head, _) = http(addr, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(status, 303, "{}", head);
        let cookie = head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.split(';').next().unwrap().to_string())).unwrap();
        Browser { addr, cookie }
    }

    fn send(&self, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        let (s, _, b) = http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.send("POST", path, Some(&body));
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }
}

/// An MCP message with this bearer: the JSON-RPC answer.
fn mcp(addr: SocketAddr, bearer: &str, msg: Json) -> Json {
    let auth = format!("Bearer {}", bearer);
    let (s, _, b) = http(addr, "POST", "/mcp", &[("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
    assert_eq!(s, 200, "{}", b);
    serde_json::from_str(&b).unwrap()
}

/// A tool's answer text, and whether it was an error.
fn call(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> (String, bool) {
    let r = mcp(addr, bearer, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }));
    (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"].as_bool().unwrap_or(false))
}

/// A tool's answer as JSON: a save.
fn save(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> Json {
    let (t, bad) = call(addr, bearer, tool, args);
    assert!(!bad, "{}", t);
    serde_json::from_str(&t).unwrap_or_else(|_| panic!("not JSON: {}", t))
}

fn start(dir: &Path) -> Server {
    Server::start(dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap()
}

/// Dana adds Sam; Sam signs in on the page and connects Claude: Sam's page, and Sam's Claude's token.
fn sams_claude(addr: SocketAddr, dir: &Path) -> (Browser, String) {
    let sam = Browser::open(addr, &Team::open(dir).unwrap().add("Sam").unwrap());
    let claude = sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    (sam, claude)
}

/// A file as a branch has it.
fn on_branch(dir: &Path, branch: &str, file: &str) -> String {
    git(dir, &["show", &format!("{}:{}", branch, file)])
}

/// Fix 1: JSON sent for YAML files in `propose_bundle` is saved as YAML, an existing file in its own order and a new
/// one with its kind first; the answer names each one; Accept writes YAML; YAML sent with comments is kept byte for
/// byte.
#[test]
fn json_in_a_bundle_is_saved_as_yaml_and_accept_writes_yaml() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("bundle-json");
    let server = start(&dir);
    let addr = server.addr();
    let supplier = json!({ "properties": { "supplier_id": { "type": "string", "key": true, "description": "Its number in the buying tool." }, "name": { "type": "string", "description": "As on its invoices." }, "country": { "type": "string", "description": "Where it is." }, "verified": { "type": "boolean", "description": "Somebody at acme checked its papers." }, "iban": { "type": "string", "description": "Where acme pays it." } }, "description": "A company acme buys from.", "entity": "Supplier" });
    let buyer = json!({ "description": "Somebody at acme who orders.", "properties": { "buyer_id": { "type": "string", "key": true, "description": "Their staff number." } }, "entity": "Buyer", "area": "Buying" });
    let glossary = "# what acme says\nterms:\n  - term: vendor\n    means: Supplier   # never \"seller\"\n  - term: purchaser\n    means: Buyer\n";
    let j = save(addr, AGENT, "propose_bundle", json!({ "files": [
        { "path": "types/supplier.yaml", "content": serde_json::to_string_pretty(&supplier).unwrap() },
        { "path": "types/buyer.yaml", "content": buyer.to_string() },
        { "path": "glossary.yaml", "content": glossary },
    ], "reason": "Dana said who orders" }));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert_eq!(j["as_yaml"], json!(["types/supplier.yaml came as JSON; it was written as YAML. Send YAML next time.", "types/buyer.yaml came as JSON; it was written as YAML. Send YAML next time."]), "{}", j);
    // Dana accepts it: the files are YAML, Supplier in its own order (its new field last), Buyer starting with its kind
    let dana = Browser::open(addr, LOGIN);
    let seen = dana.get(&format!("/api/proposals/{}/review", id))["fingerprint"].clone();
    dana.ok("/api/proposals/accept", json!({ "id": id, "seen": seen, "by": "Dana" }));
    let s = fs::read_to_string(dir.join("types/supplier.yaml")).unwrap();
    assert!(s.starts_with("entity: Supplier\ndescription: A company acme buys from.\nproperties:\n  supplier_id:\n"), "{}", s);
    assert!(!s.contains('{') && s.find("verified").unwrap() < s.find("iban").unwrap(), "{}", s);
    let b = fs::read_to_string(dir.join("types/buyer.yaml")).unwrap();
    assert_eq!(b, "entity: Buyer\narea: Buying\ndescription: Somebody at acme who orders.\nproperties:\n  buyer_id:\n    type: string\n    key: true\n    description: Their staff number.\n");
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "YAML is saved byte for byte, comments and all");
}

/// Fix 1: the same through `propose_change`, from a person's own AI: its branch holds YAML, and YAML sent is kept.
#[test]
fn json_in_propose_change_is_saved_as_yaml_on_the_branch() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("change-json");
    let server = start(&dir);
    let addr = server.addr();
    let (_sam, claude) = sams_claude(addr, &dir);
    let sent = json!({ "description": "A company acme buys from.", "properties": { "supplier_id": { "type": "string", "key": true, "description": "Its number in the buying tool." }, "name": { "type": "string", "description": "As on its invoices." }, "country": { "type": "string", "description": "Where it is." }, "verified": { "type": "boolean", "description": "Somebody at acme checked its papers." } }, "owner": "Dana", "entity": "Supplier" });
    let j = save(addr, &claude, "propose_change", json!({ "file": "types/supplier.yaml", "content": sent.to_string(), "reason": "Dana owns suppliers" }));
    assert_eq!(j["saved_to"], "your branch", "{}", j);
    assert_eq!(j["as_yaml"], json!(["types/supplier.yaml came as JSON; it was written as YAML. Send YAML next time."]), "{}", j);
    let branch = j["branch"].as_str().unwrap().to_string();
    let s = on_branch(&dir, &branch, "types/supplier.yaml");
    assert!(s.starts_with("entity: Supplier\ndescription: A company acme buys from.\nproperties:\n") && s.trim_end().ends_with("owner: Dana") && !s.contains('{'), "{}", s);
    // the diff is the change, not the whole file twice: the old lines' keys are where they were
    let diff = git(&dir, &["diff", "main", &branch, "--", "types/supplier.yaml"]);
    assert!(diff.contains("+owner: Dana") && diff.contains(" entity: Supplier") && diff.contains(" description: A company acme buys from."), "{}", diff);
    // YAML is kept as sent, its comment with it
    let yaml = "# who acme buys from\nentity: Supplier\ndescription: A company acme buys from.   # the legal name\nproperties:\n  supplier_id: { type: string, key: true, description: Its number in the buying tool. }\n  name: { type: string, description: As on its invoices. }\n  country: { type: string, description: Where it is. }\n  verified: { type: boolean, description: Somebody at acme checked its papers. }\n";
    let j = save(addr, &claude, "propose_change", json!({ "file": "types/supplier.yaml", "content": yaml, "reason": "x" }));
    assert!(j.get("as_yaml").is_none(), "{}", j);
    assert_eq!(on_branch(&dir, &branch, "types/supplier.yaml"), yaml.trim_end());
}

/// Fix 2: the Publish screen's "Changes what agents may do" says what now stops, what lets more through, or that
/// nothing changes.
#[test]
fn the_publish_screen_says_what_now_stops() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("publish-box");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    // a save that changes nothing agents do: neither list
    save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, with a contract.", "reason": "x" }));
    let r = sam.get("/api/draft/saves");
    assert_eq!((r["lets_through"].clone(), r["stops_more"].clone()), (json!([]), json!([])), "{}", r);
    // three blocking guardrails on Supplier, in a file of their own: both actions that take one now stop on them
    let rule = |id: &str, name: &str, text: &str| json!({ "op": "add_constraint", "id": id, "name": name, "applies_to": "Supplier", "rule": text, "severity": "block", "rationale": "Dana said so.", "file": "constraints/checks.yaml" });
    let j = save(addr, &claude, "propose_patch", json!({ "ops": [rule("SUP-001", "has_an_id", "filled(supplier_id)"), rule("SUP-002", "verified", "verified == true"), rule("SUP-003", "has_a_tax_country", "filled(country) && country != \"XX\"")], "reason": "Dana's checks" }));
    // Sam's Claude saved to Sam's branch: it stops once published, never "now" (0.4.34 review), and the AI reads the rules
    let rules = "SUP-001 (filled(supplier_id)), SUP-002 (verified == true) and SUP-003 (filled(country) && country != \"XX\") pass.";
    assert_eq!(j["stops_more"], json!([format!("Once published, GoLive stops unless {}", rules), format!("Once published, OnboardSupplier stops unless {}", rules)]), "{}", j);
    let r = sam.get("/api/draft/saves");
    assert_eq!(r["lets_through"], json!([]), "{}", r);
    // in the page's words (0.4.34 review): an action by its label, a guardrail by its id and name, never its rule
    let three = "SUP-001 (has_an_id), SUP-002 (verified) and SUP-003 (has_a_tax_country) pass.";
    assert_eq!(r["stops_more"], json!([format!("Go live now stops unless {}", three), format!("Onboard supplier now stops unless {}", three)]), "{}", r);
    // SUP-009 raised to block: it only warned before
    save(addr, &claude, "propose_change", json!({ "file": "constraints/existing.yaml", "content": EXISTING.replace("severity: warn", "severity: block"), "reason": "x" }));
    let r = sam.get("/api/draft/saves");
    let four = "SUP-001 (has_an_id), SUP-002 (verified), SUP-003 (has_a_tax_country) and SUP-009 (has_a_country) pass: SUP-009 only warned before.";
    assert_eq!(r["stops_more"][1], json!(format!("Onboard supplier now stops unless {}", four)), "{}", r["stops_more"]);
    // taking a guardrail out lets more through, as before; what now stops is still said
    save(addr, &claude, "propose_change", json!({ "file": "constraints/existing.yaml", "content": "constraints:\n  - id: SUP-009\n    name: has_a_country\n    applies_to: Supplier\n    rule: filled(country)\n    severity: block\n    rationale: Tax depends on it.\n", "reason": "x" }));
    let r = sam.get("/api/draft/saves");
    assert!(r["lets_through"].as_array().unwrap().iter().any(|s| s.as_str().unwrap().starts_with("SUP-000 (has_a_name) is taken out.")), "{}", r);
    assert_eq!(r["stops_more"].as_array().map(|a| a.len()), Some(2), "{}", r);
    // the page's three states
    let page = include_str!("../src/ui/index.html");
    assert!(page.contains("Nothing here lets agents do more.") && page.contains("Nothing here changes what agents may do.") && page.contains("Stops more"));
    assert!(!page.contains("None of these saves changes a guardrail"), "the old sentence is gone");
}

/// 2b: a save's answer says which actions its new guardrails stop, naming each rule with what it tests; a gate on a
/// later step names that step; a save that adds no guardrail has none; `initialize` says where a gate goes.
#[test]
fn a_saves_answer_says_what_its_new_guardrails_stop() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("answer");
    let server = start(&dir);
    let addr = server.addr();
    let j = save(addr, AGENT, "propose_patch", json!({ "op": "add_constraint", "id": "SUP-002", "name": "verified", "applies_to": "Supplier", "rule": "verified == true", "severity": "block", "rationale": "Only checked suppliers.", "reason": "Dana said so" }));
    let stops: Vec<&str> = j["stops_more"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|s| s.as_str().unwrap()).collect();
    assert!(stops.contains(&"OnboardSupplier now stops unless SUP-002 (verified == true) passes."), "{:?}", stops);
    // the same gate on the later step: only that step
    let j = save(addr, AGENT, "propose_patch", json!({ "op": "add_constraint", "id": "SUP-003", "name": "verified_before_going_live", "applies_to": "GoLive", "rule": "supplier.verified == true", "severity": "block", "rationale": "Only checked suppliers go live.", "reason": "x" }));
    assert_eq!(j["stops_more"], json!(["GoLive now stops unless SUP-003 (supplier.verified == true) passes."]), "{}", j);
    // no guardrail, no stops_more
    let j = save(addr, AGENT, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "reason": "x" }));
    assert!(j.get("stops_more").is_none(), "{}", j);
    // a bundle's answer says it too, once a person accepts it (it always waits: 0.4.34 review)
    let j = save(addr, AGENT, "propose_bundle", json!({ "files": [{ "path": "actions/pay_supplier.yaml", "content": "action: PaySupplier\ndescription: Pay an invoice.\ninputs:\n  supplier: Supplier\n" }], "reason": "x" }));
    assert!(j["stops_more"].as_array().is_some_and(|s| s.iter().any(|x| x.as_str().unwrap().starts_with("Once accepted, the new action PaySupplier stops unless SUP-000 (filled(name))"))), "{}", j);
    // a run's lesson says it too, once a person may accept it
    let run = json!({ "run_name": "acme's first supplier", "run_at": "2026-12-22", "steps": [{ "n": 1, "action": "OnboardSupplier", "result": "Refused: the supplier has no tax country" }], "claims": [{ "op": "add_constraint", "id": "SUP-005", "applies_to": "Supplier", "name": "tax_country", "rule": "country != \"XX\"", "severity": "block", "rationale": "Tax needs a real country.", "evidence_step": 1 }], "answers": { "by": "Dana", "confirmed": [1] }, "reason": "x" });
    let j = save(addr, AGENT, "learn_run", run);
    assert!(j["stops_more"].as_array().is_some_and(|s| s.contains(&json!("Once accepted, OnboardSupplier stops unless SUP-005 (country != \"XX\") passes."))), "{}", j);
    // `initialize` says where a gate goes, and that the answer says what it stops
    let said = mcp(addr, AGENT, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }))["result"]["instructions"].as_str().unwrap().to_string();
    assert!(said.contains("A guardrail on an entity runs before every action that takes it, so a rule that a step itself makes true (`verified == true`) stops that step.") && said.contains("`stops_more` in a save's answer lists each action the save stops and the rules that stop it"), "{}", said);
    // the other way out, and whose decision a guardrail is (0.4.34 review)
    assert!(said.contains("let the one step that makes it true leave it out (`add_skip` with the reason; a person accepts it)") && said.contains("A guardrail you didn't write is someone's decision: never move or remove it to let your step through; tell the user."), "{}", said);
    // a customer key never saves
    let key = Tokens::open(&dir).unwrap().add("globex", &TokenSpec::customer("acme")).unwrap();
    let (t, bad) = call(addr, &key, "propose_patch", json!({ "op": "add_constraint", "id": "SUP-004", "name": "x", "applies_to": "Supplier", "rule": "true", "severity": "block" }));
    assert!(bad && !t.contains("stops_more"), "{}", t);
}

/// Fix 4: a corrected save's card says what the save does as a whole, its first try folded beside it; a save never
/// corrected keeps its subject; a bundle's save message says what changed, not its files.
#[test]
fn a_corrected_saves_card_says_what_it_does_now() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("corrected");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let first = save(addr, &claude, "propose_patch", json!({ "op": "add_type", "name": "Buyer", "description": "Somebody at acme who orders.", "key": "buyer_id", "reason": "Dana said who orders" }));
    let id = first["queued"].as_str().unwrap().to_string();
    save(addr, &claude, "propose_patch", json!({ "op": "add_action", "action": "ApproveBuyer", "description": "Let a buyer order.", "inputs": { "buyer": "Buyer" }, "replaces": id, "reason": "x" }));
    save(addr, &claude, "propose_patch", json!({ "op": "set_preview", "name": "known-questions", "on": true, "replaces": id, "reason": "x" }));
    save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "reason": "x" }));
    let r = sam.get("/api/draft/saves");
    let cards = r["saves"].as_array().unwrap();
    let c = cards.iter().find(|c| c["id"] == id.as_str()).unwrap();
    let head = c["summary"].as_str().unwrap();
    assert!(head.starts_with("Turns the preview known-questions on; ") && head.contains("adds 1 entity and 1 action"), "{}", c);
    assert!(c["first_summary"].as_str().unwrap().contains("Buyer") && c["corrected"].as_array().unwrap().len() == 2, "{}", c);
    // a save never corrected: its subject, as before
    let other = cards.iter().find(|c| c["id"] != id.as_str()).unwrap();
    assert!(other.get("first_summary").is_none() && other["summary"].as_str().unwrap().contains("Supplier"), "{}", other);
    // asked again on the same tip, the same (kept)
    assert_eq!(sam.get("/api/draft/saves")["saves"], r["saves"]);
    // a bundle that changes 2 guardrails and adds an action says so
    let rules = EXISTING.replace("An invoice needs a name.", "An invoice needs a name, as the tax office reads it.").replace("Tax depends on it.", "Tax and shipping depend on it.");
    let j = save(addr, &claude, "propose_bundle", json!({ "files": [
        { "path": "constraints/existing.yaml", "content": rules },
        { "path": "actions/review_supplier.yaml", "content": "action: ReviewSupplier\ndescription: Look a supplier over once a year.\ninputs:\n  supplier: Supplier\n" },
    ], "reason": "x" }));
    let said = j["summary"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    // a brand-new action is among what it adds, never "stops more" (0.4.34 review): it went through nothing before
    assert_eq!(said, "Adds 1 action; changes 2 guardrails.");
    let branch = j["branch"].as_str().unwrap().to_string();
    assert_eq!(git(&dir, &["log", "-1", "--format=%s", &branch]), said, "History's line reads the same");
}

/// Fix 3: `summary`'s History line says what its reader reads: a person's own AI, its person's branch and how many
/// saves aren't published; their page the same; an AI that reads main, and a customer key, as before.
#[test]
fn summary_says_a_persons_own_ai_reads_their_branch() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("summary");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let line = |text: &str| text.lines().find(|l| l.starts_with("History: ")).unwrap_or_else(|| panic!("no History line: {}", text)).to_string();
    let (t, _) = call(addr, &claude, "summary", json!({}));
    assert!(line(&t).ends_with("Your branch has nothing unpublished: you read `main`."), "{}", line(&t));
    save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "reason": "x" }));
    let (t, _) = call(addr, &claude, "summary", json!({}));
    assert!(line(&t).ends_with("You read `main` with your branch over it: its 1 unpublished save is in what you read. Other people's branches and suggestions still waiting are not."), "{}", line(&t));
    // one name for the branch in the whole answer (0.4.34 review): "Your branch" at the top, "your branch" at the end
    assert!(t.starts_with("Your branch: 1 save not published") && !t.contains("person's branch"), "{}", t);
    assert!(!t.contains("never in what you read"), "{}", t);
    // Sam's page reads the same branch
    let page = sam.ok("/api/tool", json!({ "name": "summary", "arguments": {} }));
    let text = page["content"][0]["text"].as_str().unwrap();
    assert!(line(text).ends_with("You read `main` with your branch over it: its 1 unpublished save is in what you read. Other people's branches and suggestions still waiting are not."), "{}", line(text));
    // an AI that reads main: as before
    let (t, _) = call(addr, AGENT, "summary", json!({}));
    assert!(line(&t).ends_with("Agents read `main`, the branch the folder has checked out: a person's unpublished draft and a proposal still waiting are never in what you read."), "{}", line(&t));
    // a customer key: never told of a branch
    let key = Tokens::open(&dir).unwrap().add("globex", &TokenSpec::customer("acme")).unwrap();
    let (t, _) = call(addr, &key, "summary", json!({}));
    assert!(!t.contains("your person's branch") && !t.contains("Your branch has"), "{}", t);
}
