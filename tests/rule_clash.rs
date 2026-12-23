//! A save shows the rules it might contradict (0.4.35): a change to a kind quotes what its parent says
//! (`parent_says`, Check A), and a change to what a field says lists the rules elsewhere in the workspace about a field so
//! called (`see_also`, Check B), rules before definitions. The made-up agency acme keeps a shared base, `acme-base`, whose
//! `DailyOrders` says never to add the regional and national tables together; `globex` builds on it, one kind per table;
//! `acme` is acme's own space, with `Mapping.region`, and doesn't build on the base. Dana owns the server; Sam opens
//! `acme` only; Lee opens every space.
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

fn note(j: &Json) -> String {
    j["note"].as_str().or(j["say"].as_str()).unwrap_or("").to_string()
}

/// `(space, item)` of each `see_also` item.
fn listed(j: &Json) -> Vec<(String, String)> {
    items(j, "see_also").iter().map(|i| (i["space"].as_str().unwrap_or("").to_string(), i["item"].as_str().unwrap_or("").to_string())).collect()
}

fn pair(space: &str, item: &str) -> (String, String) {
    (space.to_string(), item.to_string())
}

/// A person's own AI: their page, then their AI's token.
fn own_ai(addr: SocketAddr, link: &str) -> String {
    Browser::open(addr, link).ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string()
}

const PARENT_LINE: &str = "Before you go on: your kinds get the rules of what they build on (`parent_says`). If your change says the opposite, tell the user both and ask which is right; never change a shared shape for one kind. Until they say, add an open question on your kind that names both.";
const SEE_LINE: &str = "Before you go on: other rules name this field (`see_also`). If one says the opposite of your change, tell the user both and ask which is right, then fix the wrong one in its own space. Until they say, add an open question on your field that names both.";

/// Check A: describing one kind quotes its parent, in the base it lives in, whole when it is short; five kinds in one
/// save give one item that counts them; a save on an entity with no parent says nothing of it; a file, a bundle and a
/// run say it too. A kind's own words that name a field it gets from its parent look for rules about that field, and
/// the parent `parent_says` quotes is never listed there again.
#[test]
fn a_kinds_save_quotes_what_its_parent_says() {
    if !has_git() {
        return;
    }
    let f = acme("parent", true);
    let server = start(&f.0);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "globex", "op": "set_type_description", "type": "GlobexOrdersEu", "text": "Globex's EU orders, one row per day, summed across EU regions.", "reason": "Dana said so" }));
    let said = items(&j, "parent_says");
    assert_eq!(said.len(), 1, "{}", j);
    assert_eq!((said[0]["entity"].as_str(), said[0]["space"].as_str()), (Some("DailyOrders"), Some("acme-base")), "{}", j);
    assert_eq!(said[0]["lead"], "GlobexOrdersEu builds on acme-base · DailyOrders, which says:", "{}", j);
    assert_eq!(said[0]["says"], "Orders per day as each table reports them. Never add the regional and national tables together. Do not combine distinct channels merely because they share a region tag.", "short: whole, {}", j);
    assert!(note(&j).starts_with(PARENT_LINE), "first in the note: {}", note(&j));
    // "one row per day" names the field `day` it gets from DailyOrders: the rules about `day`, never DailyOrders again
    assert_eq!(listed(&j), vec![pair("acme-base", "DailyOrders.day"), pair("acme-base", "DailyOrders.revenue")], "{}", j);
    assert!(note(&j).contains(SEE_LINE), "{}", note(&j));
    // five kinds in one save: one item, counting them
    let ops: Vec<Json> = KINDS.iter().map(|k| json!({ "op": "set_type_description", "type": k, "text": format!("{}'s orders, as the table reports them.", k) })).collect();
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "globex", "ops": ops, "reason": "Dana said so" }));
    let said = items(&j, "parent_says");
    assert_eq!(said.len(), 1, "{}", j);
    assert!(said[0]["lead"].as_str().unwrap().starts_with("These 5 build on acme-base · DailyOrders"), "{}", j);
    // no parent, no key
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "op": "set_type_description", "type": "Mapping", "text": "Which of Globex's tables belong to which group.", "reason": "Dana said so" }));
    assert!(j.get("parent_says").is_none() && !note(&j).contains("parent_says"), "{}", j);
    // a file sent whole says it too, and a bundle
    let eu = "entity: GlobexOrdersEu\nextends: DailyOrders\ndescription: Globex's EU orders, regions added up.\n";
    let j = save(addr, AGENT, "propose_change", json!({ "space": "globex", "file": "types/globexorderseu.yaml", "content": eu, "reason": "x" }));
    assert_eq!(items(&j, "parent_says").len(), 1, "{}", j);
    let j = save(addr, AGENT, "propose_bundle", json!({ "space": "globex", "files": [{ "path": "types/globexordersus.yaml", "content": "entity: GlobexOrdersUs\nextends: DailyOrders\ndescription: Globex's US orders, regions added up.\n" }], "reason": "x" }));
    assert_eq!(items(&j, "parent_says")[0]["entity"], "DailyOrders", "{}", j);
    assert!(note(&j).starts_with(PARENT_LINE), "{}", j);
    // and what a run taught, in its `say`
    let run = json!({ "space": "globex", "run_name": "Globex's UK week", "run_at": "2026-12-22", "steps": [{ "n": 1, "action": "read the UK table", "result": "one row per day" }], "claims": [{ "op": "set_type_description", "type": "GlobexOrdersUk", "text": "Globex's UK orders, one row per day.", "evidence_step": 1 }], "answers": { "by": "Dana", "confirmed": [] }, "reason": "x" });
    let j = save(addr, AGENT, "learn_run", run);
    assert_eq!(items(&j, "parent_says")[0]["lead"], "GlobexOrdersUk builds on acme-base · DailyOrders, which says:", "{}", j);
    assert!(j["say"].as_str().unwrap().starts_with(PARENT_LINE), "{}", j);
    assert!(j.get("clash_note").is_none(), "the note's makings never reach the caller: {}", j);
    // a save that doesn't compile carries neither list nor its line
    let (t, _) = call(addr, AGENT, "propose_change", json!({ "space": "globex", "file": "types/globexorderseu.yaml", "content": "entity: GlobexOrdersEu\nextends: NoSuchShape\ndescription: Globex's EU orders.\n", "reason": "x" }));
    assert!(!t.contains("parent_says") && !t.contains("see_also") && !t.contains("Before you go on") && !t.contains("clash_note"), "{}", t);
    server.stop().unwrap();
}

/// Check B: a decision on `Mapping.region` in acme's own space lists the base's rules about the region tag, the shared
/// shape's rule first, though acme doesn't build on the base; never `Mapping.region` itself. Sam, who opens `acme` only,
/// is shown nothing of the base; Lee, who opens every space, is, on his own branch.
#[test]
fn a_fields_save_lists_rules_elsewhere_and_only_where_its_caller_may_read() {
    if !has_git() {
        return;
    }
    let f = acme("see-also", true);
    let top = f.0.clone();
    let team = Team::open(&top).unwrap();
    let sam_link = team.add_with("Sam", &Access::only([("acme", Role::Editor)])).unwrap();
    let lee_link = team.add_with("Lee", &Access::every(Role::Editor)).unwrap();
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    // Sam's own AI saves to his branch, and opens acme only: the base, loaded on the server, is not his to read
    let (text, bad) = call(addr, &own_ai(addr, &sam_link), "propose_patch", region_rule("acme"));
    assert!(!bad && text.contains("\"saved_to\""), "{}", text);
    assert!(!text.contains("see_also") && !text.contains("acme-base") && !text.contains("the rows came from") && !text.contains("distinct channels"), "{}", text);
    // Lee's own AI reads every space: on his branch, the list and its line
    let mut rule = region_rule("acme");
    rule["decided"]["statement"] = json!("Each region tag is one channel.");
    let j = save(addr, &own_ai(addr, &lee_link), "propose_patch", rule);
    assert!(j["saved_to"] == "your branch" && listed(&j).first() == Some(&pair("acme-base", "DailyOrders")) && note(&j).starts_with(SEE_LINE), "{}", j);
    // the owner's agent reads every space: the shared shape's rule, then the field of the same name
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    let said = items(&j, "see_also");
    assert_eq!(said.len(), 2, "{}", j);
    assert_eq!(said[0], json!({ "space": "acme-base", "item": "DailyOrders", "says": "Do not combine distinct channels merely because they share a region tag." }), "a rule before a definition, and \"regional\" is not \"region\": {}", j);
    assert_eq!(said[1], json!({ "space": "acme-base", "item": "DailyOrders.region", "says": "The region tag of the table the rows came from." }), "{}", j);
    assert!(!listed(&j).contains(&pair("acme", "Mapping.region")), "never the field itself: {}", j);
    assert!(note(&j).starts_with(SEE_LINE), "first in the note: {}", note(&j));
    assert!(j.get("parent_says").is_none(), "Mapping is no kind: {}", j);
    // two fields written in one save never list each other: what the save wrote is its own
    let ops = json!([
        { "op": "set_property_description", "type": "Mapping", "property": "region", "text": "The region tag Globex sends; one channel per tag." },
        { "op": "set_property_description", "type": "Mapping", "property": "channel", "text": "The channel a region tag counts toward." },
    ]);
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "ops": ops, "reason": "Dana said so" }));
    assert_eq!(listed(&j), vec![pair("acme-base", "DailyOrders"), pair("acme-base", "DailyOrders.region"), pair("acme", "Mapping")], "{}", j);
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

/// Six definitions name `region`: three are listed, rules before definitions (a decision or a guardrail's words, then a
/// shared shape, then a field of the same name, then the rest), and nothing quoted holds a character that shows as
/// nothing.
#[test]
fn rules_rank_before_definitions() {
    let f = folder("six");
    let top = f.0.clone();
    space(&top, "acme", "", &[("types/mapping.yaml", MAPPING)], false);
    space(&top, "acme-notes", "", &[
        ("types/visit.yaml", "entity: Visit\ndescription: A sales visit in one region.\nproperties:\n  visit_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shape.yaml", "entity: Shape\ndescription: One row per region and day.\nproperties:\n  shape_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shape_eu.yaml", "entity: ShapeEu\nextends: Shape\ndescription: The EU table.\n"),
        ("types/account.yaml", "entity: Account\ndescription: A customer account.\nproperties:\n  account_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: Each account's region as sales calls it. }\ndecided:\n  - by: Dana\n    at: 2026-12-01\n    statement: Accounts never change region once signed.\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: ACC-1\n    name: has a region\n    applies_to: Account\n    rule: filled(region)\n    severity: warn\n    rationale: \"A region must be set before billing.\\U000E0049\\U000E0047\\u2060\\uFEFF\\u202E\"\n"),
        ("glossary.yaml", "terms:\n  - term: patch\n    means: Visit\n    description: The visits of one sales region.\n"),
    ], false);
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    assert_eq!(listed(&j), vec![pair("acme-notes", "Account"), pair("acme-notes", "guardrail ACC-1"), pair("acme-notes", "Shape")], "{}", j);
    assert_eq!(items(&j, "see_also")[0]["says"], "Decided: Accounts never change region once signed.", "{}", j);
    assert_eq!(items(&j, "see_also")[1]["says"], "A region must be set before billing.", "no hidden characters: {}", j);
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
    assert!(note(&j).contains("(`see_also`; 50 spaces looked at, the rest not)"), "{}", note(&j));
    // nothing found says where it looked too (the re-check, N9)
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "op": "set_property_description", "type": "Mapping", "property": "mapping_id", "text": "Its id, as Dana keeps it.", "reason": "x" }));
    assert!(j.get("see_also").is_none() && note(&j).starts_with("Before you go on: no rule elsewhere that names `mapping_id` was found in the spaces looked at (50 spaces looked at, the rest not)."), "{}", note(&j));
    server.stop().unwrap();
}

/// The case that found the gap, as the ontology review built it: a 560-character shared shape with its rules last, plain
/// `region` fields in two client spaces, and acme's own space marked internal. Before any other space is opened the
/// note says which weren't looked at; then the shape's rule comes first in `see_also` and is quoted in `parent_says`; a
/// client's save quotes nothing of the internal space, another internal space's may; and the open question the note
/// asks for is taken as it is, adding no warning.
#[test]
fn the_incident_end_to_end() {
    let f = folder("incident");
    let top = f.0.clone();
    const SHAPE: &str = "entity: DailyOrders\ndescription: >-\n  Orders per day as each client's warehouse table reports them, one row per day and region tag. Every client\n  sends one or more tables in this shape: a national table, regional tables, and sometimes a table per sales\n  channel, each with its own region tag. The tables overlap: the national table already holds what the regional\n  ones hold, and a channel table may repeat rows of both. Revenue is in the table's own currency, before refunds.\n  Do not combine distinct channels merely because they share a region tag. Do not sum overlapping representations.\nproperties:\n  day: { type: date, key: true, description: The day the orders were placed. }\n  region: { type: string, key: true, description: The region tag of the table the rows came from. }\n  revenue: { type: number, unit: EUR, description: What was sold that day. }\ndecided:\n  - by: Dana\n    at: 2026-12-01\n    statement: Keep each client table as its own kind.\n";
    space(&top, "acme-base", "", &[("types/daily_orders.yaml", SHAPE)], false);
    space(&top, "acme", "", &[("types/mapping.yaml", "entity: Mapping\ndescription: Which client tables belong to which channel.\nproperties:\n  mapping_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: The region tag a client sends with each table. }\n  channel: { type: string, description: The channel a table counts toward. }\n")], false);
    let kinds = ["Eu", "Us", "Uk", "De", "Fr", "It", "Es", "Nl", "Se"];
    let files: Vec<(String, String)> = kinds.iter().map(|k| (format!("types/globexorders{}.yaml", k.to_lowercase()), format!("entity: GlobexOrders{}\nextends: DailyOrders\ndescription: Globex's {} orders table.\n", k, k))).collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    space(&top, "globex", "uses:\n  - space: acme-base\n", &refs, false);
    space(&top, "initech", "", &[("types/store.yaml", "entity: Store\ndescription: One of Initech's shops.\nproperties:\n  store_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: The region the store is in. }\n")], false);
    space(&top, "umbrella", "", &[("types/account.yaml", "entity: Account\ndescription: A customer account.\nproperties:\n  account_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: The sales region of the account. }\n")], false);
    let ws = lorefile::Workspace::open(&top).unwrap();
    ws.set_internal("acme", true, "Dana").unwrap();
    let server = start(&top);
    let addr = server.addr();
    // nobody has opened the other spaces yet: said, with what to search for
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    eprintln!("INCIDENT before any space is opened:\n{}", serde_json::to_string_pretty(&json!({ "see_also": j.get("see_also"), "note": j["note"] })).unwrap());
    assert!(j.get("see_also").is_none(), "{}", j);
    assert!(note(&j).starts_with("Before you go on: no rule elsewhere that names `region` was found in the spaces looked at (4 spaces not looked at, acme-base, globex, initech and umbrella: nobody has opened them since the server started; `search` them for `region` before you go on)."), "{}", note(&j));
    load_all(addr);
    // save 1: acme's own AI writes the rule on Mapping.region
    let mut rule = region_rule("acme");
    rule["decided"]["statement"] = json!("Tables that share a region tag count as one channel.");
    let j = save(addr, AGENT, "propose_patch", rule);
    eprintln!("INCIDENT save 1 (acme · Mapping.region):\n{}", serde_json::to_string_pretty(&json!({ "see_also": j["see_also"], "note": j["note"] })).unwrap());
    let said = items(&j, "see_also");
    assert_eq!((said[0]["space"].as_str(), said[0]["item"].as_str()), (Some("acme-base"), Some("DailyOrders")), "{}", j);
    assert!(said[0]["says"].as_str().unwrap().ends_with("Do not combine distinct channels merely because they share a region tag."), "the rule, first: {}", j);
    assert_eq!(listed(&j)[1..], [pair("acme-base", "DailyOrders.region"), pair("initech", "Store.region")], "{}", j);
    // save 2: nine kinds described so, in globex
    let ops: Vec<Json> = kinds.iter().map(|k| json!({ "op": "set_type_description", "type": format!("GlobexOrders{}", k), "text": format!("Globex's {} orders table. Its region tag says which channel it is: tables with the same tag are one channel.", k) })).collect();
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "globex", "ops": ops, "reason": "the user said so" }));
    eprintln!("INCIDENT save 2 (9 kinds in globex):\n{}", serde_json::to_string_pretty(&json!({ "parent_says": j["parent_says"], "see_also": j["see_also"], "note": j["note"] })).unwrap());
    let parent = &items(&j, "parent_says")[0];
    assert_eq!(parent["lead"], "These 9 build on acme-base · DailyOrders, which says:", "{}", j);
    let says = parent["says"].as_str().unwrap();
    assert!(says.starts_with("Orders per day as each client's warehouse table reports them, one row per day and region tag. … ") && says.contains("Do not combine distinct channels merely because they share a region tag. Do not sum overlapping representations. (cut: `describe` DailyOrders in acme-base reads all of it) Decided: Keep each client table as its own kind."), "{}", says);
    assert!(note(&j).starts_with(PARENT_LINE) && note(&j).contains(SEE_LINE), "{}", note(&j));
    assert!(!listed(&j).iter().any(|(s, _)| s == "acme"), "an internal space is never quoted into a client's: {}", j);
    // into another internal space, it is
    ws.set_internal("umbrella", true, "Dana").unwrap();
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "umbrella", "op": "add_decision", "kind": "entity", "name": "Account", "field": "region", "decided": { "by": "Dana", "at": "2026-12-23", "statement": "Accounts in one region are one market." }, "reason": "x" }));
    assert_eq!(listed(&j).first(), Some(&pair("acme", "Mapping.region")), "{}", j);
    assert!(items(&j, "see_also")[0]["says"].as_str().unwrap().starts_with("Decided: "), "{}", j);
    // what the note asks for is taken as it is: an open question that names both rules by space and name
    let ask = json!({ "space": "acme", "op": "add_decision", "kind": "entity", "name": "Mapping", "field": "region", "decided": { "by": "Dana", "at": "2026-12-23", "status": "open", "statement": "Does acme · Mapping.region agree with acme-base · DailyOrders about tables that share a region tag?" }, "reason": "the save's answer showed both rules" });
    let j = save(addr, AGENT, "propose_patch", ask);
    eprintln!("INCIDENT the open question the note asks for:\n{}", serde_json::to_string_pretty(&json!({ "written": j["written"], "warnings": j["warnings"], "see_also": j.get("see_also"), "note": j["note"] })).unwrap());
    assert!(j["ok"] == true && j["written"] == true && j["warnings"] == 0 && j["diagnostics"].as_array().is_some_and(|d| d.is_empty()), "{}", j);
    // and it is no new rule: it starts neither check again, so the note asks for nothing more (the re-check, S-A)
    assert!(j.get("see_also").is_none() && j.get("parent_says").is_none() && !note(&j).contains("Before you go on"), "{}", j);
    let ask = json!({ "space": "globex", "op": "add_decision", "kind": "entity", "name": "GlobexOrdersEu", "decided": { "by": "Dana", "at": "2026-12-23", "status": "open", "statement": "Does globex · GlobexOrdersEu agree with acme-base · DailyOrders about tables that share a region tag?" }, "reason": "the save's answer showed both rules" });
    let j = save(addr, AGENT, "propose_patch", ask);
    assert!(j["written"] == true && j.get("parent_says").is_none() && j.get("see_also").is_none() && !note(&j).contains("Before you go on"), "{}", j);
    server.stop().unwrap();
}

/// Two parents at most, nearest first, a parent with nothing to say skipped, and how many more there were; a save that
/// changes only a kind's rows says nothing of its parents.
#[test]
fn parents_are_two_at_most_nearest_first() {
    let f = folder("chain");
    let top = f.0.clone();
    space(&top, "chain", "", &[
        ("types/top.yaml", "entity: Top\ndescription: Top says never to mix currencies.\nproperties:\n  top_id: { type: string, key: true, description: Its id. }\n"),
        ("types/root.yaml", "entity: Root\nextends: Top\ndescription: Root says one row per day.\n"),
        ("types/base.yaml", "entity: Base\nextends: Root\ndescription: Base says one table per client.\n"),
        ("types/mid.yaml", "entity: Mid\nextends: Base\n"),
        ("types/leaf.yaml", "entity: Leaf\nextends: Mid\ndescription: A leaf.\n"),
    ], false);
    let server = start(&top);
    let addr = server.addr();
    let j = save(addr, AGENT, "propose_patch", json!({ "op": "set_type_description", "type": "Leaf", "text": "A leaf of the chain.", "reason": "x" }));
    let names: Vec<String> = items(&j, "parent_says").iter().map(|p| p["entity"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(names, vec!["Base", "Root"], "{}", j);
    assert!(note(&j).contains("(`parent_says`; 1 more parent not quoted)"), "{}", note(&j));
    // only its rows: nothing of what it builds on
    let j = save(addr, AGENT, "propose_change", json!({ "file": "types/leaf.yaml", "content": "entity: Leaf\nextends: Mid\ndescription: A leaf of the chain.\ninstances:\n  - { top_id: L-1 }\n", "reason": "x" }));
    assert!(j.get("parent_says").is_none(), "{}", j);
    server.stop().unwrap();
}

/// A space deleted while the server runs (from the library, as from the command line) is gone: it can't be described,
/// and no save quotes it (a 0.4.34 bug the 0.4.35 security review found).
#[test]
fn a_space_deleted_while_the_server_runs_is_gone() {
    let f = folder("deleted");
    let top = f.0.clone();
    space(&top, "acme", "", &[("types/mapping.yaml", MAPPING)], false);
    space(&top, "hooli", "", &[("types/thing.yaml", "entity: Thing\ndescription: A thing.\nproperties:\n  thing_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: Each thing has a region tag. }\n")], false);
    let lee = Team::open(&top).unwrap().add_with("Lee", &Access::every(Role::Editor)).unwrap();
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", region_rule("acme"));
    assert!(listed(&j).contains(&pair("hooli", "Thing.region")), "{}", j);
    let ws = lorefile::Workspace::open(&top).unwrap();
    ws.archive("hooli", "Dana").unwrap();
    ws.delete("hooli", "hooli", "Dana").unwrap();
    let lee_ai = own_ai(addr, &lee);
    let (t, bad) = call(addr, &lee_ai, "describe", json!({ "space": "hooli", "name": "Thing" }));
    assert!(bad && !t.contains("Each thing has a region tag"), "{}", t);
    let mut rule = region_rule("acme");
    rule["decided"]["statement"] = json!("Each region tag is one channel.");
    let j = save(addr, &lee_ai, "propose_patch", rule);
    assert!(!j.to_string().contains("hooli"), "{}", j);
    server.stop().unwrap();
}

/// The re-check's blocker (B3): a caller who may not read private definitions names a private field in an entity's own
/// words; Lorefile never looks for it, so the answer neither lists rules about it nor says its name back. A caller who
/// may read them gets the rules, each private one tagged, another space's too; one who may not never sees another
/// space's private field either.
#[test]
fn a_private_fields_name_never_comes_back() {
    let f = folder("private-name");
    let top = f.0.clone();
    space(&top, "globex", "", &[
        ("types/invoice.yaml", "entity: Invoice\ndescription: An invoice.\nproperties:\n  invoice_id: { type: string, key: true, description: Its number. }\n  zone: { type: string, description: Where it is billed. }\n  secret_note: { type: string, description: What only finance reads., private: true }\n"),
        ("types/ledger.yaml", "entity: Ledger\ndescription: The books.\nprivate: true\nproperties:\n  ledger_id: { type: string, key: true, description: Its id. }\n  secret_note: { type: string, description: The secret note of a ledger line. }\n"),
    ], false);
    space(&top, "initech", "", &[
        ("types/thing.yaml", "entity: Thing\ndescription: Each thing keeps a secret note. Each thing has a zone.\nproperties:\n  thing_id: { type: string, key: true, description: Its id. }\n"),
        ("types/vault.yaml", "entity: Vault\ndescription: Where things are kept.\nprivate: true\nproperties:\n  vault_id: { type: string, key: true, description: Its id. }\n  secret_note: { type: string, description: A vault's secret note. }\n  zone: { type: string, description: The vault's zone. }\n"),
    ], false);
    space(&top, "late", "", &[("types/item.yaml", "entity: Item\ndescription: An item with a secret note.\nproperties:\n  item_id: { type: string, key: true, description: Its id. }\n")], false);
    let prop = Tokens::open(&top).unwrap().add("prop-all", &TokenSpec::propose()).unwrap();
    let server = start(&top);
    let addr = server.addr();
    // initech is opened; late never is
    let (_, bad) = call(addr, AGENT, "summary", json!({ "space": "initech" }));
    assert!(!bad);
    let words = json!({ "space": "globex", "op": "set_type_description", "type": "Invoice", "text": "An invoice, filed with its Secret Note.", "reason": "r" });
    for who in [prop.as_str(), AGENT] {
        let (t, bad) = call(addr, who, "propose_patch", words.clone());
        assert!(!bad, "{}", t);
        eprintln!("PRIVATE NAME, a caller who may not read it:\n{}", t);
        let low = t.to_lowercase();
        assert!(!low.contains("secret_note") && !low.contains("see_also") && !t.contains("Before you go on") && !low.contains("ledger") && !low.contains("vault"), "nothing of the private field: {}", t);
    }
    // a caller who may read private definitions: the rules about it, the private ones tagged, another space's too
    let mut seen = words.clone();
    seen["text"] = json!("An invoice, filed with its secret note and its zone.");
    seen["include_private"] = json!(true);
    let j = save(addr, AGENT, "propose_patch", seen);
    eprintln!("PRIVATE NAME, a caller who may read it:\n{}", serde_json::to_string_pretty(&json!({ "see_also": j["see_also"], "note": j["note"] })).unwrap());
    let said = items(&j, "see_also");
    assert_eq!(listed(&j), vec![pair("globex", "Ledger.secret_note"), pair("initech", "Vault.secret_note"), pair("initech", "Vault.zone")], "{}", j);
    assert!(said.iter().all(|i| i["private"].is_string()), "{}", j);
    assert!(note(&j).contains("(1 space not looked at, late: nobody has opened it since the server started; `search` it for `zone` or `secret_note` before you go on)"), "{}", note(&j));
    // one who may not, on a public field: another space's private field never, its public words yes
    let zone = json!({ "space": "globex", "op": "set_property_description", "type": "Invoice", "property": "zone", "text": "Where it is billed, by zone.", "reason": "r" });
    for who in [prop.as_str(), AGENT] {
        let j = save(addr, who, "propose_patch", zone.clone());
        assert!(listed(&j).contains(&pair("initech", "Thing")) && !listed(&j).contains(&pair("initech", "Vault.zone")), "{}", j);
        assert!(items(&j, "see_also").iter().all(|i| i.get("private").is_none()) && !j.to_string().to_lowercase().contains("vault"), "{}", j);
    }
    server.stop().unwrap();
}

/// A shared base marked internal is still quoted into the spaces built on it (the re-check, S-B): their AIs read it
/// there anyway, and no customer key reads a space built on an internal one. An internal space they don't build on
/// stays out.
#[test]
fn an_internal_base_is_still_quoted_into_the_spaces_built_on_it() {
    let f = folder("internal-base");
    let top = f.0.clone();
    space(&top, "core", "", &[("types/shape.yaml", "entity: Shape\ndescription: One row per day. Never add two region tags together.\nproperties:\n  day: { type: date, key: true, description: The day. }\n  region: { type: string, key: true, description: The region tag of the row. }\n")], false);
    space(&top, "client", "uses:\n  - space: core\n", &[("types/shape_eu.yaml", "entity: ShapeEu\nextends: Shape\ndescription: The EU table.\n")], false);
    space(&top, "ops", "", &[("types/thing.yaml", "entity: Thing\ndescription: Ops' own list.\nproperties:\n  thing_id: { type: string, key: true, description: Its id. }\n  region: { type: string, description: Each region tag is one channel, in ops. }\n")], false);
    let ws = lorefile::Workspace::open(&top).unwrap();
    ws.set_internal("core", true, "Dana").unwrap();
    ws.set_internal("ops", true, "Dana").unwrap();
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "client", "op": "set_type_description", "type": "ShapeEu", "text": "The EU table, one region tag a row.", "reason": "x" }));
    assert_eq!(items(&j, "parent_says").first().and_then(|p| p["space"].as_str()), Some("core"), "{}", j);
    assert!(items(&j, "parent_says")[0]["says"].as_str().unwrap().contains("Never add two region tags together."), "{}", j);
    assert_eq!(listed(&j), vec![pair("core", "Shape.region")], "the base's field, never ops: {}", j);
    assert!(!j.to_string().contains("ops"), "{}", j);
    server.stop().unwrap();
}

/// What else Check B looks for, and what it doesn't: a field an extension adds; at most 100 fields, said so; never the
/// fields of an entity the save adds, nor what `learn_schema` drafts.
#[test]
fn check_b_looks_for_extension_fields_and_100_at_most_never_a_new_entitys() {
    let f = folder("triggers");
    let top = f.0.clone();
    space(&top, "acme-base", "", &[("types/daily_orders.yaml", DAILY_ORDERS)], false);
    space(&top, "globex", "preview: [extend@1]\nuses:\n  - space: acme-base\n", &[("types/daily_orders_ext.yaml", "entity: DailyOrders\nextend: true\nproperties:\n  sales_market: { type: string, description: The market Globex files the table under. }\n")], false);
    space(&top, "umbrella", "", &[("types/account.yaml", "entity: Account\ndescription: A customer account.\nproperties:\n  account_id: { type: string, key: true, description: Its id. }\n  sales_market: { type: string, description: Sales markets are never merged across brands. }\n  region: { type: string, description: The sales region of the account. }\n")], false);
    let wide: String = (1..=150).map(|i| format!("  f{:03}: {{ type: string, description: Column {}. }}\n", i, i)).collect();
    space(&top, "acme", "", &[("types/wide.yaml", &format!("entity: Wide\ndescription: A wide table.\nproperties:\n  wide_id: {{ type: string, key: true, description: Its id. }}\n{}", wide))], false);
    let server = start(&top);
    let addr = server.addr();
    load_all(addr);
    // a field an extension adds, its description changed
    let ext = "entity: DailyOrders\nextend: true\nproperties:\n  sales_market: { type: string, description: The market Globex files the table under; one market a tag. }\n";
    let j = save(addr, AGENT, "propose_change", json!({ "space": "globex", "file": "types/daily_orders_ext.yaml", "content": ext, "reason": "x" }));
    assert_eq!(listed(&j), vec![pair("umbrella", "Account.sales_market")], "{}", j);
    // 150 field descriptions in one save: 100 looked for, said so
    let changed: String = (1..=150).map(|i| format!("  f{:03}: {{ type: string, description: Column {} as sent. }}\n", i, i)).collect();
    let j = save(addr, AGENT, "propose_change", json!({ "space": "acme", "file": "types/wide.yaml", "content": format!("entity: Wide\ndescription: A wide table.\nproperties:\n  wide_id: {{ type: string, key: true, description: Its id. }}\n{}", changed), "reason": "x" }));
    assert!(note(&j).contains("(looked for 100 of the fields you wrote about, not the other 50)"), "{}", note(&j));
    // a new entity's fields: nothing looked for
    let j = save(addr, AGENT, "propose_patch", json!({ "space": "acme", "op": "add_type", "name": "Store", "description": "A shop.", "properties": { "store_id": { "type": "string", "key": true, "description": "Its id." }, "region": { "type": "string", "description": "The region tag of the shop." } }, "reason": "x" }));
    assert!(j.get("see_also").is_none() && !note(&j).contains("Before you go on"), "{}", j);
    // nor what learn_schema drafts
    let draft = json!({ "space": "acme", "source": { "kind": "bigquery", "project": "acme-data", "dataset": "acme_ops" }, "tables": [{ "name": "regions", "comment": "One row per region tag.", "rows": 10, "columns": [{ "name": "region_id", "type": "STRING", "key": true, "comment": "The region's id." }, { "name": "region", "type": "STRING", "comment": "The region tag a client sends." }] }], "answers": { "area": "Ops", "by": "Dana" } });
    let (t, bad) = call(addr, AGENT, "learn_schema", draft);
    assert!(!bad && !t.contains("see_also") && !t.contains("Before you go on"), "{}", t);
    server.stop().unwrap();
}
