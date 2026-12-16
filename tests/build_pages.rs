//! The Build pages of 0.4.21 (specs/2026-12-16-build-pages-layout.md): every Build page in one frame (a list,
//! the picked item with only the tabs that have something behind them, and Notes), every item with an address,
//! People as step 8, and a server that says whether it reads rows with SQL. The space is made up: Acme, with
//! Priya Shah and Sam Lee as owners.
#![cfg(feature = "serve")]

use lorefile::{ServeOptions, Server};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PAGE: &str = include_str!("../src/ui/index.html");
const LOGIN: &str = "build-pages-login-0123456789abcdefghijklmn";
const AGENT: &str = "build-pages-agent-0123456789abcdefghijklmn";

struct Acme(PathBuf);
impl Drop for Acme {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Acme: two sources, two entities and a link, a metric and a function, a word, a guardrail and an action.
fn acme() -> Acme {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-build-pages-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    let w = |rel: &str, text: &str| {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    w("ontology.yaml", "name: acme\nformat: 5\n");
    w("sources/acme_bigquery.yaml", "connection: acme_bigquery\nkind: bigquery\ndescription: Daily spend and revenue for Acme.\nowner: Priya Shah\n");
    w("sources/acme_files.yaml", "connection: acme_files\nkind: csv\npath: data\ndescription: Exports people give us.\n");
    w("data/customers.csv", "customer_id,name\nc1,Globex\n");
    w("types/customer.yaml", "entity: Customer\ndescription: A business that buys from Acme.\nowner: Priya Shah\nproperties:\n  customer_id: { type: string, key: true, description: Its id. }\n  name: { type: string, description: What it is called. }\nsource: { connection: acme_files, table: customers, key: customer_id }\n");
    w("types/order.yaml", "entity: Order\ndescription: One order.\nowner: Sam Lee\nproperties:\n  order_id: { type: string, key: true, description: Its number. }\n  status: { type: string, description: Where it is. }\nrelationships:\n  placed_by: { to: Customer, cardinality: many-to-one, description: An order is placed by one customer. }\n");
    w("logic/measurement.yaml", "metrics:\n  - metric: weekly_spend\n    description: Spend per week.\n    owner: Priya Shah\n    source: { connection: acme_bigquery, table: spend, measure: sum(amount) }\nfunctions:\n  - function: forecast_spend\n    description: Projects spend.\n    inputs: { weeks: integer }\n    outputs: { forecast: json }\n    runs: { kind: manual }\n");
    w("glossary.yaml", "terms:\n  - term: POC\n    means: Customer\n    description: What sales call a customer they are talking to.\n");
    w("constraints/orders.yaml", "constraints:\n  - id: ORD-001\n    name: Only open orders can be cancelled\n    applies_to: Order\n    rule: status == \"open\"\n    severity: block\n    owner: Sam Lee\n");
    w("actions/cancel_order.yaml", "action: cancel_order\ndescription: Cancel an open order.\ninputs:\n  order: Order\nrequires_approval_from: Sam Lee\n");
    Acme(dir)
}

fn options() -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT)
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).to_string();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut r) = (String::new(), rest);
        while let Some((n, after)) = r.split_once("\r\n") {
            let n = usize::from_str_radix(n.trim(), 16).unwrap_or(0);
            if n == 0 || after.len() < n {
                break;
            }
            out.push_str(&after[..n]);
            r = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
        }
        out
    } else {
        rest.to_string()
    };
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), body)
}

/// A GET the page makes, signed in with the login token.
fn get(server: &Server, path: &str) -> Json {
    let auth = format!("Bearer {}", LOGIN);
    let (code, body) = http(server.addr(), "GET", path, &[("Authorization", &auth), ("X-Lorefile", "page")], "");
    assert_eq!(code, 200, "{}: {}", path, body);
    serde_json::from_str(&body).unwrap_or_else(|_| panic!("{}: {}", path, body))
}

/// One MCP request on the agent token.
fn mcp(server: &Server, method: &str, params: Json) -> Json {
    let auth = format!("Bearer {}", AGENT);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let (_, text) = http(server.addr(), "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &body);
    let line = text.lines().find_map(|l| l.strip_prefix("data: ")).map(str::to_string).unwrap_or(text);
    serde_json::from_str(&line).unwrap_or_else(|_| panic!("{}", line))
}

/// A function of the page, from its first line to the next one that starts a function at the left margin.
fn function(name: &str) -> &'static str {
    let a = PAGE.find(&format!("function {}(", name)).unwrap_or_else(|| panic!("no function {}", name));
    let a = PAGE[..a].rfind('\n').map(|i| i + 1).unwrap_or(a);
    let rest = &PAGE[a + 1..];
    let b = ["\nfunction ", "\nasync function ", "\nconst ", "\n// "].iter().filter_map(|m| rest.find(m)).min().unwrap_or(rest.len());
    &PAGE[a..a + 1 + b]
}

/// Every Build page draws in one frame (decision 1: only tabs with something behind them): its list, the picked
/// item's head and tabs, and Notes with what to look at in the step. The tabs are the spec's table, row by row.
#[test]
fn every_build_page_draws_in_one_frame_with_only_its_own_tabs() {
    let pages: [(&str, &[&str]); 9] = [
        ("renderSources", &["['about', 'About']", "['feeds', `Feeds", "['files', 'Files']", "['yaml', 'YAML']"]),
        ("renderThings", &["['about', 'About']", "['fields', 'Fields']", "['links', 'Links']", "['data', 'Data']", "['graph', 'Graph']", "['yaml', 'YAML']"]),
        ("renderLinks", &["['about', 'About']", "['used', `Used by", "['yaml', 'YAML']"]),
        ("logicMetric", &["['about', 'About']", "['counted', 'How it is counted']", "['yaml', 'YAML']"]),
        ("logicFunction", &["['about', 'About']", "['io', 'In and out']", "['yaml', 'YAML']"]),
        ("renderWords", &["['about', 'About']", "['yaml', 'YAML']"]),
        ("renderRules", &["['about', 'About']", "['checked', `Checked by", "['decisions', `Decisions", "['yaml', 'YAML']"]),
        ("renderActions", &["['about', 'About']", "['checks', `Checks", "['try', 'Try it']", "['yaml', 'YAML']"]),
        ("drawPeople", &["['about', 'About']", "['answers', `Answers for"]),
    ];
    for (f, tabs) in pages {
        let code = function(f);
        assert!(code.contains("framePage({"), "{} draws in the frame", f);
        for t in tabs {
            assert!(code.contains(t), "{} has the tab {}", f, t);
        }
        // the list column beside it, and Notes with the step's own look-at
        assert!(code.contains("list") && (code.contains("stepLooks(") || f == "logicMetric" || f == "logicFunction"), "{}: a list and the step's look-at", f);
    }
    // a tab that would be empty is not drawn: each optional one is drawn only when something is behind it
    let src = function("renderSources");
    assert!(src.contains("feeds ? ['feeds'") && src.contains("s.file_store ? ['files'"), "{}", src);
    assert!(function("renderLinks").contains("cons.length + acts.length ? ['used'"));
    assert!(function("renderRules").contains("decided.length ? ['decisions'"));
    // the frame itself: the list column, the head, the tab strip, its panel and Notes, and the phone's fold
    let frame = function("framePage");
    for part in ["listCol(o.list", "role=\"tablist\"", "id=\"tab-panel\"", "asidePanel(o.notes)", "notes-fold", "phoneBack("] {
        assert!(frame.contains(part), "the frame has {}", part);
    }
    // Entities keeps its own tab switch (no change a person can see) and its ids
    let things = function("renderThings");
    assert!(things.contains("onTab: (k) => `switchTab('${k}')`") && things.contains("tabsId: 'ent-tabs'"));
    // adding one opens in the middle, beside the list: Add a link, New source, New metric, New function
    assert!(function("renderLinks").contains("await addLinkHtml()") && !PAGE.contains("ui.lfOpen"));
    for f in ["renderSources", "renderLinks", "renderLogic"] {
        assert!(function(f).contains("frameOther(list") && function(f).contains("editorHtml()"), "{} draws the editor beside its list", f);
    }
    // the head's ⋯ (item 4): the rare actions in one menu, on every Build page
    assert!(PAGE.contains("const pageHead = (o) => {") && PAGE.contains("tools = (o.tools || '') + headMenu(o.menu)"));
    assert!(things.contains("['Add a more specific type…', `newTypeForm(${jq(d.name)})`]") && things.contains("['Open the YAML file', \"switchTab('yaml')\"]"));
    assert!(!PAGE.contains("Make a kind of ${") && PAGE.contains("A more specific type of ${esc(n.extends)}"));
    // the reading words stay: "a kind of ContractTerm" in the crumb, "A kind of" in Notes (decision 10)
    assert!(things.contains("· a kind of <button") && PAGE.contains("row('A kind of',"));
}

/// Every item has an address (`#sources/x`, `#links/From.name`, `#logic/fn:x`, `#words/x`): a search hit opens
/// the item itself, and a deep link loads the page of the list it sits on (`at=`). The scroll-to list is gone.
#[test]
fn every_item_has_an_address_and_the_scroll_to_list_is_gone() {
    let hit = function("openHit");
    for (kind, goes) in [("function", "go('logic', FN + name)"), ("relationship", "go('links', name)"), ("source", "go('sources', name)"), ("term", "go('words', name)")] {
        assert!(hit.contains(&format!("kind === '{}') {}", kind, goes)), "{} → {}: {}", kind, goes, hit);
    }
    for gone in ["SEEK", "seekKey", "foundShow", "lstOpenAt", "ui.found"] {
        assert!(!PAGE.contains(gone), "{} is gone", gone);
    }
    for f in ["renderSources", "renderLinks", "renderLogic", "renderWords"] {
        assert!(function(f).contains("lstOpenNear("), "{} opens its list near the item", f);
    }
    assert!(function("lstOpenNear").contains("'&count=1&at='"));
    // the list column never holds more than 300 rows
    for f in ["renderSources", "renderLinks", "renderLogic", "renderWords", "renderThings", "renderActions", "renderRules"] {
        let code = function(f);
        for (i, _) in code.match_indices("lstOpen") {
            let call = &code[i..code[i..].find(';').map(|j| i + j).unwrap_or(code.len())];
            assert!(call.contains(", 300") || !call.contains("listUrl"), "{}: {}", f, call);
        }
    }
    // the server: each kind found by name, and where it sits
    let a = acme();
    let server = Server::start(&a.0, &options()).unwrap();
    for (kind, name, key) in [("link", "Order.placed_by", "description"), ("source", "acme_bigquery", "connection"), ("function", "forecast_spend", "function"), ("word", "POC", "term"), ("metric", "weekly_spend", "metric")] {
        let one = get(&server, &format!("/api/list?kind={}&name={}&detail=1", kind, name));
        assert_eq!(one["rows"].as_array().map(|r| r.len()), Some(1), "{} {}: {}", kind, name, one);
        assert!(one["rows"][0].get(key).is_some(), "{}: {}", kind, one);
        let at = get(&server, &format!("/api/list?kind={}&count=1&at={}", kind, name));
        assert!(at["at"].as_u64().is_some(), "{} {} is found with at=: {}", kind, name, at);
    }
    // Sources grouped by kind of place: every data place before every file place
    let places = get(&server, "/api/list?kind=source&sort=place");
    assert_eq!(places["rows"].as_array().unwrap().len(), 2);
    server.stop().unwrap();
}

/// People is Build step 8 (decision 5): last in the sidebar, "step N of 8" on every page, its count worked out in
/// Rust with the other seven, and the summary card's eight rows.
#[test]
fn people_is_build_step_8_everywhere() {
    let nav = function("renderNav");
    let build = &nav[nav.find("const build = [").unwrap()..nav.find("const use = [").unwrap()];
    assert!(build.trim_end().ends_with("['people', 'People', 'people', 'who is named in your data', 0]\n  ];") || build.contains("['people', 'People', 'people', 'who is named in your data', 0]\n  ];"), "{}", build);
    let use_ = &nav[nav.find("const use = [").unwrap()..];
    assert!(!use_[..use_.find('\n').unwrap()].contains("'people'"), "People left Use");
    assert!(PAGE.contains("crumb('Build', `step ${n} of 8`)") && !PAGE.contains("of 7`"));
    assert!(function("drawPeople").contains("stepHead(8, 'People'"));
    let a = acme();
    let server = Server::start(&a.0, &options()).unwrap();
    let summary = get(&server, "/api/summary");
    let steps: Vec<&str> = summary["build"].as_array().unwrap().iter().map(|s| s["step"].as_str().unwrap()).collect();
    assert_eq!(steps, ["Sources", "Entities", "Links", "Logic", "Words", "Guardrails", "Actions", "People"]);
    assert_eq!(summary["build"][7]["n"], 8);
    // the MCP summary's glance line names People too, so its card draws eight rows
    let said = mcp(&server, "tools/call", json!({ "name": "summary", "arguments": {} }));
    let text = said["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    assert!(text.contains("People"), "{}", text);
    // People's page has what the list said it would: people, a person's answers, the last line to who can sign in
    let people = get(&server, "/api/people");
    let priya = people["people"].as_array().unwrap().iter().find(|p| p["name"] == "Priya Shah").unwrap_or_else(|| panic!("{}", people));
    assert!(priya["owns_count"].as_u64().unwrap() >= 2, "{}", priya);
    assert!(function("drawPeople").contains("People are names in your data: no seat, no access."));
    server.stop().unwrap();
}

/// A server says whether it reads rows with SQL (`can.sql`, the `duckdb` feature, decision 11). Without it the
/// page draws no Data & SQL and the AI is never offered `query`; called anyway, it says what to do instead.
#[test]
fn the_server_says_whether_it_reads_rows_with_sql() {
    let a = acme();
    let server = Server::start(&a.0, &options()).unwrap();
    let summary = get(&server, "/api/summary");
    assert_eq!(summary["can"]["sql"], json!(cfg!(feature = "duckdb")), "{}", summary["can"]);
    let tools = mcp(&server, "tools/list", json!({}));
    let names: Vec<String> = tools["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect();
    let init = mcp(&server, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
    let words = init["result"]["instructions"].as_str().unwrap_or_default().to_string();
    if cfg!(feature = "duckdb") {
        assert!(names.iter().any(|n| n == "query") && names.iter().any(|n| n == "tables"), "{:?}", names);
        assert!(words.contains("`query`"), "{}", words);
    } else {
        assert!(!names.iter().any(|n| n == "query" || n == "tables"), "{:?}", names);
        assert!(!words.contains("`query`"), "{}", words);
        let called = mcp(&server, "tools/call", json!({ "name": "query", "arguments": { "sql": "select 1" } }));
        let text = called["result"]["content"][0]["text"].as_str().unwrap_or_default();
        assert_eq!(text, "This server has no SQL. Call `where_is` for how to read these rows with your own login.");
        assert!(!text.contains("binary"));
    }
    // readable here is the server's word for this build, never the page's guess from the kind
    let customer = get(&server, "/api/list?kind=entity&name=Customer");
    assert_eq!(customer["rows"][0]["source_reach"], "readable");
    assert!(!PAGE.contains("['csv', 'parquet', 'duckdb'].includes"), "the page no longer guesses what is readable");
    server.stop().unwrap();
    // the page's switch: no Data & SQL row, no jump to it, no button to it, and one plain line on #data
    let nav = function("renderNav");
    assert!(nav.contains("(k === 'data' && !SQL_BUILD())"), "{}", nav);
    assert!(PAGE.contains("if (k === 'data' && !SQL_BUILD()) return;"));
    for f in ["recordsHtml", "readsHtml", "srcDetail"] {
        assert!(function(f).contains("SQL_ON()"), "{} draws its button only with SQL", f);
    }
    assert!(function("renderData").contains("This server reads no rows with SQL. Your AI reads them with its own login."));
    assert!(!PAGE.contains("SQL is unavailable in this build") || function("renderData").find("!SQL_ON()").unwrap() < function("renderData").find("SQL is unavailable").unwrap());
}

/// Plain names on My branch (item 6): the git name of a branch only behind ⓘ, and "Which person is this?" for a
/// sign-in People can't tie to a person.
#[test]
fn the_page_says_branches_in_words_and_asks_which_person() {
    let publish = function("drawPublish");
    assert!(publish.contains("r.branch_words") && publish.contains("In git: <span class=\"mono\">${esc(r.branch)}</span>"), "{}", publish);
    assert!(!publish.contains("<span class=\"hint mono\">${esc(r.branch || '')} →"));
    assert!(publish.contains("x.who_unsure ?") && publish.contains("Which person is this?"));
    assert!(function("whichPerson").contains("go('people', signin)"));
    let draft = function("renderDraft");
    assert!(!draft.contains("on ${d.branch}"), "{}", draft);
    assert!(!function("draftDo").contains("on ${d.branch}"));
}
