//! Customer keys (specs/2026-12-19-client-data-with-context.md, Parts 3 and 4). The made-up operator Acme serves its
//! customers through its own server. Its workspace holds four spaces: `acme`, its own business, marked internal;
//! `customer-base`, what every customer may read; and `customer-globex` and `customer-northwind`, one per customer,
//! each built on `customer-base`. Acme's onboarding code holds a key-making key, and makes one customer key per customer
//! through `/api/keys`; its server answers each customer with that key, server to server.
//!
//! The canary: a word only `customer-northwind` holds, one only `acme` holds, and a private word in `customer-globex`
//! and in `customer-base` never reach Globex's key, in any answer to any of its tools, nor in what its preview says;
//! their counts do. No answer, description or instruction a customer key reads names Lorefile.
#![cfg(feature = "serve")]

use lorefile::{Access, HostCaller, Role, ServeOptions, Server, TokenLevel, TokenSpec, Tokens, Verified, Workspace};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "customer-keys-login-0123456789abcdefghijklm";
const AGENT: &str = "customer-keys-agent-0123456789abcdefghijklm";
/// Words only one place holds: the other customer, the operator's own business, and two private definitions.
const NORTHWIND_WORD: &str = "walruswidget";
const ACME_WORD: &str = "retainerfee";
const PRIVATE_HERE: &str = "latepayer";
const PRIVATE_BASE: &str = "marginsecret";
/// The ten tools a customer key may be offered.
const TEN: [&str; 10] = ["summary", "can_answer", "describe", "search", "list", "where_is", "constraints_for", "validate", "neighbors", "releases"];

/// A workspace folder of its own, removed when dropped.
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

/// Acme's four spaces, `acme` marked internal.
fn acme(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-customer-keys-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    put(&top, "acme/ontology.yaml", "name: acme\nformat: 5\ndescription: Acme's own business.\n");
    put(&top, "acme/types/retainer.yaml", &format!("entity: Retainer\ndescription: What a customer pays every month, the {} included.\nproperties:\n  retainer_id: {{ type: string, key: true, description: Its id. }}\n", ACME_WORD));
    put(&top, "customer-base/ontology.yaml", "name: customer-base\nformat: 5\ndescription: What every customer may read.\nareas:\n  - name: Sales\n    description: Campaigns and their money.\n    entities: [Campaign]\n");
    put(&top, "customer-base/types/campaign.yaml", "entity: Campaign\narea: Sales\ndescription: One paid push for a brand.\nowner: Priya Shah\nproperties:\n  campaign_id: { type: string, key: true, description: Its id in the ads tool. }\n  spend: { type: number, description: What it cost. }\n");
    put(&top, "customer-base/private/types/hoard.yaml", &format!("entity: Hoard\ndescription: The {} the operator keeps to itself.\nproperties:\n  hoard_id: {{ type: string, key: true, description: Its id. }}\n", PRIVATE_BASE));
    put(&top, "customer-globex/ontology.yaml", "name: customer-globex\nformat: 5\ndescription: Globex's numbers.\nuses:\n  - { space: customer-base }\n");
    put(&top, "customer-globex/types/order.yaml", "entity: Order\ndescription: One Globex order.\nowner: Lee\nproperties:\n  order_id: { type: string, key: true, description: The shop's order id. }\n  total: { type: number, description: What the customer paid. }\nsource:\n  connection: globex_share\n  table: orders\n");
    put(&top, "customer-globex/sources/globex_share.yaml", "connection: globex_share\nkind: snowflake\ndescription: \"Globex's share, views over Acme's copy of its data.\"\ndatabase: ACME_DB\nschema: GLOBEX_SHARE\nauth: env\n");
    put(&top, "customer-globex/glossary.yaml", "terms:\n  - term: Globex week\n    means: Order\n    description: Monday to Sunday, in Globex's own time zone.\n");
    put(&top, "customer-globex/private/types/grudge.yaml", &format!("entity: Grudge\ndescription: Globex is a {}.\nproperties:\n  grudge_id: {{ type: string, key: true, description: Its id. }}\n", PRIVATE_HERE));
    put(&top, "customer-northwind/ontology.yaml", "name: customer-northwind\nformat: 5\ndescription: Northwind's numbers.\nuses:\n  - { space: customer-base }\n");
    put(&top, "customer-northwind/types/shipment.yaml", &format!("entity: Shipment\ndescription: A box of {}s.\nproperties:\n  shipment_id: {{ type: string, key: true, description: Its id. }}\n", NORTHWIND_WORD));
    Workspace::open(&top).unwrap().set_internal("acme", true, "Dana").unwrap();
    Folder(top)
}

struct Resp {
    status: u16,
    body: String,
}

impl Resp {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or(Json::String(self.body.clone()))
    }
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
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
    Resp { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), body: String::from_utf8_lossy(&whole).into_owned() }
}

/// A call with a bearer, as the operator's server makes it.
fn with(addr: SocketAddr, bearer: &str, method: &str, path: &str, body: Option<Json>) -> Resp {
    let auth = format!("Bearer {}", bearer);
    let mut h = vec![("Authorization", auth.as_str())];
    if body.is_some() {
        h.push(("Content-Type", "application/json"));
    }
    http(addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default())
}

/// A JSON-RPC message to `/mcp` with a customer key: the reply.
fn mcp(addr: SocketAddr, key: &str, msg: Json) -> Resp {
    let auth = format!("Bearer {}", key);
    http(addr, "POST", "/mcp", &[("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string())
}

fn call(addr: SocketAddr, key: &str, tool: &str, args: Json) -> Resp {
    mcp(addr, key, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }))
}

fn start(f: &Folder) -> Server {
    Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap()
}

/// The key-making key, made the way the owner makes it (`lorefile token add onboarding --makes-keys`).
fn maker(f: &Folder) -> String {
    Tokens::open(&f.0).unwrap().add("acme-onboarding", &TokenSpec::makes_keys()).unwrap()
}

/// Make Globex's key through `/api/keys`, as Acme's onboarding code does: its answer.
fn make_globex(addr: SocketAddr, maker: &str) -> Json {
    let r = with(addr, maker, "POST", "/api/keys", Some(json!({ "name": "globex", "space": "customer-globex" })));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// Test 1 and 8: the key-making key makes a key once, lists it without it, says what it sees, and revokes it; revoking
/// the key-making key leaves the keys it made working.
#[test]
fn a_key_making_key_makes_lists_shows_and_revokes_customer_keys() {
    let f = acme("make");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let made = make_globex(addr, &maker);
    let key = made["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("lft_"), "{}", made);
    assert_eq!(made["space"], "customer-globex");
    assert_eq!(made["tools"].as_array().unwrap().len(), 10, "{}", made);
    // the note: customer-globex builds on customer-base, which this key can't open
    let w = made["warnings"].as_array().unwrap();
    assert!(w.iter().any(|w| w["kind"] == "reads_base" && w["base"] == "customer-base" && w["says"].as_str().unwrap().contains("mark customer-base internal")), "{}", made);
    // a name used, a typo'd space, the internal space and a space built on it
    let again = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "globex", "space": "customer-globex" })));
    assert_eq!((again.status, again.json()["error"].as_str().unwrap()), (409, "a key named globex exists"));
    let typo = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "x", "space": "customer-globx" })));
    assert_eq!((typo.status, typo.json()["error"].as_str().unwrap()), (404, "no space named 'customer-globx'"));
    let internal = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "acme-key", "space": "acme" })));
    assert_eq!((internal.status, internal.json()["error"].as_str().unwrap()), (409, "acme is internal: a customer key can't read it"));
    // the list: no key in it
    let list = with(addr, &maker, "GET", "/api/keys", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(!list.body.contains(&key) && !list.body.contains("sha256"), "{}", list.body);
    let rows = list.json()["keys"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0]["name"].as_str(), rows[0]["space"].as_str(), rows[0]["made_by"].as_str()), (Some("globex"), Some("customer-globex"), Some("acme-onboarding")));
    // what it sees now, and what a key would see
    let sees = with(addr, &maker, "GET", "/api/keys/globex", None);
    assert_eq!(sees.status, 200, "{}", sees.body);
    assert!(sees.json()["lines"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("customer-globex")), "{}", sees.body);
    let would = with(addr, &maker, "POST", "/api/keys/preview", Some(json!({ "space": "customer-northwind" })));
    assert_eq!(would.status, 200, "{}", would.body);
    assert_eq!(would.json()["space"], "customer-northwind");
    // the key answers
    let r = call(addr, &key, "summary", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    // revoking the key-making key leaves the key it made working
    Tokens::open(&f.0).unwrap().revoke("acme-onboarding").unwrap();
    assert_eq!(call(addr, &key, "summary", json!({})).status, 200);
    assert_eq!(with(addr, &maker, "GET", "/api/keys", None).status, 401);
    // a key-making key with a list of its own reaches those spaces only
    let narrow = Tokens::open(&f.0).unwrap().add("northwind-only", &TokenSpec::makes_keys().spaces(["customer-northwind"])).unwrap();
    assert_eq!(with(addr, &narrow, "GET", "/api/keys/globex", None).status, 404);
    assert_eq!(with(addr, &narrow, "POST", "/api/keys/globex/revoke", None).status, 404);
    let other = with(addr, &narrow, "POST", "/api/keys", Some(json!({ "name": "g2", "space": "customer-globex" })));
    assert_eq!((other.status, other.json()["error"].as_str().unwrap()), (404, "no space named 'customer-globex'"));
    // revoke: the next call is 401
    let maker2 = Tokens::open(&f.0).unwrap().add("acme-onboarding-2", &TokenSpec::makes_keys()).unwrap();
    let gone = with(addr, &maker2, "POST", "/api/keys/globex/revoke", None);
    assert_eq!(gone.status, 200, "{}", gone.body);
    let after = call(addr, &key, "summary", json!({}));
    assert_eq!(after.status, 401);
    // the 401 a revoked key reads names no product, no file and no setting (the 0.4.29 security review, S5)
    assert!(!after.body.to_ascii_lowercase().contains("lorefile") && !after.body.contains("auth.toml") && after.body.contains("revoked, or never made"), "{}", after.body);
    // a name another token holds: refused without saying it is a token's (S4)
    let taken = with(addr, &maker2, "POST", "/api/keys", Some(json!({ "name": "northwind-only", "space": "customer-globex" })));
    assert_eq!((taken.status, taken.json()["error"].as_str().unwrap()), (409, "the name northwind-only can't be used: pick another"), "{}", taken.body);
    // each make and revoke is a line in the team's log
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    assert!(log.contains("made the customer key globex for customer-globex") && log.contains("revoked the customer key globex of customer-globex"), "{}", log);
}

/// Test 2: the key-making key does nothing else, and nothing but it is taken on `/api/keys`.
#[test]
fn a_key_making_key_does_nothing_else() {
    let f = acme("only");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let key = make_globex(addr, &maker)["key"].as_str().unwrap().to_string();
    let on_mcp = mcp(addr, &maker, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(on_mcp.status, 403, "{}", on_mcp.body);
    assert!(on_mcp.body.contains("send it to /api/keys only"), "{}", on_mcp.body);
    for (method, path, body) in [("GET", "/api/spaces", None), ("POST", "/api/tokens", Some(json!({ "app": "Claude" }))), ("GET", "/api/team", None), ("POST", "/s/customer-globex/api/patch", Some(json!({ "op": "add_term", "term": "x", "means": "Order" })))] {
        let r = with(addr, &maker, method, path, body);
        assert!(r.status == 401 || r.status == 403, "{} {}: {} {}", method, path, r.status, r.body);
    }
    // the agent token, a customer key, and a made-up bearer are no key-making key
    for bearer in [AGENT, key.as_str(), "lft_not-a-key"] {
        let r = with(addr, bearer, "GET", "/api/keys", None);
        assert_eq!(r.status, 401, "{}: {}", bearer, r.body);
    }
}

/// Test 3: a customer key can't be widened, by API or by hand.
#[test]
fn a_customer_key_cant_be_widened() {
    let f = acme("wide");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    for tool in ["query", "needs_you", "propose_patch", "instances", "tables"] {
        let r = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "wide", "space": "customer-globex", "tools": [tool] })));
        assert_eq!(r.status, 400, "{}: {}", tool, r.body);
    }
    // narrowed: offered what it was given, in the ten's order
    let r = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "small", "space": "customer-globex", "tools": ["validate", "summary"] })));
    assert_eq!(r.status, 200, "{}", r.body);
    let small = r.json()["key"].as_str().unwrap().to_string();
    let listed = mcp(addr, &small, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).json();
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["summary", "validate"]);
    // a hand-made file that widens a customer key turns every named token off
    let file = f.0.join(".lorefile/tokens.json");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"version\": 4"), "{}", text);
    fs::write(&file, text.replacen("\"customer\": true", "\"customer\": true, \"private\": true", 1)).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(call(addr, &small, "summary", json!({})).status, 401);
    fs::write(&file, &text).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(call(addr, &small, "summary", json!({})).status, 200);
}

/// Test 4: an internal space, and a space built on it, are never given to a key; a key whose space comes to build on
/// one is paused, and answers again once that changes.
#[test]
fn an_internal_space_is_never_read_and_a_key_built_on_one_is_paused() {
    let f = acme("internal");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let key = make_globex(addr, &maker)["key"].as_str().unwrap().to_string();
    // a space that builds on acme through another base: refused, saying through which
    put(&f.0, "customer-initech/ontology.yaml", "name: customer-initech\nformat: 5\ndescription: Initech's numbers.\nuses:\n  - { space: customer-mid }\n");
    put(&f.0, "customer-mid/ontology.yaml", "name: customer-mid\nformat: 5\ndescription: A base on a base.\nuses:\n  - { space: acme }\n");
    let r = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "initech", "space": "customer-initech" })));
    // a key-making key is told it builds on an internal space, never which (the 0.4.29 security review, S4); the owner is
    assert_eq!((r.status, r.json()["error"].as_str().unwrap()), (409, "customer-initech builds on a space marked internal: a customer key can't read it"), "{}", r.body);
    let owner = Tokens::open(&f.0).unwrap().add("initech", &TokenSpec::customer("customer-initech"));
    assert!(owner.as_ref().is_err_and(|e| e.to_string().contains("customer-initech builds on acme (through customer-mid), which is internal")), "{:?}", owner);
    // a key-making key that reaches Globex alone, made while Globex reads no internal space (one for a space built on
    // an internal one is refused: it could make no key there)
    let narrow = Tokens::open(&f.0).unwrap().add("globex-only", &TokenSpec::makes_keys().spaces(["customer-globex"])).unwrap();
    // Globex's space comes to build on acme: its key is paused, with why
    let manifest = f.0.join("customer-globex/ontology.yaml");
    let was = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, was.replace("  - { space: customer-base }\n", "  - { space: customer-base }\n  - { space: acme }\n")).unwrap();
    let paused = call(addr, &key, "summary", json!({}));
    assert_eq!(paused.status, 403, "{}", paused.body);
    assert!(paused.json()["error"].as_str().unwrap().starts_with("This key is paused: customer-globex builds on a space marked internal"), "{}", paused.body);
    assert!(!paused.body.to_ascii_lowercase().contains("lorefile") && !paused.body.contains("acme"), "{}", paused.body);
    // the preview says so too, and a key-making key that reaches Globex alone reads nothing of acme: not its name, its
    // areas, its counts or its private ones
    for bearer in [maker.as_str(), narrow.as_str()] {
        let sees = with(addr, bearer, "GET", "/api/keys/globex", None);
        assert!(sees.json()["paused"].as_str().is_some(), "{}", sees.body);
        assert!(!sees.body.contains("\"acme\"") && !sees.body.contains("on acme") && !sees.body.contains(ACME_WORD) && !sees.body.contains("Retainer") && sees.body.contains("\"lines\""), "{}", sees.body);
        assert!(sees.json().get("opens").is_none() && sees.json().get("sources").is_none() && sees.json().get("names").is_none(), "{}", sees.body);
    }
    // taken out again: it answers
    fs::write(&manifest, &was).unwrap();
    assert_eq!(call(addr, &key, "summary", json!({})).status, 200);
    // the mark taken off acme: a key may be made for it
    Workspace::open(&f.0).unwrap().set_internal("acme", false, "Dana").unwrap();
    assert_eq!(with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "acme-key", "space": "acme" }))).status, 200);
}

/// Every tool a customer key is offered, called the way an AI calls it, and the messages around them: every answer.
fn everything(addr: SocketAddr, key: &str) -> Vec<Resp> {
    let mut out = vec![
        mcp(addr, key, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "clientInfo": { "name": "Acme's server" } } })),
        mcp(addr, key, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })),
        mcp(addr, key, json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })),
    ];
    let calls = [
        ("summary", json!({})),
        ("summary", json!({ "include_private": true })),
        ("can_answer", json!({ "question": "What did Globex's orders total last week?" })),
        ("describe", json!({ "name": "Order" })),
        ("describe", json!({ "name": "Campaign" })),
        ("describe", json!({ "name": "Retainer" })),
        ("describe", json!({ "name": "Grudge", "include_private": true })),
        ("describe", json!({ "name": "Hoard", "include_private": true })),
        ("describe", json!({ "name": "Shipment" })),
        // each canary's first letters only: an answer says back what it was asked
        ("search", json!({ "q": &NORTHWIND_WORD[..6] })),
        ("search", json!({ "q": &ACME_WORD[..8] })),
        ("search", json!({ "q": &PRIVATE_HERE[..6], "include_private": true })),
        ("search", json!({ "q": &PRIVATE_BASE[..8], "include_private": true })),
        ("list", json!({ "kind": "entity", "include_private": true })),
        ("list", json!({ "kind": "source" })),
        ("where_is", json!({ "type": "Order" })),
        ("constraints_for", json!({ "type": "Order" })),
        ("validate", json!({})),
        ("neighbors", json!({ "name": "Order" })),
        ("releases", json!({})),
        ("query", json!({ "sql": "select 1" })),
        ("propose_patch", json!({ "op": "add_term", "term": "x", "means": "Order" })),
        ("describe", json!({ "name": "Shipment", "space": "customer-northwind" })),
        ("describe", json!({ "name": "Retainer", "space": "acme" })),
    ];
    for (tool, args) in calls {
        out.push(call(addr, key, tool, args));
    }
    out
}

/// Test 5 and 6: the canary, and no name.
#[test]
fn a_customer_key_reads_its_space_only_and_never_reads_lorefile() {
    let f = acme("canary");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let made = make_globex(addr, &maker);
    let key = made["key"].as_str().unwrap().to_string();
    let answers = everything(addr, &key);
    // it answers: the customer's own definitions, and what it reads from the base
    let all: String = answers.iter().map(|r| r.body.clone()).collect::<Vec<_>>().join("\n");
    assert!(all.contains("One Globex order") && all.contains("One paid push for a brand"), "{}", all);
    for r in &answers {
        assert_eq!(r.status, 200, "{}", r.body);
        for word in [NORTHWIND_WORD, ACME_WORD, PRIVATE_HERE, PRIVATE_BASE] {
            assert!(!r.body.contains(word), "{} in {}", word, r.body);
        }
        assert!(!r.body.to_ascii_lowercase().contains("lorefile"), "the name in {}", r.body);
    }
    // the instructions are the customer key's own
    let init = answers[0].json();
    assert!(init["result"]["instructions"].as_str().unwrap().starts_with("These are the definitions for customer-globex"), "{}", init);
    assert_eq!(init["result"]["serverInfo"]["name"], "definitions");
    assert_eq!(init["result"]["serverInfo"]["version"], "1", "no release number of the product's: {}", init);
    // offered the ten, no more
    let tools: Vec<String> = answers[1].json()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(tools, TEN.map(String::from));
    // the preview never names a private definition, nor another space's words; it counts them
    let preview = made["sees"].to_string();
    for word in [NORTHWIND_WORD, ACME_WORD, PRIVATE_HERE, PRIVATE_BASE, "Grudge", "Hoard"] {
        assert!(!preview.contains(word), "{} in {}", word, preview);
    }
    assert_eq!(made["sees"]["left_out"]["private"], 2, "{}", preview);
}

/// Test 7: the preview is the truth: what it counts is what `list` gives the key.
#[test]
fn the_preview_counts_what_the_key_lists() {
    let f = acme("truth");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let made = make_globex(addr, &maker);
    let key = made["key"].as_str().unwrap().to_string();
    for (kind, counted) in [("entity", "entities"), ("source", "sources"), ("word", "words"), ("metric", "metrics"), ("guardrail", "guardrails")] {
        let r = call(addr, &key, "list", json!({ "kind": kind }));
        let text = r.json()["result"]["content"][0]["text"].as_str().unwrap().to_string();
        let listed = if text.starts_with("No ") { 0 } else { text.split(" in all").next().and_then(|h| h.rsplit(' ').next()).and_then(|n| n.replace(',', "").parse::<u64>().ok()).unwrap_or_else(|| panic!("{}", text)) };
        assert_eq!(made["sees"]["opens"][counted].as_u64(), Some(listed), "{}: {} / {}", kind, made["sees"], text);
    }
    assert_eq!(made["sees"]["opens"]["entities"], 2, "Order and Campaign: {}", made["sees"]);
    let sources = made["sees"]["sources"].as_array().unwrap();
    assert!(sources.iter().any(|s| s["name"] == "globex_share" && s["kind"] == "snowflake" && s["where"] == "ACME_DB.GLOBEX_SHARE"), "{}", made["sees"]);
}

/// Part 4.2: a person given a space without the base it builds on is told what they read through it, on Settings › Team.
#[test]
fn a_person_given_a_space_without_its_base_is_told_what_they_read_from_it() {
    let f = acme("team");
    let server = start(&f);
    let addr = server.addr();
    let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
    let head_cookie = {
        // the login link's cookie
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(format!("GET {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\n\r\n", path, addr.port()).as_bytes()).unwrap();
        let mut b = String::new();
        let _ = s.read_to_string(&mut b);
        b.lines().find_map(|l| l.strip_prefix("Set-Cookie: ").or_else(|| l.strip_prefix("set-cookie: "))).unwrap().split(';').next().unwrap().to_string()
    };
    let body = json!({ "name": "Priya", "access": { "spaces": { "customer-globex": { "role": "reader" } } }, "by": "Dana" }).to_string();
    let added = http(addr, "POST", "/api/team", &[("Cookie", head_cookie.as_str()), ("Content-Type", "application/json"), ("X-Lorefile", "page")], &body);
    assert_eq!(added.status, 200, "{}", added.body);
    let notes = added.json()["notes"].clone();
    assert!(notes.as_array().unwrap().iter().any(|n| n.as_str().unwrap().starts_with("Priya will also read") && n.as_str().unwrap().ends_with("from customer-base, through customer-globex.")), "{}", added.body);
    // the owner marks a space internal on Settings › Workspace › Spaces, and takes the mark off
    let on = http(addr, "POST", "/api/workspace/spaces/customer-northwind/internal", &[("Cookie", head_cookie.as_str()), ("Content-Type", "application/json"), ("X-Lorefile", "page")], &json!({ "on": true, "by": "Dana" }).to_string());
    assert_eq!(on.status, 200, "{}", on.body);
    assert!(on.json()["spaces"].as_array().unwrap().iter().any(|s| s["id"] == "customer-northwind" && s["internal"] == true), "{}", on.body);
    assert_eq!(Workspace::open(&f.0).unwrap().internal().unwrap(), ["acme", "customer-northwind"]);
}

/// Test 10, in part: an app that runs Lorefile with its own sign-in (`ServeOptions::identify`) lets a customer key
/// through its door; when its sign-in names nobody, Lorefile takes the key from the workspace's own list, and the key
/// answers as on any server. A key-making key reaches `/api/keys` the same way.
#[test]
fn a_customer_key_answers_through_an_app_that_signs_people_in() {
    let f = acme("host");
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).identify(|_req| None);
    let server = Server::start(&f.0, &options).unwrap();
    let addr = server.addr();
    let maker = maker(&f);
    let key = make_globex(addr, &maker)["key"].as_str().unwrap().to_string();
    let r = call(addr, &key, "describe", json!({ "name": "Order" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("One Globex order") && !r.body.to_ascii_lowercase().contains("lorefile"), "{}", r.body);
    assert_eq!(with(addr, &maker, "POST", "/api/keys/globex/revoke", None).status, 200);
    assert_eq!(call(addr, &key, "summary", json!({})).status, 401);
}

/// The 0.4.29 security review, B1: a `uses:` entry spelled so this computer's own files take it for an internal space's
/// folder (another case, another Unicode form of the same letter, a letter that folds to another, a slash) never reads
/// that space. On macOS and Windows the folder opens by any such spelling; the space is read only by the exact name every
/// check reads it by, so the key is refused, or reads nothing of it.
#[test]
fn a_spelling_the_disk_takes_for_an_internal_folder_never_reaches_it() {
    for (internal, spelt) in [
        ("acm\u{e9}", "ACM\u{c9}"),
        ("acm\u{e9}", "acme\u{301}"),
        ("acme-staff", "acme-\u{17f}taff"),
        ("kpi", "\u{212a}pi"),
        ("acme", "ACME"),
        ("acme", "acme/"),
        ("acme", "./acme"),
    ] {
        let f = acme("spelt");
        if internal != "acme" {
            put(&f.0, &format!("{}/ontology.yaml", internal), &format!("name: {}\nformat: 5\ndescription: Kept to the operator.\n", internal));
            put(&f.0, &format!("{}/types/retainer.yaml", internal), &format!("entity: Retainer\ndescription: What a customer pays every month, the {} included.\nproperties:\n  retainer_id: {{ type: string, key: true, description: Its id. }}\n", ACME_WORD));
            Workspace::open(&f.0).unwrap().set_internal(internal, true, "Dana").unwrap();
        }
        put(&f.0, "customer-globex/ontology.yaml", &format!("name: customer-globex\nformat: 5\ndescription: Globex's numbers.\nuses:\n  - {{ space: customer-base }}\n  - {{ space: {} }}\n", serde_json::to_string(spelt).unwrap()));
        let server = start(&f);
        let addr = server.addr();
        let maker = maker(&f);
        let made = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "globex", "space": "customer-globex" })));
        // refused (it builds on the internal space), or made for a space that reads nothing of it
        assert!(made.status == 409 || made.status == 200, "{:?}: {} {}", spelt, made.status, made.body);
        assert!(!made.body.contains(ACME_WORD), "{:?}: {}", spelt, made.body);
        if made.status == 409 {
            continue;
        }
        let key = made.json()["key"].as_str().unwrap().to_string();
        let described = call(addr, &key, "describe", json!({ "name": "Retainer" }));
        assert!(described.body.contains("Nothing named 'Retainer'"), "{:?} reached {}: {}", spelt, internal, described.body);
        for r in [described, call(addr, &key, "search", json!({ "q": &ACME_WORD[..8] })), call(addr, &key, "list", json!({ "kind": "entity" })), call(addr, &key, "summary", json!({}))] {
            assert!(!r.body.contains(ACME_WORD) && !r.body.contains("\"Retainer\"") && !r.body.contains("- Retainer"), "{:?} reached {}: {}", spelt, internal, r.body);
        }
        let sees = with(addr, &maker, "GET", "/api/keys/globex", None);
        assert!(!sees.body.contains(ACME_WORD) && !sees.body.contains(&format!("\"space\":\"{}\"", internal)), "{:?}: {}", spelt, sees.body);
    }
}

/// The cookie a link that ends in `?token=…` sets: the owner's from the login link, or a person's from theirs.
fn cookie_of(addr: SocketAddr, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(format!("GET {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\n\r\n", path, addr.port()).as_bytes()).unwrap();
    let mut b = String::new();
    let _ = s.read_to_string(&mut b);
    b.lines().find_map(|l| l.strip_prefix("Set-Cookie: ").or_else(|| l.strip_prefix("set-cookie: "))).unwrap_or_else(|| panic!("no cookie for {}: {}", path, b)).split(';').next().unwrap().to_string()
}

/// The owner's cookie, from the login link.
fn owner_cookie(server: &Server) -> String {
    cookie_of(server.addr(), &server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap())
}

/// A call from the page: the cookie, the page's write header and its name, and any other headers.
fn on_page(addr: SocketAddr, cookie: &str, method: &str, path: &str, body: Option<Json>, more: &[(&str, &str)]) -> Resp {
    let mut h = vec![("Cookie", cookie), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana")];
    h.extend_from_slice(more);
    if body.is_some() {
        h.push(("Content-Type", "application/json"));
    }
    http(addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default())
}

/// The tokens' names in the folder's file, made and revoked as they are.
fn token_names(f: &Folder) -> Vec<String> {
    Tokens::open(&f.0).unwrap().list().unwrap().into_iter().map(|t| t.name).collect()
}

/// A key-making key made on the page (spec Part 3.2, "or on the page: Settings › Connections, the owner only"), for an
/// owner with no command line: it is shown once, makes customer keys on `/api/keys` like one made with
/// `lorefile token add --makes-keys`, is listed to the owner without its key, and a revoke of it holds while the keys it
/// made go on working. Each make and revoke is a line in the team's log.
#[test]
fn the_owner_makes_a_key_making_key_on_the_page_and_revokes_it() {
    let f = acme("maker-page");
    let server = start(&f);
    let addr = server.addr();
    let cookie = owner_cookie(&server);
    let made = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "onboarding" })), &[]);
    assert_eq!(made.status, 200, "{}", made.body);
    let j = made.json();
    let maker = j["key"].as_str().unwrap().to_string();
    assert!(maker.starts_with("lft_"), "{}", made.body);
    assert_eq!((j["name"].as_str(), &j["spaces"]), (Some("onboarding"), &Json::Null), "{}", made.body);
    assert!(j["says"].as_str().unwrap().contains("for every space that isn't internal") && j["says"].as_str().unwrap().contains("reads no space"), "{}", made.body);
    // it does what a key-making key made on the command line does
    let globex = make_globex(addr, &maker);
    let key = globex["key"].as_str().unwrap().to_string();
    assert_eq!(with(addr, &maker, "GET", "/api/keys", None).json()["keys"][0]["made_by"], "onboarding");
    assert_eq!(call(addr, &key, "summary", json!({})).status, 200);
    // it is listed to the owner, by name, without its key; a key-making key never reads the list of them
    let listed = on_page(addr, &cookie, "GET", "/api/keys", None, &[]);
    assert_eq!(listed.status, 200, "{}", listed.body);
    let makers = listed.json()["makers"].as_array().unwrap().clone();
    assert_eq!(makers.len(), 1, "{}", listed.body);
    assert_eq!((makers[0]["name"].as_str(), &makers[0]["spaces"]), (Some("onboarding"), &Json::Null), "{}", listed.body);
    assert!(makers[0]["made_at"].as_str().is_some_and(|t| t.starts_with("20")), "{}", listed.body);
    assert!(!listed.body.contains(&maker) && !listed.body.contains("sha256"), "{}", listed.body);
    let theirs = with(addr, &maker, "GET", "/api/keys", None);
    assert_eq!(theirs.status, 200, "{}", theirs.body);
    assert!(theirs.json().get("makers").is_none(), "{}", theirs.body);
    // one kept to some spaces reaches those only
    let narrow = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "northwind-onboarding", "spaces": ["customer-northwind"] })), &[]);
    assert_eq!(narrow.status, 200, "{}", narrow.body);
    assert_eq!(narrow.json()["spaces"], json!(["customer-northwind"]));
    let narrow_key = narrow.json()["key"].as_str().unwrap().to_string();
    let other = with(addr, &narrow_key, "POST", "/api/keys", Some(json!({ "name": "g2", "space": "customer-globex" })));
    assert_eq!((other.status, other.json()["error"].as_str().unwrap()), (404, "no space named 'customer-globex'"));
    assert_eq!(with(addr, &narrow_key, "POST", "/api/keys", Some(json!({ "name": "northwind", "space": "customer-northwind" }))).status, 200);
    // what it refuses: a name in use, a space that isn't there, an empty list (never every space by accident), a bad name
    for (body, status, said) in [
        (json!({ "name": "onboarding" }), 409, "a token named onboarding exists: pick another name"),
        (json!({ "name": "globex" }), 409, "a token named globex exists: pick another name"),
        (json!({ "name": "x", "spaces": ["customer-globx"] }), 404, "no space named 'customer-globx'"),
        (json!({ "name": "x", "spaces": [] }), 400, "spaces is a list"),
        (json!({ "name": "x", "spaces": "customer-globex" }), 400, "spaces is a list"),
        (json!({ "name": "Not A Name" }), 400, "a token's name is"),
    ] {
        let r = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(body.clone()), &[]);
        assert_eq!(r.status, status, "{}: {}", body, r.body);
        assert!(r.json()["error"].as_str().unwrap().starts_with(said), "{}: {}", body, r.body);
    }
    assert_eq!(token_names(&f), ["onboarding", "globex", "northwind-onboarding", "northwind"]);
    // the revoke takes out a key-making key only: a customer key's name is one that isn't there to it
    let wrong = on_page(addr, &cookie, "POST", "/api/keys/makers/globex/revoke", Some(json!({})), &[]);
    assert_eq!((wrong.status, wrong.json()["error"].as_str().unwrap()), (404, "no key-making key named globex"));
    assert_eq!(call(addr, &key, "summary", json!({})).status, 200);
    // and a customer key named like the route is still a customer key's revoke
    let gone = on_page(addr, &cookie, "POST", "/api/keys/makers/onboarding/revoke", Some(json!({})), &[]);
    assert_eq!(gone.status, 200, "{}", gone.body);
    assert_eq!(gone.json()["revoked"], "onboarding");
    assert!(gone.json()["makers"].as_array().unwrap().iter().all(|m| m["name"] != "onboarding"), "{}", gone.body);
    // the revoke holds: its next call is 401, and again; the keys it made go on working
    for _ in 0..2 {
        assert_eq!(with(addr, &maker, "GET", "/api/keys", None).status, 401);
        assert_eq!(with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "late", "space": "customer-globex" }))).status, 401);
    }
    assert_eq!(call(addr, &key, "summary", json!({})).status, 200);
    let again = on_page(addr, &cookie, "POST", "/api/keys/makers/onboarding/revoke", Some(json!({})), &[]);
    assert_eq!(again.status, 404, "{}", again.body);
    assert!(!token_names(&f).contains(&"onboarding".to_string()) && !token_names(&f).contains(&"late".to_string()));
    // a key-making key revoked from Settings › Connections' own list is a line in the log too
    assert_eq!(on_page(addr, &cookie, "POST", "/api/tokens/northwind-onboarding/revoke", Some(json!({})), &[]).status, 200);
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    for said in ["made the key-making key onboarding, for every space that isn't internal", "made the key-making key northwind-onboarding, for customer-northwind", "revoked the key-making key onboarding, for every space that isn't internal", "revoked the key-making key northwind-onboarding, for customer-northwind"] {
        assert!(log.contains(said), "{} not in {}", said, log);
    }
    assert!(log.lines().filter(|l| l.contains("key-making key")).all(|l| l.contains("Dana via page")), "{}", log);
    // the command line's and the library's are lines in the log too
    let lib = Tokens::open(&f.0).unwrap();
    lib.add("library-onboarding", &TokenSpec::makes_keys()).unwrap();
    lib.revoke("library-onboarding").unwrap();
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    assert!(log.contains("made the key-making key library-onboarding") && log.contains("revoked the key-making key library-onboarding"), "{}", log);
}

/// Only the workspace's owner, signed in on the page, makes or revokes a key-making key: nobody signed out, no person on
/// the team, nobody an app signed in, and no bearer at all, a key-making key's own, the agent token's, the login token's,
/// a customer key's, an AI app's, a person's. A write without the page's header, or from another site, is refused as
/// every page write is. Nothing is made, and nothing is taken out.
#[test]
fn nobody_but_the_owner_on_the_page_makes_or_revokes_a_key_making_key() {
    let f = acme("maker-who");
    let server = start(&f);
    let addr = server.addr();
    let cookie = owner_cookie(&server);
    let maker = maker(&f);
    let key = make_globex(addr, &maker)["key"].as_str().unwrap().to_string();
    let ai = Tokens::open(&f.0).unwrap().add("nightly", &TokenSpec::read()).unwrap();
    // Priya, on the team as an Owner of every space, signed in with her own link
    let added = on_page(addr, &cookie, "POST", "/api/team", Some(json!({ "name": "Priya", "access": { "every": { "role": "owner" } } })), &[]);
    assert_eq!(added.status, 200, "{}", added.body);
    let priya_token = added.json()["added"]["token"].as_str().unwrap().to_string();
    let priya = cookie_of(addr, added.json()["added"]["path"].as_str().unwrap());
    let before = token_names(&f);
    let make = json!({ "name": "sneaky" });
    for path in ["/api/keys/makers", "/api/keys/makers/acme-onboarding/revoke"] {
        let body = if path.ends_with("revoke") { json!({}) } else { make.clone() };
        // no sign-in at all
        let r = http(addr, "POST", path, &[("Content-Type", "application/json"), ("X-Lorefile", "page")], &body.to_string());
        assert_eq!(r.status, 401, "{}: {}", path, r.body);
        // every bearer, a key-making key's too, alone and beside the owner's cookie
        // a tab after `Bearer` is a bearer too (the 0.4.30 security review, N5)
        for bearer in [maker.as_str(), AGENT, LOGIN, key.as_str(), ai.as_str(), priya_token.as_str(), "lft_not-a-key"] {
            for auth in [format!("Bearer {}", bearer), format!("Bearer\t{}", bearer), format!("bearer \t {}", bearer)] {
                let alone = http(addr, "POST", path, &[("Authorization", auth.as_str()), ("Content-Type", "application/json")], &body.to_string());
                assert!(alone.status == 401 || alone.status == 403, "{} with {:?}: {} {}", path, auth, alone.status, alone.body);
                let beside = on_page(addr, &cookie, "POST", path, Some(body.clone()), &[("Authorization", auth.as_str())]);
                assert!(beside.status == 401 || beside.status == 403, "{} with {:?} and the cookie: {} {}", path, auth, beside.status, beside.body);
            }
        }
        let by_maker = with(addr, &maker, "POST", path, Some(body.clone()));
        assert_eq!(by_maker.status, 403, "{}", by_maker.body);
        assert!(by_maker.json()["error"].as_str().unwrap().contains("never with a bearer"), "{}", by_maker.body);
        // a person on the team, Owner of every space or not
        let r = on_page(addr, &priya, "POST", path, Some(body.clone()), &[]);
        assert_eq!((r.status, r.json()["error"].as_str().unwrap_or("")), (403, "Only the workspace's owner, who signs in with the login token, makes and revokes key-making keys."), "{}", r.body);
        // the owner, without the page's header, or from another site
        let r = http(addr, "POST", path, &[("Cookie", cookie.as_str()), ("Content-Type", "application/json")], &body.to_string());
        assert_eq!(r.status, 403, "{}", r.body);
        let r = on_page(addr, &cookie, "POST", path, Some(body.clone()), &[("Origin", "https://elsewhere.example")]);
        assert_eq!(r.status, 403, "{}", r.body);
    }
    // a GET is no make
    assert_eq!(on_page(addr, &cookie, "GET", "/api/keys/makers/acme-onboarding/revoke", None, &[]).status, 405);
    // Priya reads no list of them either
    assert_eq!(on_page(addr, &priya, "GET", "/api/keys", None, &[]).status, 403);
    assert_eq!(token_names(&f), before, "nothing made, nothing taken out");
    assert_eq!(with(addr, &maker, "GET", "/api/keys", None).status, 200, "the key-making key still works");
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    assert!(!log.contains("sneaky") && !log.contains("revoked the key-making key"), "{}", log);
}

/// An app that runs Lorefile with its own sign-in (`ServeOptions::identify`): the somebody it signs in is never the
/// workspace's owner here, whatever level it gives them, so they make no key-making key; the app itself, calling as the
/// owner with the login token's cookie (its sign-in naming nobody on that call), makes and revokes one.
#[test]
fn an_app_s_caller_makes_no_key_making_key_and_the_app_as_owner_does() {
    let f = acme("maker-app");
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).identify(|req| {
        req.header("Cookie").filter(|c| c.contains("app_session=")).and_then(|_| Some(HostCaller::new(Verified::new("Maya", "app-sign-in").ok()?, TokenLevel::Direct)))
    });
    let server = Server::start(&f.0, &options).unwrap();
    let addr = server.addr();
    let r = http(addr, "POST", "/api/keys/makers", &[("Cookie", "app_session=maya"), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Maya"), ("Content-Type", "application/json")], &json!({ "name": "mayas" }).to_string());
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(token_names(&f).is_empty(), "{:?}", token_names(&f));
    // the app, as the owner: the login token's cookie, the write header a script sends
    let cookie = owner_cookie(&server);
    let made = http(addr, "POST", "/api/keys/makers", &[("Cookie", cookie.as_str()), ("X-Lorefile", "write"), ("Content-Type", "application/json")], &json!({ "name": "onboarding", "by": "Dana" }).to_string());
    assert_eq!(made.status, 200, "{}", made.body);
    let maker = made.json()["key"].as_str().unwrap().to_string();
    assert_eq!(make_globex(addr, &maker)["space"], "customer-globex");
    let gone = http(addr, "POST", "/api/keys/makers/onboarding/revoke", &[("Cookie", cookie.as_str()), ("X-Lorefile", "write"), ("Content-Type", "application/json")], "{}");
    assert_eq!(gone.status, 200, "{}", gone.body);
    assert_eq!(with(addr, &maker, "GET", "/api/keys", None).status, 401);
}

/// A customer key that asks for private definitions is told it never reads them, and nothing about how a person could
/// allow it or where to ask, as nothing anybody does changes that.
#[test]
fn a_customer_key_asking_for_private_definitions_is_told_it_never_reads_them() {
    let f = acme("private-words");
    let server = start(&f);
    let addr = server.addr();
    let key = make_globex(addr, &maker(&f))["key"].as_str().unwrap().to_string();
    for (tool, args) in [("summary", json!({ "include_private": true })), ("list", json!({ "kind": "entity", "include_private": true })), ("describe", json!({ "name": "Order", "include_private": true }))] {
        let r = call(addr, &key, tool, args);
        assert_eq!(r.status, 200, "{}", r.body);
        let said = r.json()["result"]["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str().map(str::to_string)).collect::<Vec<_>>().join("\n");
        assert!(said.contains("include_private is never allowed on this connection") && said.contains("no setting changes that"), "{}: {}", tool, said);
        assert!(!said.contains("--private") && !said.contains("A person can allow it") && !said.contains("May read private definitions") && !said.contains("on a local connection"), "{}: {}", tool, said);
    }
    // a named token that may not read them is still told how a person can allow it
    let ai = Tokens::open(&f.0).unwrap().add("nightly", &TokenSpec::read()).unwrap();
    let said = call(addr, &ai, "summary", json!({ "include_private": true, "space": "customer-globex" })).body;
    assert!(said.contains("making it with --private"), "{}", said);
    // and the bearer /api/keys refuses is told where the owner makes a key-making key, the page included
    let r = with(addr, &ai, "GET", "/api/keys", None);
    assert_eq!(r.status, 401);
    assert!(r.json()["error"].as_str().unwrap().contains("Make a key-making key") && r.json()["error"].as_str().unwrap().contains("--makes-keys"), "{}", r.body);
    // a customer key may be the one told: the product isn't named (the 0.4.30 reviews)
    let told = with(addr, &key, "GET", "/api/keys", None);
    assert_eq!(told.status, 401);
    assert!(!told.body.to_lowercase().contains("lorefile"), "{}", told.body);
    // nor is a customer key offered `include_private`, whose words say how a person could allow it
    let listed = mcp(addr, &key, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let tools = listed.json()["result"]["tools"].as_array().cloned().unwrap_or_default();
    assert!(!tools.is_empty(), "{}", listed.body);
    for tool in &tools {
        assert!(tool["inputSchema"]["properties"].get("include_private").is_none(), "{} offers include_private", tool["name"]);
        // nor a file's text (0.4.31)
        assert!(tool["inputSchema"]["properties"].get("yaml").is_none(), "{} offers yaml", tool["name"]);
    }
    // sent anyway, it is the answer without it
    let read = call(addr, &key, "describe", json!({ "name": "Order", "yaml": true }));
    assert_eq!(read.status, 200, "{}", read.body);
    assert!(read.body.contains("Order") && !read.body.contains("\\\"seen\\\"") && !read.body.contains("propose_change {file, content, seen}"), "{}", read.body);
    // what it is told without one: the new words, never the product's name
    let unknown = call(addr, &key, "describe", json!({ "name": "Nothing" })).body;
    assert!(unknown.contains("It may be private: this connection reads no private definition."), "{}", unknown);
    let summary = call(addr, &key, "summary", json!({})).body;
    assert!(summary.contains("This connection never reads private definitions."), "{}", summary);
    assert!(!summary.to_lowercase().contains("lorefile") && !unknown.to_lowercase().contains("lorefile"));
    // a named token that may not read them is still offered the argument
    let theirs = mcp(addr, &ai, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert!(theirs.json()["result"]["tools"].as_array().unwrap().iter().any(|t| t["inputSchema"]["properties"].get("include_private").is_some()), "{}", theirs.body);
}

/// A customer key named `makers` (0.4.30 reviews): `GET /api/keys/makers` still says what it sees, as in 0.4.29, to the
/// key-making key and to the owner. Only a POST is the key-making keys' own route, and any bearer sent there, whichever
/// it is, is told no bearer makes or revokes one.
#[test]
fn a_customer_key_named_makers_is_still_shown_and_the_makers_route_takes_no_bearer() {
    let f = acme("named-makers");
    let server = start(&f);
    let addr = server.addr();
    let m = maker(&f);
    let made = with(addr, &m, "POST", "/api/keys", Some(json!({ "name": "makers", "space": "customer-globex" })));
    assert_eq!(made.status, 200, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_string();
    let theirs = with(addr, &m, "GET", "/api/keys/makers", None);
    assert_eq!((theirs.status, theirs.json()["space"].as_str()), (200, Some("customer-globex")), "{}", theirs.body);
    let cookie = owner_cookie(&server);
    let owners = on_page(addr, &cookie, "GET", "/api/keys/makers", None, &[]);
    assert_eq!((owners.status, owners.json()["space"].as_str()), (200, Some("customer-globex")), "{}", owners.body);
    // any bearer on the key-making keys' own route: no bearer at all, whichever
    for bearer in [m.as_str(), AGENT, LOGIN, key.as_str(), "lft_not_a_key_at_all_0000000000000000"] {
        for path in ["/api/keys/makers", "/api/keys/makers/acme-onboarding/revoke"] {
            let r = with(addr, bearer, "POST", path, Some(json!({ "name": "sneaky" })));
            assert_eq!(r.status, 403, "{} {}: {}", path, &bearer[..8], r.body);
            assert!(r.json()["error"].as_str().unwrap().contains("never with a bearer"), "{}", r.body);
        }
    }
    assert!(token_names(&f).contains(&"acme-onboarding".to_string()) && !token_names(&f).contains(&"sneaky".to_string()));
    // and the customer key named `makers` is revoked as any customer key is
    assert_eq!(with(addr, &m, "POST", "/api/keys/makers/revoke", Some(json!({}))).status, 200);
    assert_eq!(call(addr, &key, "summary", json!({})).status, 401);
}

/// A key-making key may be kept to no internal space, nor one built on it (0.4.30 reviews): it could make no key there.
/// On the page, in any spelling, and with the library alike.
#[test]
fn a_key_making_key_is_never_kept_to_an_internal_space() {
    let f = acme("maker-internal");
    let server = start(&f);
    let addr = server.addr();
    let cookie = owner_cookie(&server);
    for spaces in [json!(["acme"]), json!(["ACME"]), json!(["customer-globex", "acme"])] {
        let r = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "inside", "spaces": spaces })), &[]);
        assert_eq!(r.status, 409, "{}: {}", spaces, r.body);
        assert!(r.json()["error"].as_str().unwrap().contains("could make no customer key there"), "{}", r.body);
    }
    assert!(Tokens::open(&f.0).unwrap().add("inside", &TokenSpec::makes_keys().spaces(["acme"])).is_err());
    // a space built on it: marking customer-base internal closes the customer spaces built on it too
    Workspace::open(&f.0).unwrap().set_internal("customer-base", true, "Dana").unwrap();
    let r = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "inside", "spaces": ["customer-globex"] })), &[]);
    assert_eq!(r.status, 409, "{}", r.body);
    assert!(!token_names(&f).contains(&"inside".to_string()));
}

/// A key-making key whose spaces were all taken off its list (`tokens::drop_space` leaves an empty one) reaches no space,
/// and its row, its log line and its event say so, never "every space" (0.4.30 reviews). The events tell the two apart:
/// `spaces` is `null` for every space that isn't internal, a list for its own, and an empty list for none.
#[test]
fn a_key_making_key_whose_spaces_were_taken_off_says_no_space() {
    let f = acme("maker-emptied");
    let seen: std::sync::Arc<std::sync::Mutex<Vec<Json>>> = Default::default();
    let keep = seen.clone();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).on_event(std::sync::Arc::new(move |e: &lorefile::Event| keep.lock().unwrap().push(serde_json::to_value(e).unwrap())))).unwrap();
    let addr = server.addr();
    let cookie = owner_cookie(&server);
    assert_eq!(on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "every" })), &[]).status, 200);
    assert_eq!(on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "narrow", "spaces": ["customer-northwind"] })), &[]).status, 200);
    // its one space taken off its list, as a new space of that id with "listed": "clear" does
    let at = f.0.join(".lorefile/tokens.json");
    let mut file: Json = serde_json::from_str(&fs::read_to_string(&at).unwrap()).unwrap();
    for t in file["tokens"].as_array_mut().unwrap() {
        if t["name"] == "narrow" {
            t["spaces"] = json!([]);
        }
    }
    fs::write(&at, serde_json::to_string_pretty(&file).unwrap()).unwrap();
    let listed = on_page(addr, &cookie, "GET", "/api/keys", None, &[]).json();
    let row = listed["makers"].as_array().unwrap().iter().find(|m| m["name"] == "narrow").cloned().unwrap();
    assert_eq!(row["spaces"], json!([]), "{}", listed);
    // it makes no key anywhere
    let gone = on_page(addr, &cookie, "POST", "/api/keys/makers/narrow/revoke", Some(json!({})), &[]);
    assert_eq!(gone.status, 200, "{}", gone.body);
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    assert!(log.contains("revoked the key-making key narrow, for no space: its spaces were taken off its list"), "{}", log);
    assert!(!log.contains("revoked the key-making key narrow, for every space"), "{}", log);
    // the events, as a webhook reads them
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let find = |kind: &str, key: &str| seen.lock().unwrap().iter().find(|e| e["kind"] == kind && e["key"] == key).cloned();
    while find("key_maker_revoked", "narrow").is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // `null` written, not left out: a webhook reads the field either way
    let every = find("key_maker_made", "every").unwrap_or_else(|| panic!("{:?}", seen.lock().unwrap()));
    assert_eq!(every.as_object().and_then(|o| o.get("spaces")), Some(&Json::Null), "{}", every);
    assert_eq!(find("key_maker_made", "narrow").map(|e| e["spaces"].clone()), Some(json!(["customer-northwind"])));
    assert_eq!(find("key_maker_revoked", "narrow").map(|e| e["spaces"].clone()), Some(json!([])));
}

/// A customer's space is deleted, and a new one takes its name with "Clear them": the key that read it alone is revoked,
/// which the page says before and after, and every other named token goes on working. Before 0.4.39 the key was left with
/// no space, which Lorefile doesn't write, so `tokens.json` counted as damaged and no named token worked.
#[test]
fn a_customer_key_whose_space_is_cleared_is_revoked_and_the_others_go_on() {
    let f = acme("cleared");
    let t = Tokens::open(&f.0).unwrap();
    let helper = t.add("helper", &TokenSpec::read()).unwrap();
    let both = t.add("both", &TokenSpec::read().spaces(["customer-globex", "customer-northwind"])).unwrap();
    let globex = t.add("globex", &TokenSpec::customer("customer-globex")).unwrap();
    let northwind = t.add("northwind", &TokenSpec::customer("customer-northwind")).unwrap();
    fs::remove_dir_all(f.0.join("customer-globex")).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let (addr, cookie) = (server.addr(), owner_cookie(&server));
    let make = |more: Json| {
        let mut body = json!({ "name": "customer-globex", "by": "Dana" });
        for (k, v) in more.as_object().unwrap() {
            body[k] = v.clone();
        }
        on_page(addr, &cookie, "POST", "/s/customer-northwind/api/spaces", Some(body), &[])
    };
    let asked = make(json!({}));
    assert_eq!((asked.status, asked.json()["ask"].as_str()), (409, Some("listed")), "{}", asked.body);
    assert!(asked.json()["error"].as_str().unwrap().ends_with("Clearing them revokes the customer key globex, which reads customer-globex only."), "{}", asked.body);
    let made = make(json!({ "listed": "clear" }));
    assert_eq!(made.status, 200, "{}", made.body);
    assert_eq!((&made.json()["opened"]["cleared"]["keys_revoked"], &made.json()["opened"]["cleared"]["key_names"]), (&json!(1), &json!(["globex"])), "{}", made.body);
    // the key is gone, and so is its access to the new space; every other one works
    assert_eq!(mcp(addr, &globex, json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 401);
    for key in [&helper, &both, &northwind] {
        let r = mcp(addr, key, json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
        assert_eq!(r.status, 200, "{}", r.body);
    }
    assert_eq!(token_names(&f), ["helper", "both", "northwind"]);
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap_or_default();
    assert!(log.contains("revoked the customer key globex of customer-globex"), "{}", log);
    server.stop().unwrap();
    // a folder an older Lorefile left with such a key: it reads nothing, and turns nobody else off
    let at = f.0.join(".lorefile/tokens.json");
    let mut file: Json = serde_json::from_str(&fs::read_to_string(&at).unwrap()).unwrap();
    for t in file["tokens"].as_array_mut().unwrap().iter_mut().filter(|t| t["name"] == "northwind") {
        t["spaces"] = json!([]);
    }
    fs::write(&at, file.to_string()).unwrap();
    let server = start(&f);
    assert_eq!(mcp(server.addr(), &northwind, json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 401);
    assert_eq!(mcp(server.addr(), &helper, json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 200);
    server.stop().unwrap();
    // a key with more than Lorefile gives one still turns them all off: somebody changed the file
    for t in file["tokens"].as_array_mut().unwrap().iter_mut().filter(|t| t["name"] == "northwind") {
        t["private"] = json!(true);
    }
    fs::write(&at, file.to_string()).unwrap();
    let server = start(&f);
    assert_eq!(mcp(server.addr(), &helper, json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).status, 401);
}

/// A server with no login (`--no-auth`), where everybody who reaches it is the owner, makes no key over HTTP (the 0.4.30
/// security review): neither a key-making key nor the owner's customer key, which would go on working once the server
/// has a login. A revoke still works, and so does a key-making key's own `POST /api/keys`.
#[test]
fn a_server_with_no_login_makes_no_key_over_http() {
    let f = acme("no-auth");
    let lib = Tokens::open(&f.0).unwrap();
    let kept = lib.add("kept-maker", &TokenSpec::makes_keys()).unwrap();
    lib.add("old-maker", &TokenSpec::makes_keys()).unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _child = Child(
        std::process::Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .args(["serve", "--dir", f.0.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--no-auth"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let addr: SocketAddr = format!("127.0.0.1:{}", port).parse().unwrap();
    // up when it answers in HTTP: a socket that only connected (even to itself) is not the server
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let up = || {
        let Ok(mut s) = TcpStream::connect(addr) else { return false };
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.write_all(format!("GET /api/auth HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\n\r\n", port).as_bytes());
        let mut b = String::new();
        let _ = s.read_to_string(&mut b);
        b.starts_with("HTTP/1.")
    };
    while !up() {
        assert!(std::time::Instant::now() < deadline, "the server never answered");
        std::thread::sleep(Duration::from_millis(100));
    }
    let page = [("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana"), ("Content-Type", "application/json")];
    let r = http(addr, "POST", "/api/keys/makers", &page, &json!({ "name": "open" }).to_string());
    assert_eq!(r.status, 409, "{}", r.body);
    assert!(r.json()["error"].as_str().unwrap().contains("--no-auth"), "{}", r.body);
    let r = http(addr, "POST", "/api/keys", &page, &json!({ "name": "g", "space": "customer-globex" }).to_string());
    assert_eq!(r.status, 409, "{}", r.body);
    // a revoke is safe anywhere
    let r = http(addr, "POST", "/api/keys/makers/old-maker/revoke", &page, "{}");
    assert_eq!(r.status, 200, "{}", r.body);
    // a key-making key made where there was a login still makes customer keys
    let r = with(addr, &kept, "POST", "/api/keys", Some(json!({ "name": "globex", "space": "customer-globex" })));
    assert_eq!(r.status, 200, "{}", r.body);
    let names = token_names(&f);
    assert!(!names.contains(&"open".to_string()) && !names.contains(&"g".to_string()) && !names.contains(&"old-maker".to_string()) && names.contains(&"globex".to_string()), "{:?}", names);
}

/// The 0.4.30 security review, N4: a key-making key lists the customer keys of its spaces, but is told who made only the
/// ones it made itself. Another key-making key's name, and the name the owner typed on the page, read "someone else" to
/// it. The owner still reads every name.
#[test]
fn a_key_making_key_never_learns_who_made_another_s_keys() {
    let f = acme("made-by");
    let server = start(&f);
    let addr = server.addr();
    let cookie = owner_cookie(&server);
    let first = maker(&f);
    make_globex(addr, &first);
    let by_owner = on_page(addr, &cookie, "POST", "/api/keys", Some(json!({ "name": "northwind", "space": "customer-northwind" })), &[]);
    assert_eq!(by_owner.status, 200, "{}", by_owner.body);
    let second = on_page(addr, &cookie, "POST", "/api/keys/makers", Some(json!({ "name": "partner-maker" })), &[]);
    assert_eq!(second.status, 200, "{}", second.body);
    let second = second.json()["key"].as_str().unwrap().to_string();
    assert_eq!(with(addr, &second, "POST", "/api/keys", Some(json!({ "name": "globex-two", "space": "customer-globex" }))).status, 200);
    let made_by = |r: &Resp| -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = r.json()["keys"].as_array().unwrap().iter().map(|k| (k["name"].as_str().unwrap().to_string(), k["made_by"].as_str().unwrap_or("").to_string())).collect();
        v.sort();
        v
    };
    let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> { v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() };
    // each key-making key: its own keys by its name, the others' by nobody's
    let theirs = with(addr, &second, "GET", "/api/keys", None);
    assert_eq!(made_by(&theirs), pairs(&[("globex", "someone else"), ("globex-two", "partner-maker"), ("northwind", "someone else")]), "{}", theirs.body);
    assert!(!theirs.body.contains("acme-onboarding") && !theirs.body.contains("Dana"), "{}", theirs.body);
    let mine = with(addr, &first, "GET", "/api/keys", None);
    assert_eq!(made_by(&mine), pairs(&[("globex", "acme-onboarding"), ("globex-two", "someone else"), ("northwind", "someone else")]), "{}", mine.body);
    assert!(!mine.body.contains("partner-maker") && !mine.body.contains("Dana"), "{}", mine.body);
    // and what one key sees, asked by name
    let one = with(addr, &second, "GET", "/api/keys/globex", None);
    assert_eq!(one.status, 200, "{}", one.body);
    assert_eq!(one.json()["made_by"], "someone else", "{}", one.body);
    assert!(!one.body.contains("acme-onboarding") && one.body.contains("(made by someone else)"), "{}", one.body);
    assert_eq!(with(addr, &second, "GET", "/api/keys/globex-two", None).json()["made_by"], "partner-maker");
    // the owner reads every name
    let owners = on_page(addr, &cookie, "GET", "/api/keys", None, &[]);
    assert_eq!(made_by(&owners), pairs(&[("globex", "acme-onboarding"), ("globex-two", "partner-maker"), ("northwind", "Dana")]), "{}", owners.body);
}

/// The 0.4.30 ontology review: a customer key never writes and never opens the page, so it is never told to save
/// something (`can_answer`'s missing pieces), nor what a person does in Settings (the History line, `releases` with no
/// history, a read at a release). A named token that reads is still told all of it.
#[test]
fn a_customer_key_is_never_told_to_save_or_to_open_settings() {
    let f = acme("no-writes");
    let server = start(&f);
    let addr = server.addr();
    let maker = maker(&f);
    let made = with(addr, &maker, "POST", "/api/keys", Some(json!({ "name": "globex", "space": "customer-globex", "tools": TEN })));
    assert_eq!(made.status, 200, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_string();
    let ai = Tokens::open(&f.0).unwrap().add("nightly", &TokenSpec::read()).unwrap();
    let text = |r: Resp| -> String {
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["result"]["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str().map(str::to_string)).collect::<Vec<_>>().join("\n")
    };
    let here = json!({ "space": "customer-globex" });
    let question = json!({ "question": "How much did Initech spend, and how many shipments went out?", "space": "customer-globex" });
    let at_release = json!({ "name": "Order", "release": "december", "space": "customer-globex" });
    // a named token is told all of it: that is what the customer key's answers leave out
    let ai_summary = text(call(addr, &ai, "summary", here.clone()));
    assert!(ai_summary.contains("History: off, no repository yet (a person can start it in the web page, Settings)."), "{}", ai_summary);
    let ai_releases = text(call(addr, &ai, "releases", here.clone()));
    assert!(ai_releases.contains("Start history first (Settings › History)"), "{}", ai_releases);
    let ai_answer = text(call(addr, &ai, "can_answer", question.clone()));
    assert!(ai_answer.contains("add_term") || ai_answer.contains("add_metric") || ai_answer.contains("set_source"), "{}", ai_answer);
    // the customer key is told the same answers without them
    let summary = text(call(addr, &key, "summary", json!({})));
    assert!(summary.contains("History: off, no repository yet.") && !summary.contains("web page") && !summary.contains("Settings"), "{}", summary);
    let releases = text(call(addr, &key, "releases", json!({})));
    assert!(releases.contains("This space has no history of its own, so it has no releases.") && !releases.contains("Settings"), "{}", releases);
    let release = text(call(addr, &key, "describe", at_release));
    assert!(release.contains("so it has no releases") && !release.contains("Settings"), "{}", release);
    let answer = text(call(addr, &key, "can_answer", json!({ "question": question["question"] })));
    for told in ["add_term", "add_metric", "set_source", "save it", "save a metric", "Needs you"] {
        assert!(!answer.contains(told), "{}: {}", told, answer);
    }
    assert!(!answer.to_lowercase().contains("lorefile"), "{}", answer);
}

/// 0.4.31 (W195): a space of the agency's own side where an AI made one customer's tables into kinds of shared
/// entities, each on a table of its own. An AI that may suggest is told to ask the user whether that customer will read
/// its own definitions; once the workspace shows that its customers do (a key-making key, a customer key, or the space
/// marked internal), it is told to suggest a space per customer, never kinds in one space.
#[test]
fn kinds_named_after_one_customer_ask_until_the_workspace_shows_customers_read_their_own() {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-customer-keys-kinds-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    let f = Folder(top.clone());
    put(&top, "agency-ops/ontology.yaml", "name: agency-ops\nformat: 5\ndescription: The agency's own side, and the tables its customers send.\n");
    put(&top, "agency-ops/sources/globex_wh.yaml", "connection: globex_wh\nkind: bigquery\ndataset: globex_marketing\ndescription: The warehouse Globex shares with the agency.\n");
    for (name, fields) in [("Retainer", "monthly_fee: number"), ("Invoice", "amount: number"), ("Engagement", "started_on: date")] {
        put(&top, &format!("agency-ops/types/{}.yaml", name.to_lowercase()), &format!("entity: {}\ndescription: One {} of the agency.\nproperties: {{ id: {{ type: string, key: true }}, {} }}\n", name, name.to_lowercase(), fields));
    }
    put(&top, "agency-ops/types/daily_spend.yaml", "entity: DailySpend\ndescription: Spend per day, place and campaign, as every customer's tables give it.\nproperties: { date: { type: date, key: true }, location: { type: string, key: true }, campaign_id: { type: string, key: true }, spend: number }\n");
    for table in ["meta_state", "meta_national", "google_state", "google_dma", "tiktok_total"] {
        let rest: String = table.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect();
        put(&top, &format!("agency-ops/types/globex_spend_{}.yaml", table), &format!("entity: GlobexSpend{}\ndescription: Globex's spend from its {} table, as Globex's warehouse exports it.\nextends: DailySpend\nsource: {{ connection: globex_wh, table: globex_marketing.spend_{} }}\n", rest, table, table));
    }
    let server = start(&f);
    let addr = server.addr();
    let summary = || -> String {
        let r = call(addr, AGENT, "summary", json!({ "space": "agency-ops" }));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["result"]["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str().map(str::to_string)).collect::<Vec<_>>().join("\n")
    };
    const EITHER: &str = "Suggest a layout to the user (a space per customer on a shared base when each reads its own, or kinds of one entity in one space when the business reads them side by side);";
    const OWN: &str = "This workspace shows that its customers read their own definitions (a customer key or a key-making key, or this space marked internal so no key reads it): suggest to the user a space per customer on a shared base rather than kinds in one space, unless they say only the business reads them;";
    // nothing says who reads them: the AI asks the user
    let said = summary();
    assert!(said.contains("A layout of spaces to suggest (W195): 5 entities start with `Globex`") && said.contains("Each is a kind of `DailySpend`, reading a table of its own") && said.contains("If Globex will read its own definitions (a customer key)") && said.contains("Ask the user which."), "{}", said);
    assert!(said.contains(EITHER) && !said.contains(OWN), "{}", said);
    // and who reads the space, so the AI reasons from what the workspace is (L2)
    assert!(said.contains("Who reads this space: it is this workspace's only space, not marked internal; no customer key reads it."), "{}", said);
    // a token kept to some spaces is not told who reads them: that is the owner's (0.4.31 reviews)
    let tokens = Tokens::open(&top).unwrap();
    let kept = tokens.add("kept", &TokenSpec::propose().spaces(["agency-ops"])).unwrap();
    let theirs = call(addr, &kept, "summary", json!({ "space": "agency-ops" }));
    assert_eq!(theirs.status, 200, "{}", theirs.body);
    assert!(!theirs.body.contains("Who reads this space"), "{}", theirs.body);
    // a key-making key in the workspace: customers read their own
    let maker = tokens.add("onboarding", &TokenSpec::makes_keys()).unwrap();
    let said = summary();
    assert!(said.contains(OWN) && !said.contains(EITHER), "{}", said);
    assert!(said.contains("no customer key reads it, and a key-making key may make more."), "{}", said);
    // a key for this space is never refused, and its preview says what it would read beside the customer's (L5)
    let pv = with(addr, &maker, "POST", "/api/keys/preview", Some(json!({ "space": "agency-ops" })));
    assert_eq!(pv.status, 200, "{}", pv.body);
    let notes: Vec<String> = pv.json()["warnings"].as_array().unwrap().iter().filter_map(|w| w["says"].as_str().map(str::to_string)).collect();
    assert!(notes.iter().any(|n| n.starts_with("agency-ops is this workspace's only space: a customer key for it reads everything in it")), "{:?}", notes);
    assert!(notes.iter().any(|n| n.starts_with("agency-ops holds definitions named after Globex beside the rest of the space (W195)")), "{:?}", notes);
    assert!(pv.json()["lines"].as_array().unwrap().iter().any(|l| l.as_str().unwrap_or("").contains("Note         agency-ops holds definitions named after Globex")), "{}", pv.body);
    // one kept to other spaces says nothing of this one
    tokens.revoke("onboarding").unwrap();
    put(&top, "client-initech/ontology.yaml", "name: client-initech\nformat: 5\n");
    tokens.add("initech-onboarding", &TokenSpec::makes_keys().spaces(["client-initech"])).unwrap();
    let said = summary();
    assert!(said.contains(EITHER) && !said.contains(OWN), "{}", said);
    // the space marked internal: no key reads it, so its customer's tables need a space of their own
    Workspace::open(&top).unwrap().set_internal("agency-ops", true, "Dana").unwrap();
    let said = summary();
    assert!(said.contains(OWN) && !said.contains(EITHER), "{}", said);
}

/// 0.4.32: the space switcher's "internal" tag, for whoever owns every space as the owner does: the workspace's owner on
/// its login, and an app's caller the app gives every space as Owner (how the hosted app passes its workspace's owner);
/// never one with less.
#[test]
fn internal_shows_to_whoever_owns_every_space() {
    let f = acme("internal-tag");
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).identify(|req| {
        let c = req.header("Cookie")?;
        let (name, access) = if c.contains("app_session=owner") {
            ("Maya", Access::every(Role::Owner))
        } else if c.contains("app_session=editor") {
            ("Lee", Access::every(Role::Editor))
        } else if c.contains("app_session=viewer") {
            // a viewer the app signs in at Read, with no access of its own (reviews of 0.4.32)
            return Some(HostCaller::new(Verified::new("Vee", "app-sign-in").ok()?, TokenLevel::Read));
        } else {
            return None;
        };
        Some(HostCaller::new(Verified::new(name, "app-sign-in").ok()?, TokenLevel::Direct).access(access))
    });
    let server = Server::start(&f.0, &options).unwrap();
    let addr = server.addr();
    let internal_of = |cookie: &str| -> Option<bool> {
        let r = http(addr, "GET", "/api/spaces", &[("Cookie", cookie)], "");
        r.json()["spaces"].as_array().unwrap_or(&Vec::new()).iter().find(|s| s["id"] == "acme").map(|s| s["internal"] == true)
    };
    assert_eq!(internal_of("app_session=owner"), Some(true), "the app's workspace owner");
    assert_eq!(internal_of("app_session=editor"), Some(false), "an Editor of every space");
    assert_eq!(internal_of("app_session=viewer"), Some(false), "a viewer at Read, whom the app passes no access");
    assert_eq!(internal_of(&owner_cookie(&server)), Some(true), "the owner on the login");
}
