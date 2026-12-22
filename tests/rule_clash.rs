//! A save shows the rules it might contradict (0.4.35): a change to a kind quotes what its parent says
//! (`parent_says`, Check A), and a change to what a field says lists the rules elsewhere in the workspace that name the
//! same field (`see_also`, Check B). The made-up agency acme keeps a shared base, `acme-base`, whose `DailyOrders` says
//! never to add the regional and national tables together; `globex` builds on it, one kind per table; `acme` is acme's
//! own space, with `Mapping.region`, and doesn't build on the base. Dana owns the server; Sam opens `acme` only.
#![cfg(feature = "serve")]

use lorefile::{Access, Role, ServeOptions, Server, Team, TokenSpec, Tokens};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "rule-clash-login-0123456789abcdefghijklmnopq";
const AGENT: &str = "rule-clash-agent-0123456789abcdefghijklmnopq";

/// The shared shape: its second sentence is the rule a kind's save must see; its third names the region tag.
const DAILY_ORDERS: &str = "entity: DailyOrders\ndescription: Orders per day as each table reports them. Never add the regional and national tables together. Do not combine distinct channels merely because they share a region tag.\nproperties:\n  day: { type: date, key: true, description: The day the orders were placed. }\n  region: { type: string, key: true, description: The region tag of the table the rows came from. }\n  revenue: { type: number, unit: EUR, description: What was sold that day. }\n";
const MAPPING: &str = "entity: Mapping\ndescription: Which tables belong to which channel.\nproperties:\n  mapping_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: The region tag Globex sends with each table. }\n  channel: { type: string, description: The channel a table counts toward. }\n";
const KINDS: [&str; 5] = ["GlobexOrdersEu", "GlobexOrdersUs", "GlobexOrdersUk", "GlobexOrdersDe", "GlobexOrdersFr"];

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) {
    let _ = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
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

fn folder(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-rule-clash-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(&top).unwrap();
    Folder(top)
}

/// One space of the workspace, with a history of its own when `history`.
fn space(top: &Path, id: &str, manifest_tail: &str, files: &[(&str, &str)], history: bool) {
    put(top, &format!("{}/ontology.yaml", id), &format!("name: {}\nformat: 5\ndescription: The {} space.\n{}", id, id, manifest_tail));
    for (rel, text) in files {
        put(top, &format!("{}/{}", id, rel), text);
    }
    if history {
        let d = top.join(id);
        git(&d, &["init", "-q", "-b", "main"]);
        fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-q", "-m", "first"]);
    }
}

/// acme's workspace: `acme-base` with the shared shape, `acme` with Mapping and, with `globex`, `globex` built on the
/// base with five kinds of DailyOrders.
fn acme(tag: &str, globex: bool) -> Folder {
    let f = folder(tag);
    space(&f.0, "acme-base", "", &[("types/daily_orders.yaml", DAILY_ORDERS)], true);
    space(&f.0, "acme", "", &[("types/mapping.yaml", MAPPING)], true);
    if globex {
        let kinds: Vec<(String, String)> = KINDS.iter().map(|k| (format!("types/{}.yaml", k.to_lowercase()), format!("entity: {}\nextends: DailyOrders\ndescription: Globex's {} orders table.\n", k, &k[12..]))).collect();
        let files: Vec<(&str, &str)> = kinds.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
        space(&f.0, "globex", "uses:\n  - space: acme-base\n", &files, true);
    }
    f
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

/// A browser signed in with a person's link: its cookie.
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

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, _, b) = http(self.addr, "POST", path, &[("Cookie", self.cookie.as_str()), ("Content-Type", "application/json"), ("X-Lorefile", "page")], &body.to_string());
        assert_eq!(s, 200, "POST {}: {}", path, b);
        serde_json::from_str(&b).unwrap()
    }
}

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

/// A save's answer as JSON.
fn save(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> Json {
    let (t, bad) = call(addr, bearer, tool, args);
    assert!(!bad, "{}", t);
    serde_json::from_str(&t).unwrap_or_else(|_| panic!("not JSON: {}", t))
}

fn start(top: &Path) -> Server {
    Server::start(top, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap()
}

/// Every space read once, as the page's picker and the `spaces` tool read them: what a save then reads beside its own.
fn load_all(addr: SocketAddr) {
    let (t, bad) = call(addr, AGENT, "spaces", json!({}));
    assert!(!bad, "{}", t);
}

/// The decision acme's internal AI wrote, made up from the case that found the gap.
fn region_rule(space: &str) -> Json {
    json!({ "space": space, "op": "add_decision", "kind": "entity", "name": "Mapping", "field": "region", "decided": { "by": "Dana", "at": "2026-12-22", "statement": "Tables with the same region tag are one channel." }, "reason": "Dana said so" })
}

fn items(j: &Json, key: &str) -> Vec<Json> {
    j[key].as_array().cloned().unwrap_or_default()
}

/// Check A: describing one kind quotes its parent, in the base it lives in; five kinds in one save give one item that
/// counts them; a save on an entity with no parent says nothing of it.
#[test]
fn a_kinds_save_quotes_what_its_parent_says() {
    if !has_git() {
        return;
    }
    let f = acme("parent", true);
    let server = start(&f.0);
    let addr = server.addr();
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "globex", "op": "set_type_description", "type": "GlobexOrdersEu", "text": "Globex's EU orders, one row per day, summed across EU regions.", "reason": "Dana said so" }));
    let said = items(&j, "parent_says");
    assert_eq!(said.len(), 1, "{}", j);
    assert_eq!((said[0]["entity"].as_str(), said[0]["space"].as_str()), (Some("DailyOrders"), Some("acme-base")), "{}", j);
    assert_eq!(said[0]["kinds"], "GlobexOrdersEu builds on acme-base · DailyOrders, which says:", "{}", j);
    assert!(said[0]["says"].as_str().unwrap().contains("Never add the regional and national tables together."), "{}", j);
    let note = j["note"].as_str().unwrap();
    assert!(note.contains("(`parent_says`). Does your change agree with it? If not, fix one of them, or record a `conflict` decision that names both."), "{}", note);
    // an entity-level change names no field: nothing elsewhere is looked for
    assert!(j.get("see_also").is_none(), "{}", j);
    // five kinds in one save: one item, counting them
    let ops: Vec<Json> = KINDS.iter().map(|k| json!({ "op": "set_type_description", "type": k, "text": format!("{}'s orders, as the table reports them.", k) })).collect();
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "globex", "ops": ops, "reason": "Dana said so" }));
    let said = items(&j, "parent_says");
    assert_eq!(said.len(), 1, "{}", j);
    assert!(said[0]["kinds"].as_str().unwrap().starts_with("These 5 build on acme-base · DailyOrders"), "{}", j);
    // no parent, no key
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "op": "set_type_description", "type": "Mapping", "text": "Which of Globex's tables belong to which channel.", "reason": "Dana said so" }));
    assert!(j.get("parent_says").is_none() && !j["note"].as_str().unwrap().contains("parent_says"), "{}", j);
    // a file sent whole says it too, and a bundle
    let eu = "entity: GlobexOrdersEu\nextends: DailyOrders\ndescription: Globex's EU orders, regions added up.\n";
    let j = save(addr, AGENT, "propose_change", json!({ "space": "globex", "file": "types/globexorderseu.yaml", "content": eu, "reason": "x" }));
    assert_eq!(items(&j, "parent_says").len(), 1, "{}", j);
    let j = save(addr, AGENT, "propose_bundle", json!({ "space": "globex", "files": [{ "path": "types/globexordersus.yaml", "content": "entity: GlobexOrdersUs\nextends: DailyOrders\ndescription: Globex's US orders, regions added up.\n" }], "reason": "x" }));
    assert_eq!(items(&j, "parent_says")[0]["entity"], "DailyOrders", "{}", j);
    assert!(j["note"].as_str().unwrap().contains("`parent_says`"), "{}", j);
    // and what a run taught, in its `say`
    let run = json!({ "space": "globex", "run_name": "Globex's UK week", "run_at": "2026-12-22", "steps": [{ "n": 1, "action": "read the UK table", "result": "one row per day" }], "claims": [{ "op": "set_type_description", "type": "GlobexOrdersUk", "text": "Globex's UK orders, one row per day.", "evidence_step": 1 }], "answers": { "by": "Dana", "confirmed": [] }, "reason": "x" });
    let j = save(addr, AGENT, "learn_run", run);
    assert_eq!(items(&j, "parent_says")[0]["kinds"], "GlobexOrdersUk builds on acme-base · DailyOrders, which says:", "{}", j);
    assert!(j["say"].as_str().unwrap().contains("Does your change agree with it?"), "{}", j);
    server.stop().unwrap();
}

/// Check B: a decision on `Mapping.region` in acme's own space lists the base's rules about the region tag, a field of
/// the same name first, though acme doesn't build on the base; never `Mapping.region` itself. Sam, who opens `acme`
/// only, is shown nothing of the base; once the base is archived, nobody is.
#[test]
fn a_fields_save_lists_rules_elsewhere_that_name_it_and_only_where_its_caller_may_read() {
    if !has_git() {
        return;
    }
    let f = acme("see-also", true);
    let top = f.0.clone();
    let sam_link = Team::open(&top).unwrap().add_with("Sam", &Access::only([("acme", Role::Editor)])).unwrap();
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    // Sam's own AI saves to his branch, and opens acme only: the base, loaded on the server, is not his to read
    let sam = Browser::open(addr, &sam_link);
    let claude = sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    let (text, bad) = call(addr, &claude, "propose_patch", region_rule("acme"));
    assert!(!bad && text.contains("\"saved_to\""), "{}", text);
    assert!(!text.contains("see_also") && !text.contains("acme-base") && !text.contains("the rows came from") && !text.contains("distinct channels"), "{}", text);
    // the owner's agent reads every space
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    let said = items(&j, "see_also");
    assert_eq!(said.len(), 2, "{}", j);
    assert_eq!(said[0], json!({ "space": "acme-base", "item": "DailyOrders.region", "says": "The region tag of the table the rows came from." }), "a field of the same name first: {}", j);
    assert_eq!(said[1], json!({ "space": "acme-base", "item": "DailyOrders", "says": "Do not combine distinct channels merely because they share a region tag." }), "\"regional\" is not \"region\": {}", j);
    assert!(!j.to_string().contains("\"item\":\"Mapping.region\""), "never the field itself: {}", j);
    let note = j["note"].as_str().unwrap();
    assert!(note.contains("Other rules name the same field (`see_also`). Check they agree. If one is out of date, fix it in its own space, or record a `conflict` decision naming both."), "{}", note);
    assert!(j.get("parent_says").is_none(), "Mapping is no kind: {}", j);
    // two fields written in one save never list each other: what the save wrote is its own
    let ops = json!([
        { "op": "set_property_description", "type": "Mapping", "property": "region", "text": "The region tag Globex sends; one channel per tag." },
        { "op": "set_property_description", "type": "Mapping", "property": "channel", "text": "The channel a region tag counts toward." },
    ]);
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "ops": ops, "reason": "Dana said so" }));
    let listed: Vec<&str> = j["see_also"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|i| i["item"].as_str().unwrap()).collect();
    assert_eq!(listed, vec!["DailyOrders.region", "DailyOrders", "Mapping"], "{}", j);
    // a customer key never saves, so it never reads any of this
    let key = Tokens::open(&top).unwrap().add("globex-reader", &TokenSpec::customer("globex")).unwrap();
    let (t, bad) = call(addr, &key, "propose_patch", region_rule("globex"));
    assert!(bad && !t.contains("see_also") && !t.contains("parent_says"), "{}", t);
    server.stop().unwrap();
}

#[test]
fn an_archived_space_is_never_quoted() {
    if !has_git() {
        return;
    }
    // no space builds on acme-base here, so it can be archived
    let f = acme("archived", false);
    let top = f.0.clone();
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    assert_eq!(items(&j, "see_also").len(), 2, "{}", j);
    lorefile::Workspace::open(&top).unwrap().archive("acme-base", "Dana").unwrap();
    let mut rule = region_rule("acme");
    rule["decided"]["statement"] = json!("Each region tag is one channel, whatever the table.");
    let j = save(addr, AGENT, "propose_patch", rule);
    assert!(j.get("see_also").is_none() && !j.to_string().contains("acme-base"), "{}", j);
    server.stop().unwrap();
}

/// Six rules name `region`: three are listed, in the brief's order (a field of the same name, then decisions and
/// guardrails, then a shared shape, then the rest).
#[test]
fn six_matches_give_the_three_that_rank_first() {
    let f = folder("six");
    let top = f.0.clone();
    space(&top, "acme", "", &[("types/mapping.yaml", MAPPING)], false);
    space(&top, "acme-notes", "", &[
        ("types/visit.yaml", "entity: Visit\ndescription: A sales visit in one region.\nproperties:\n  visit_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shape.yaml", "entity: Shape\ndescription: One row per region and day.\nproperties:\n  shape_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shape_eu.yaml", "entity: ShapeEu\nextends: Shape\ndescription: The EU table.\n"),
        ("types/account.yaml", "entity: Account\ndescription: A customer account.\nproperties:\n  account_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: Each account's region as sales calls it. }\ndecided:\n  - by: Dana\n    at: 2026-12-01\n    statement: Accounts never change region once signed.\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: ACC-1\n    name: has a region\n    applies_to: Account\n    rule: filled(region)\n    severity: warn\n    rationale: A region must be set before billing.\n"),
        ("glossary.yaml", "terms:\n  - term: patch\n    means: Visit\n    description: The visits of one sales region.\n"),
    ], false);
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    let said: Vec<(String, String)> = items(&j, "see_also").iter().map(|i| (i["space"].as_str().unwrap().to_string(), i["item"].as_str().unwrap().to_string())).collect();
    assert_eq!(said, vec![("acme-notes".to_string(), "Account.region".to_string()), ("acme-notes".to_string(), "Account".to_string()), ("acme-notes".to_string(), "guardrail ACC-1".to_string())], "{}", j);
    assert_eq!(items(&j, "see_also")[1]["says"], "Accounts never change region once signed.", "{}", j);
    server.stop().unwrap();
}

/// A workspace of 200 spaces: a save reads 50 of the others, says so, and quotes none past them.
#[test]
fn a_save_reads_fifty_other_spaces_and_says_so() {
    let f = folder("many");
    let top = f.0.clone();
    space(&top, "acme", "", &[("types/mapping.yaml", MAPPING)], false);
    for n in 1..=200 {
        let id = format!("s{:03}", n);
        let words = if n == 1 || n == 200 { format!("Each row of space {} has a region.", n) } else { format!("Rows of space {}.", n) };
        space(&top, &id, "", &[("types/thing.yaml", &format!("entity: Thing{}\ndescription: {}\nproperties:\n  thing_id: {{ type: string, key: true, description: Its id. }}\n", n, words))], false);
    }
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    let said = items(&j, "see_also");
    assert_eq!(said.len(), 1, "{}", j);
    assert_eq!(said[0]["space"], "s001", "{}", j);
    assert!(!j.to_string().contains("s200"), "{}", j);
    assert!(j["note"].as_str().unwrap().contains("(`see_also`; 50 spaces looked at, more not)"), "{}", j["note"]);
    server.stop().unwrap();
}
