//! Sources and entity data (screen-gaps batch 3), end to end with the real binary: a source says
//! what it holds (table → entity · key · grade, tool → entity), how many of those bindings a person
//! reviewed, whether its files loaded, its owner, authority, sensitivity and retention, and its
//! settings by name, never by value; the same through `/api/describe`, the Sources list and MCP
//! `describe`; `where_is` gives the column of each field and the agent's recipe in the words the
//! page shows; an entity lists what uses it and the waiting proposals that touch it; "Query these
//! rows" only where rows are read here; and the four new fields through validate, propose_patch,
//! the sheets, Ossie and RDF. No secret value is ever shown.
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

#[path = "support/agent.rs"]
mod agent;

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-sources-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        let s = Space(dir);
        for (rel, text) in files {
            s.write(rel, text);
        }
        s
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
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

fn run(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn coded(dir: &Path, code: &str) -> Vec<String> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16, extra: &[&str]) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--no-examples", "--no-auth", "--host", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(dir)
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

/// One request: (status, body as text).
fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept-Encoding: identity\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\nX-Lorefile: page\r\nX-Lorefile-Me: Priya\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
    let mut b = raw.get(at + 4..).unwrap_or(&[]).to_vec();
    if head.contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (Vec::new(), &b[..]);
        while let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < nl + 2 + n {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
            rest = &rest[(nl + 2 + n + 2).min(rest.len())..];
        }
        b = out;
    }
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, String::from_utf8_lossy(&b).to_string())
}

fn get(port: u16, path: &str) -> Json {
    serde_json::from_str(&http(port, "GET", path, None).1).unwrap_or(Json::Null)
}

/// One MCP session over stdio (`--allow-edit` when asked): one reply per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    mcp_with(dir, if edit { &["--allow-edit"] } else { &[] }, calls)
}

fn mcp_with(dir: &Path, extra: &[&str], calls: &[(&str, Json)]) -> Vec<Json> {
    let args = [&["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"], extra].concat();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn text(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn parsed(reply: &Json) -> Json {
    serde_json::from_str(&text(reply)).unwrap_or_else(|_| panic!("not JSON: {}", text(reply)))
}

/// Two secrets someone wrote into a source file by mistake, and the setting values around them.
const PASSWORD: &str = "hunter2-Sup3rSecret";
const DSN_PASSWORD: &str = "s3cr3tpass";

/// A shop: a warehouse (postgres) holding orders and customers, with owner, authority,
/// sensitivity and retention, settings and two secrets; nightly files (csv) holding the sample
/// rows, products (whose file is missing) and an edge table; a CRM MCP server whose tool lists
/// leads and runs a function; a revenue metric over orders; an action on an order.
fn shop() -> Vec<(&'static str, String)> {
    vec![
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Sales\n    description: Orders and the people who place them.\n".into()),
        ("sources/wh.yaml", format!("connection: wh\nkind: postgres\ndescription: The warehouse. Agents query it with their own access.\nowner: Data platform team\nauthority: system_of_record\nsensitivity: personal\nretention: 7 years\naccount: ${{WH_ACCOUNT}}\ndatabase: SHOP_PROD\npassword: {}\ndsn: postgres://ops:{}@db.example/ops\npassword_env: WH_PASSWORD\nauth: env\n", PASSWORD, DSN_PASSWORD)),
        ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Nightly extracts, for trying a rule on.\n".into()),
        ("sources/crm.yaml", "connection: crm\nkind: mcp\nserver: crm-mcp\ndescription: The CRM's MCP server, in each agent's own settings.\n".into()),
        ("data/orders.csv", "order_id,cust,total\nO1,C1,10\nO2,C2,20\nO3,C1,5\n".into()),
        ("data/customers_sample.csv", "customer_id,name\nC1,Ann\nC2,Bo\n".into()),
        ("data/bought.csv", "order_id,sku\nO1,P1\n".into()),
        ("types/order.yaml", "entity: Order\narea: Sales\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  customer_id: { type: string, description: Who placed it. }\n  total: { type: number, description: The total. }\nrelationships:\n  bought: { to: Product, cardinality: many-to-many, description: What was in it. }\nsource: { connection: wh, table: orders, key: order_id, columns: { customer_id: cust } }\nsample: { connection: files, table: orders, key: order_id, columns: { customer_id: cust } }\n".into()),
        ("types/customer.yaml", "entity: Customer\narea: Sales\ndescription: A person who buys.\nproperties:\n  customer_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\nsource: { connection: wh, table: customers, key: customer_id }\nsample: { connection: files, table: customers_sample, key: customer_id }\n".into()),
        ("types/product.yaml", "entity: Product\narea: Sales\ndescription: Something we sell.\nproperties:\n  sku: { type: string, key: true, description: The SKU. }\nsource: { connection: files, table: products, key: sku }\n".into()),
        ("types/lead.yaml", "entity: Lead\narea: Sales\ndescription: Someone who might buy.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\nsource: { connection: crm, tool: list_leads, params: { status: open }, key: lead_id }\n".into()),
        ("relationships/bought.yaml", "relationship: bought_rows\nfrom: Order\nto: Product\ncardinality: many-to-many\ndescription: The order lines.\nsource: { connection: files, table: bought, from_key: order_id, to_key: sku }\n".into()),
        ("logic/sales.yaml", "metrics:\n  - metric: revenue\n    description: Money in from orders.\n    source: { connection: wh, table: orders, measure: sum(total) }\nfunctions:\n  - function: score_lead\n    description: Scores a lead.\n    inputs: { lead: Lead }\n    outputs: { score: number }\n    runs: { kind: mcp, server: crm-mcp, tool: score_lead }\n".into()),
        ("actions/close_order.yaml", "action: close_order\ndescription: Close an order.\ninputs: { order: Order }\n".into()),
    ]
}

fn shop_space(tag: &str) -> Space {
    let files = shop();
    let refs: Vec<(&str, &str)> = files.iter().map(|(f, t)| (*f, t.as_str())).collect();
    Space::new(tag, &refs)
}

fn never_secret(what: &str, s: &str) {
    assert!(!s.contains(PASSWORD) && !s.contains(DSN_PASSWORD), "{} shows a secret: {}", what, s);
}

#[test]
fn a_source_says_what_it_holds_how_much_is_reviewed_and_its_four_fields() {
    let sp = shop_space("holds");
    // a person accepts the customers binding and checks the orders one
    let (ok, _, err) = run(&["trust", "accept", "Customer", "--kind", "binding", "--by", "Priya", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let (ok, _, err) = run(&["trust", "accept", "Order", "--kind", "binding", "--by", "Priya", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let (ok, _, err) = run(&["trust", "check", "Order", "--kind", "binding", "--against", "files", "--note", "3 orders, as the export says", "--by", "Priya", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let _srv = serve(&sp.0, 7911, &[]);
    let d = get(7911, "/api/describe?name=wh");
    assert_eq!(d["kind"], "source");
    assert_eq!(d["source_kind"], "postgres");
    assert_eq!(d["reach"], "agent");
    assert_eq!((d["owner"].as_str(), d["authority"].as_str(), d["sensitivity"].as_str(), d["retention"].as_str()), (Some("Data platform team"), Some("system_of_record"), Some("personal"), Some("7 years")));
    assert_eq!(d["facts"], "Owner: Data platform team · System of record · Personal data · keeps 7 years");
    // table → entity · key · grade, by table
    let holds: Vec<(String, String, String, String)> = d["holds"].as_array().unwrap().iter().map(|h| (h["table"].as_str().unwrap_or("").into(), h["entity"].as_str().unwrap_or("").into(), h["key"].as_str().unwrap_or("").into(), h["grade"].as_str().unwrap_or("").into())).collect();
    assert_eq!(holds, vec![("customers".into(), "Customer".into(), "customer_id".into(), "accepted".into()), ("orders".into(), "Order".into(), "order_id".into(), "checked".into())]);
    assert_eq!(d["holds"][1]["sample"], "files.orders");
    assert_eq!(d["holds"][1]["columns_named_differently"], 1);
    assert_eq!((d["reviewed"]["bindings"].as_u64(), d["reviewed"]["reviewed"].as_u64()), (Some(2), Some(2)));
    assert!(d["reviewed"]["words"].as_str().unwrap().contains("All 2 bindings were reviewed by a person (1 checked against rows, 1 accepted)"), "{}", d["reviewed"]);
    // how an agent reads it: the first binding's recipe, in where_is's words
    assert_eq!(d["recipe"]["words"], "Query wh.customers (key customer_id) with your own postgres connector; the ontology only holds the binding.");
    assert_eq!(d["recipe"]["query"], "select * from customers where customer_id = :customer_id");
    // the settings by name, an environment variable's name where a value names one, never a value
    let keys: Vec<Json> = d["config_keys"].as_array().unwrap().clone();
    assert!(keys.contains(&json!({ "key": "account", "env": "WH_ACCOUNT" })) && keys.contains(&json!({ "key": "password_env", "env": "WH_PASSWORD" })) && keys.contains(&json!({ "key": "database" })), "{:?}", keys);
    assert!(!d.to_string().contains("SHOP_PROD"), "describe shows a setting's value: {}", d);
    never_secret("describe", &d.to_string());

    // the Sources list: the same, a page at a time, with the first holdings, the loaded files and a preview
    let l = get(7911, "/api/list?kind=source&limit=100");
    let wh = l["rows"].as_array().unwrap().iter().find(|r| r["connection"] == "wh").unwrap().clone();
    assert_eq!(wh["holds_count"], 2);
    assert_eq!(wh["reviewed"], d["reviewed"]);
    assert_eq!(wh["facts"], d["facts"]);
    assert_eq!(wh["preview"]["sample"], true);
    // the preview's query runs in DuckDB, so a build without the `duckdb` feature offers none (tests/README.md)
    if cfg!(feature = "duckdb") {
        assert_eq!(wh["preview"]["sql"], "select * from \"Customer\" limit 20");
    }
    assert_eq!(wh["preview"]["rows"], 2);
    never_secret("the Sources list", &l.to_string());
    // an MCP server: tool → entity, and the tools its functions call
    let crm = l["rows"].as_array().unwrap().iter().find(|r| r["connection"] == "crm").unwrap().clone();
    assert_eq!(crm["server"], "crm-mcp");
    let ch: Vec<Json> = crm["holds"].as_array().unwrap().clone();
    assert_eq!(ch[0]["tool"], "list_leads");
    assert_eq!(ch[0]["entity"], "Lead");
    assert_eq!(ch[0]["params"], json!({ "status": "open" }));
    assert_eq!(ch[1], json!({ "function": "score_lead", "role": "function", "tool": "score_lead" }));
    assert_eq!(crm["recipe"]["how"], "call");
    assert!(crm["recipe"]["words"].as_str().unwrap().starts_with("Call tool `list_leads` on the `crm-mcp` MCP server"), "{}", crm["recipe"]);

    // the MCP twin: describe gives the same holdings, review, fields and recipe, and `list` the facts
    let r = mcp(&sp.0, false, &[("describe", json!({ "name": "wh" })), ("describe", json!({ "name": "crm" })), ("list", json!({ "kind": "source" })), ("list", json!({ "kind": "source", "owner": "platform" }))]);
    let m = parsed(&r[0]);
    assert_eq!(m["holds"], d["holds"]);
    assert_eq!(m["reviewed"], d["reviewed"]);
    assert_eq!(m["recipe"], d["recipe"]);
    assert_eq!(m["config_keys"], d["config_keys"]);
    never_secret("MCP describe", &text(&r[0]));
    assert_eq!(parsed(&r[1])["holds"], json!(ch));
    assert!(text(&r[2]).contains("- wh (postgres): The warehouse. Agents query it with their own access. [Owner: Data platform team · System of record · Personal data · keeps 7 years]"), "{}", text(&r[2]));
    assert!(text(&r[3]).contains("- wh (postgres)") && !text(&r[3]).contains("- files"), "owner narrows sources: {}", text(&r[3]));
}

#[test]
fn whether_a_sources_files_loaded_comes_from_the_files() {
    let sp = shop_space("loaded");
    let _srv = serve(&sp.0, 7912, &[]);
    let l = get(7912, "/api/list?kind=source&limit=100");
    let files = l["rows"].as_array().unwrap().iter().find(|r| r["connection"] == "files").unwrap().clone();
    // orders, customers_sample and bought load; products does not
    let lo = &files["loaded"];
    assert_eq!((lo["tables"].as_u64(), lo["of"].as_u64(), lo["rows"].as_u64()), (Some(3), Some(4), Some(6)), "{}", lo);
    assert_eq!(lo["missing"][0]["table"], "products");
    assert_eq!(lo["missing"][0]["used_by"], json!(["Product"]));
    assert!(lo["missing"][0]["why"].as_str().unwrap().contains("not found: data/products.csv"), "{}", lo);
    assert_eq!(lo["words"], "3 of 4 tables loaded · 6 rows · ✗ 1 not found");
    // a source not read here says nothing about files
    let wh = l["rows"].as_array().unwrap().iter().find(|r| r["connection"] == "wh").unwrap().clone();
    assert!(wh.get("loaded").is_none() || wh["loaded"].is_null(), "{}", wh);
    // the same in describe, in /api/tables and in MCP `tables` and `describe`
    assert_eq!(get(7912, "/api/describe?name=files")["loaded"], *lo);
    let t = get(7912, "/api/tables");
    if t.get("error").is_none() {
        assert_eq!(t["sources_loaded"]["files"], *lo);
        assert!(t["sources_loaded"].get("wh").is_none());
    }
    let r = mcp(&sp.0, false, &[("describe", json!({ "name": "files" })), ("tables", json!({}))]);
    assert_eq!(parsed(&r[0])["loaded"], *lo);
    // a build without DuckDB offers no `tables` (0.4.21): it answers "This server has no SQL. …"
    if cfg!(feature = "duckdb") {
        assert_eq!(parsed(&r[1])["sources_loaded"]["files"], *lo);
    } else {
        assert!(text(&r[1]).starts_with("This server has no SQL"), "{}", text(&r[1]));
    }
    // all loaded: "N tables · M rows"
    sp.write("data/products.csv", "sku\nP1\nP2\n");
    let r = mcp(&sp.0, false, &[("describe", json!({ "name": "files" }))]);
    assert_eq!(parsed(&r[0])["loaded"]["words"], "4 tables · 8 rows");
}

#[test]
fn where_is_gives_each_fields_column_and_the_agents_recipe_in_the_pages_words() {
    let sp = shop_space("where");
    let r = mcp(&sp.0, false, &[("where_is", json!({ "type": "Order" })), ("where_is", json!({ "type": "Lead" })), ("where_is", json!({ "type": "Product" }))]);
    let w = parsed(&r[0]);
    assert_eq!(w["field_columns"], json!({ "order_id": "wh.orders.order_id", "customer_id": "wh.orders.cust", "total": "wh.orders.total" }));
    assert_eq!(w["sample"]["field_columns"]["customer_id"], "files.orders.cust");
    assert_eq!(w["recipe"]["how"], "query");
    assert_eq!(w["recipe"]["words"], "Query wh.orders (key order_id) with your own postgres connector; the ontology only holds the binding.");
    // the sample's rows open in Data & SQL by their view, quoted
    if w["sample"]["recipe"].get("sql").is_some() {
        assert_eq!(w["sample"]["recipe"]["sql"], "select * from \"Order\" limit 20");
    }
    // a settings value an agent needs is there; one that could be a secret is not
    let l = parsed(&r[1]);
    assert_eq!(l["field_columns"]["lead_id"], "list_leads → lead_id");
    assert_eq!(l["recipe"]["how"], "call");
    assert_eq!(l["recipe"]["words"], l["hint"]);
    let p = parsed(&r[2]);
    assert_eq!(p["recipe"]["how"], "read_here");
    // the API answers the page's Data tab the same
    let _srv = serve(&sp.0, 7913, &[]);
    let a = get(7913, "/api/where?name=Order");
    assert_eq!(a["field_columns"], w["field_columns"]);
    assert_eq!(a["recipe"], w["recipe"]);
    let c = get(7913, "/api/where?name=Customer");
    assert_eq!(c["config"]["database"], "SHOP_PROD", "an agent gets what its query needs: {}", c);
    assert!(c["config"]["password"].as_str().unwrap().starts_with("(not shown"), "{}", c);
    assert!(c["config"]["dsn"].as_str().unwrap().starts_with("(not shown"), "{}", c);
    never_secret("where_is", &c.to_string());
}

#[test]
fn no_secret_value_is_ever_shown_and_validate_says_where_one_is() {
    let sp = shop_space("secrets");
    let w130 = coded(&sp.0, "W130");
    assert_eq!(w130.len(), 2, "{:?}", w130);
    assert!(w130.iter().any(|m| m.contains("`password` names a password")) && w130.iter().any(|m| m.contains("`dsn`")), "{:?}", w130);
    for m in &w130 {
        never_secret("W130", m);
    }
    let _srv = serve(&sp.0, 7914, &[]);
    // `/api/tables` needs the `duckdb` feature (tests/README.md)
    for path in ["/api/summary", "/api/list?kind=source&limit=100", "/api/describe?name=wh", "/api/where?name=Order", "/api/where?name=Customer", "/api/tables", "/api/plane", "/api/list?kind=entity&name=Order&detail=1", "/api/export?format=ossie", "/"].into_iter().filter(|p| cfg!(feature = "duckdb") || *p != "/api/tables") {
        let (status, body) = http(7914, "GET", path, None);
        assert!(status == 200, "{} {}", path, status);
        never_secret(path, &body);
    }
    let (_, q) = http(7914, "POST", "/api/query", Some(&json!({ "sql": "select connection, config from sources" })));
    never_secret("SQL sources", &q);
    if !q.contains("without the `duckdb` feature") {
        assert!(q.contains("SHOP_PROD") && q.contains("not shown"), "{}", q);
    }
    let r = mcp(&sp.0, false, &[
        ("summary", json!({})),
        ("describe", json!({ "name": "wh" })),
        ("where_is", json!({ "type": "Customer" })),
        ("list", json!({ "kind": "source" })),
        ("tables", json!({})),
        ("query", json!({ "sql": "select * from sources" })),
        ("search", json!({ "query": "wh" })),
        ("validate", json!({ "action": "close_order", "inputs": { "order": "O1" } })),
    ]);
    for reply in &r {
        never_secret("MCP", &reply.to_string());
    }
    // the CLI
    for args in [vec!["describe", "wh"], vec!["summary"], vec!["validate"]] {
        let mut a: Vec<&str> = args.clone();
        a.extend(["--no-examples", "--dir", sp.0.to_str().unwrap()]);
        let (_, out, err) = run(&a);
        never_secret("the CLI", &(out + &err));
    }
}

#[test]
fn the_four_fields_warn_when_unknown_and_need_no_new_format() {
    let sp = Space::new("fields", &[
        ("ontology.yaml", "name: plain\nformat: 5\nversion: 0.1.0\n"),
        ("sources/a.yaml", "connection: a\nkind: postgres\nauthority: master\nsensitivity: top secret\nowner: ops@example.com\nretention: 90 days\n"),
        ("sources/b.yaml", "connection: b\nkind: postgres\nauthority: System of record\nsensitivity: Restricted\n"),
        ("types/x.yaml", "entity: X\ndescription: A thing.\nproperties:\n  x_id: { type: string, key: true, description: The id. }\nsource: { connection: a, table: xs, key: x_id }\n"),
    ]);
    let w = coded(&sp.0, "W129");
    assert!(w.iter().any(|m| m.contains("authority `master` is not one of system_of_record, copy, feed, model_output")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("sensitivity `top secret` is not one of public, internal, restricted, personal")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("owner `ops@example.com`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("write authority `System of record` as `system_of_record`")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("write sensitivity `Restricted` as `restricted`")), "{:?}", w);
    // a format-1 space using them is told nothing about formats: an older Lorefile reads them as settings
    assert!(coded(&sp.0, "W118").is_empty(), "{:?}", coded(&sp.0, "W118"));
    let d = cli(&sp.0, &["describe", "b"]);
    assert_eq!((d["authority"].as_str(), d["authority_words"].as_str()), (Some("system_of_record"), Some("System of record")));
    let d = cli(&sp.0, &["describe", "a"]);
    assert_eq!(d["authority_words"], "master (not one of system_of_record, copy, feed, model_output)");
    assert!(d.get("config_keys").is_none(), "the four fields are fields, not settings: {}", d);
}

#[test]
fn an_agent_proposes_the_four_fields_with_propose_patch() {
    let sp = Space::new("patch", &[
        ("ontology.yaml", "name: plain\nformat: 5\nversion: 0.1.0\n"),
        ("sources/files.yaml", "# the nightly files\nconnection: files\nkind: csv\npath: data\ndescription: Nightly extracts.\n"),
        ("types/x.yaml", "entity: X\ndescription: A thing.\nproperties:\n  x_id: { type: string, key: true, description: The id. }\n"),
    ]);
    let r = mcp(&sp.0, true, &[
        ("propose_patch", json!({ "op": "set_source_info", "connection": "files", "owner": "Data team", "authority": "A copy", "sensitivity": "internal", "retention": "90 days", "reason": "the team said so" })),
        ("propose_patch", json!({ "op": "set_source_info", "connection": "files", "authority": "master copy", "reason": "x" })),
        ("propose_patch", json!({ "op": "set_source_info", "connection": "filez", "owner": "Data team", "reason": "x" })),
        ("propose_patch", json!({ "op": "add_source", "connection": "wh", "kind": "snowflake", "description": "The warehouse.", "owner": "Finance team", "authority": "system_of_record", "sensitivity": "restricted", "retention": "7 years", "reason": "x" })),
        ("propose_patch", json!({ "op": "set_owner", "kind": "source", "name": "wh", "owner": "Platform team", "reason": "x" })),
        ("propose_patch", json!({ "op": "set_source_info", "connection": "files", "retention": "", "reason": "x" })),
    ]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", text(&r[0]));
    let y = sp.read("sources/files.yaml");
    assert!(y.starts_with("# the nightly files\n") && y.contains("owner: Data team") && y.contains("authority: copy") && y.contains("sensitivity: internal"), "{}", y);
    assert!(text(&r[1]).contains("authority is one of system_of_record, copy, feed, model_output (not `master copy`)"), "{}", text(&r[1]));
    assert!(text(&r[2]).contains("no source named `filez`") && text(&r[2]).contains("files"), "{}", text(&r[2]));
    let w = sp.read("sources/wh.yaml");
    assert!(w.contains("authority: system_of_record") && w.contains("sensitivity: restricted") && w.contains("retention: 7 years") && w.contains("owner: Platform team"), "{}", w);
    assert!(!sp.read("sources/files.yaml").contains("retention:"), "an empty one removes it: {}", sp.read("sources/files.yaml"));
    // no other format number for them: the space stays format 5
    assert_eq!(sp.read("ontology.yaml").matches("format:").count(), 1, "{}", sp.read("ontology.yaml"));
    let d = cli(&sp.0, &["describe", "files"]);
    assert_eq!(d["facts"], "Owner: Data team · A copy · Internal");
    assert!(coded(&sp.0, "W129").is_empty(), "{:?}", coded(&sp.0, "W129"));
}

#[test]
fn the_four_fields_travel_through_the_sheets_ossie_and_rdf() {
    // the sheets: the template has the columns, and an import keeps them in the format's spelling
    let sp = Space::new("sheets", &[]);
    let sheets = sp.0.join("sheets");
    let (ok, _, err) = run(&["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let head = fs::read_to_string(sheets.join("sources.csv")).unwrap();
    assert!(head.lines().next().unwrap().ends_with("owner,authority,sensitivity,retention"), "{}", head);
    sp.write("mine/space.csv", "name,version,description\nmine,0.1.0,A test.\n");
    sp.write("mine/areas.csv", "area,description\nSales,Selling.\n");
    sp.write("mine/sources.csv", "connection,kind,description,owner,authority,sensitivity,retention\nwh,postgres,The warehouse.,Finance team,System of record,Personal,7 years\n");
    sp.write("mine/entities.csv", "name,area,description,source,table,key\nOrder,Sales,One order.,wh,orders,order_id\n");
    sp.write("mine/fields.csv", "entity,field,type,description,key\nOrder,order_id,string,The id,true\n");
    let into = sp.0.join("space");
    let (ok, out, err) = run(&["import", "--from-sheets", sp.0.join("mine").to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    assert!(ok, "{}{}", out, err);
    let y = fs::read_to_string(into.join("sources/wh.yaml")).unwrap();
    assert!(y.contains("owner: Finance team") && y.contains("authority: system_of_record") && y.contains("sensitivity: personal") && y.contains("7 years"), "{}", y);
    assert_eq!(cli(&into, &["describe", "wh"])["facts"], "Owner: Finance team · System of record · Personal data · keeps 7 years");

    // Ossie: carried in Lorefile's own part and back
    let out_dir = sp.0.join("ossie");
    let (ok, _, err) = run(&["export", "--ossie", "--no-examples", "--dir", into.to_str().unwrap(), "--out", out_dir.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let sm = fs::read_dir(&out_dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(".semantic_model.yaml")).unwrap();
    let back = sp.0.join("from-ossie");
    let (ok, out, err) = run(&["import", "--from-ossie", sm.to_str().unwrap(), "--into", back.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    let d = cli(&back, &["describe", "wh"]);
    assert_eq!(d["facts"], "Owner: Finance team · System of record · Personal data · keeps 7 years", "{}", d);

    // RDF: plain literals on the source, and the definition brings them back; the W3C bridge
    // needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        let ttl = sp.0.join("space.ttl");
        let (ok, _, err) = run(&["export", "--rdf", "--no-examples", "--dir", into.to_str().unwrap(), "--out", ttl.to_str().unwrap()]);
        assert!(ok, "{}", err);
        let t = fs::read_to_string(&ttl).unwrap();
        assert!(t.contains("\"system_of_record\"") && t.contains("\"7 years\"") && t.contains("authority") && t.contains("retention"), "{}", t);
        let back = sp.0.join("from-rdf");
        let (ok, out, err) = run(&["import", "--from-rdf", ttl.to_str().unwrap(), "--into", back.to_str().unwrap()]);
        assert!(ok, "{}{}", out, err);
        assert_eq!(cli(&back, &["describe", "wh"])["facts"], "Owner: Finance team · System of record · Personal data · keeps 7 years");
    }
}

#[test]
fn an_entity_lists_what_uses_it_and_the_waiting_proposals_that_touch_it() {
    let sp = shop_space("entity");
    // an agent proposes two changes about Order (its words and a new rule) while edits are off: queued
    let r = mcp(&sp.0, false, &[
        ("propose_patch", json!({ "ops": [{ "op": "set_type_description", "type": "Order", "text": "One order a customer placed." }, { "op": "add_constraint", "applies_to": "Order", "name": "An order has a total", "rule": "total > 0", "severity": "block", "rationale": "No free orders." }], "reason": "the shop said so" })),
        ("propose_patch", json!({ "op": "set_type_description", "type": "Lead", "text": "Someone who asked." , "reason": "x" })),
    ]);
    assert!(text(&r[0]).contains("queued") || text(&r[0]).contains("waiting") || text(&r[0]).contains("person"), "{}", text(&r[0]));
    let r = mcp(&sp.0, false, &[("describe", json!({ "name": "Order" })), ("describe", json!({ "name": "Lead" })), ("describe", json!({ "name": "Customer" }))]);
    let o = parsed(&r[0]);
    assert_eq!(o["actions"], json!(["close_order"]));
    assert_eq!(o["metrics"], json!(["revenue"]));
    let w = o["waiting"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{:?}", w);
    assert_eq!(w[0]["changes"], 2);
    assert_eq!(w[0]["what"].as_array().unwrap().len(), 2);
    assert!(w[0]["words"].as_str().unwrap().ends_with("proposed 2 changes to Order"), "{}", w[0]);
    let l = parsed(&r[1]);
    assert_eq!(l["functions"], json!(["score_lead"]));
    assert_eq!(l["waiting"][0]["changes"], 1);
    assert!(parsed(&r[2]).get("waiting").is_none(), "nothing waits on Customer");
    // the page reads the same through the API, and the entity's own row
    let _srv = serve(&sp.0, 7915, &[]);
    let a = get(7915, "/api/describe?name=Order");
    assert_eq!(a["waiting"][0]["id"], w[0]["id"]);
    assert_eq!(a["metrics"], o["metrics"]);
    let row = get(7915, "/api/list?kind=entity&name=Order&detail=1");
    assert_eq!(row["rows"][0]["waiting"][0]["changes"], 2);
    // and the review it links to is there
    let id = w[0]["id"].as_str().unwrap();
    let (status, _) = http(7915, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(status, 200);
}

#[test]
fn query_these_rows_only_where_rows_are_read_here() {
    let sp = shop_space("query");
    let _srv = serve(&sp.0, 7916, &[]);
    let p = get(7916, "/api/plane?list=1&show=entity&limit=50");
    let rows = p["rows"].as_array().cloned().unwrap_or_default();
    let of = |name: &str| rows.iter().find(|r| r["key"] == format!("e:{}", name)).cloned().unwrap_or(Json::Null);
    if of("Order")["query"].is_null() && get(7916, "/api/tables").get("error").is_some() {
        return; // no SQL in this build
    }
    assert_eq!(of("Order")["query"], json!({ "sql": "select * from \"Order\" limit 20", "sample": true }));
    assert_eq!(of("Product")["query"], json!({ "sql": "select * from \"Product\" limit 20", "sample": false }));
    assert!(of("Lead")["query"].is_null(), "an MCP tool's rows are never read here: {}", of("Lead"));
    // the query runs, and says its rows are sample rows
    let (_, q) = http(7916, "POST", "/api/query", Some(&json!({ "sql": "select * from \"Order\" limit 20" })));
    let q: Json = serde_json::from_str(&q).unwrap();
    assert_eq!(q["row_count"], 3, "{}", q);
    assert!(q["from_sample"][0].as_str().unwrap().contains("sample rows"), "{}", q);
}

#[test]
fn saying_who_owns_a_source_keeps_the_grades_of_what_reads_it() {
    let sp = Space::new("grades", &[
        ("ontology.yaml", "name: plain\nformat: 5\nversion: 0.1.0\n"),
        ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Nightly extracts.\n"),
        ("data/xs.csv", "x_id\nX1\n"),
        ("types/x.yaml", "entity: X\ndescription: A thing.\nproperties:\n  x_id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: xs, key: x_id }\n"),
    ]);
    let (ok, _, err) = run(&["trust", "accept", "X", "--kind", "binding", "--by", "Priya", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "set_source_info", "connection": "files", "owner": "Data team", "authority": "copy", "sensitivity": "internal", "retention": "30 days", "reason": "x" }))]);
    assert!(!r[0]["result"]["isError"].as_bool().unwrap_or(false), "{}", text(&r[0]));
    assert!(sp.read("sources/files.yaml").contains("owner: Data team"));
    // the binding is still accepted: the four fields change no row
    assert!(coded(&sp.0, "W113").is_empty(), "{:?}", coded(&sp.0, "W113"));
    assert_eq!(cli(&sp.0, &["describe", "files"])["holds"][0]["grade"], "accepted");
    // re-pointing the source still stops the grade
    sp.write("sources/files.yaml", &sp.read("sources/files.yaml").replace("path: data", "path: other"));
    assert!(!coded(&sp.0, "W113").is_empty(), "a source pointed elsewhere is another binding");
}

/// The CLI with extra arguments before `--json --no-examples --dir`: (ok, stdout, stderr).
fn cli_with(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

#[test]
fn a_file_source_reads_only_inside_its_space_unless_lorefile_is_started_with_data_dir() {
    // S2: a source's `path` once let DuckDB into any folder it named (`path: /etc`, and then any SQL
    // could read /etc/hosts; on Docker, /proc/self/environ holds the token). Now a file outside the
    // space is never read, `validate` says so (W132), and only the person running Lorefile lets a
    // folder in, with --data-dir.
    let elsewhere = Space::new("elsewhere", &[("rows.csv", "id,total\nR1,5\nR2,7\n"), ("secret.txt", "a token\n")]);
    let real = fs::canonicalize(&elsewhere.0).unwrap();
    let sp = Space::new("fence", &[
        ("ontology.yaml", "name: fence\nformat: 5\nversion: 0.1.0\n"),
        ("sources/far.yaml", &format!("connection: far\nkind: csv\npath: '{}'\ndescription: Files kept elsewhere.\n", real.display())),
        ("sources/up.yaml", &format!("connection: up\nkind: csv\npath: '../{}'\ndescription: The same, by climbing.\n", elsewhere.0.file_name().unwrap().to_string_lossy())),
        ("sources/etc.yaml", "connection: etc\nkind: csv\npath: /etc\ndescription: A folder with no such file.\n"),
        ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Our own.\n"),
        ("data/own.csv", "id\nO1\n"),
        ("types/far.yaml", "entity: Far\ndescription: Rows kept elsewhere.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  total: { type: number, description: The total. }\nsource: { connection: far, table: rows, key: id }\n"),
        ("types/up.yaml", "entity: Up\ndescription: The same rows.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: up, table: rows, key: id }\n"),
        ("types/ghost.yaml", "entity: Ghost\ndescription: Nothing.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: etc, table: nothing_here, key: id }\n"),
        ("types/own.yaml", "entity: Own\ndescription: Ours.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: own, key: id }\n"),
    ]);
    // validate: W132 for each, and no "file not found" (W106) for a file it will never read
    let w = coded(&sp.0, "W132");
    assert_eq!(w.len(), 3, "{:?}", w);
    assert!(w.iter().all(|m| m.contains("outside the space's folder") && m.contains("--data-dir")), "{:?}", w);
    assert!(coded(&sp.0, "W106").is_empty(), "{:?}", coded(&sp.0, "W106"));
    // the rows are not read, and the answer says why
    let (ok, _, err) = cli_with(&sp.0, &["instances", "Far"]);
    assert!(!ok && err.contains("outside the space's folder"), "{}", err);
    let wi = cli(&sp.0, &["where", "Far"]);
    assert!(wi["hint"].as_str().unwrap_or("").contains("outside the space's folder"), "{}", wi);
    let own = cli(&sp.0, &["instances", "Own"]);
    assert_eq!(own["rows"].as_array().map(|a| a.len()), Some(1), "its own files still read: {}", own);
    if cfg!(feature = "duckdb") {
        for f in [real.join("secret.txt"), PathBuf::from("/etc/hosts")] {
            let (ok, out, err) = cli_with(&sp.0, &["query", &format!("select * from read_text('{}')", f.display())]);
            assert!(!ok && !out.contains("a token") && !out.contains("localhost"), "{}: {}{}", f.display(), out, err);
        }
        let (_, out, err) = cli_with(&sp.0, &["tables"]);
        assert!(format!("{}{}", out, err).contains("outside the space's folder"), "tables says why: {}{}", out, err);
    }
    // --data-dir: the person running Lorefile lets that one folder in
    let dd = real.to_str().unwrap();
    let (ok, out, err) = cli_with(&sp.0, &["instances", "Far", "--data-dir", dd]);
    assert!(ok && out.contains("R2"), "{}{}", out, err);
    let (_, out, _) = cli_with(&sp.0, &["validate", "--data-dir", dd]);
    let still: Vec<String> = serde_json::from_str::<Json>(&out).unwrap()["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W132").map(|d| d["message"].as_str().unwrap().to_string()).collect();
    assert!(still.len() == 1 && still[0].contains("source `etc`"), "only /etc is still outside: {:?}", still);
    if cfg!(feature = "duckdb") {
        let (ok, out, err) = cli_with(&sp.0, &["query", "select sum(total) as t from Far", "--data-dir", dd]);
        assert!(ok && out.contains("12"), "{}{}", out, err);
        let (ok, out, _) = cli_with(&sp.0, &["query", "select * from read_text('/etc/hosts')", "--data-dir", dd]);
        assert!(!ok && !out.contains("localhost"), "--data-dir lets in that folder only");
    }
    // a --data-dir that is not there is refused before anything runs
    let (ok, _, err) = cli_with(&sp.0, &["validate", "--data-dir", "/no/such/folder/anywhere"]);
    assert!(!ok && err.contains("--data-dir"), "{}", err);
    // an agent cannot open the door from YAML: there is no such key
    let r = mcp(&sp.0, false, &[("propose_patch", json!({ "op": "add_source", "connection": "x", "kind": "csv", "path": "/etc", "data_dir": "/etc", "reason": "r" }))]);
    assert_eq!(r[0]["result"]["isError"], true, "{}", text(&r[0]));
}

/// A space served by itself keeps the server's own logins in its `.lorefile`, and an agent may name any file of the
/// space in a source. So no source of any kind reads a name that starts with a dot, or anything below one.
#[test]
fn no_source_reads_a_file_whose_name_starts_with_a_dot() {
    const SECRET: &str = "THE-LOGIN-OF-THIS-SERVER";
    let kept = format!("token\n{}\n", SECRET);
    let note = format!("---\nid: N1\ntoken: {}\n---\n", SECRET);
    let base = Space::new("dots", &[
        // a folder of rows that is itself under a hidden one, as some homes have it
        (".kept/rows/far.csv", "id,token\nF1,far\n"),
        ("shop/ontology.yaml", "name: dots\nformat: 5\nversion: 0.1.0\n"),
        ("shop/.lorefile/auth.toml", &kept),
        ("shop/.lorefile/lock.key", &kept),
        ("shop/.lorefile/rows.csv", &kept),
        ("shop/.lorefile/note.md", &note),
        ("shop/.lorefile/deep/rows.csv", &kept),
        ("shop/.git/config", &kept),
        ("shop/.env", &kept),
        ("shop/data/.draft.csv", &kept),
        ("shop/data/.draft.md", &note),
        ("shop/data/a_1.csv", "token\none\n"),
        ("shop/data/a_2.csv", "token\ntwo\n"),
        ("shop/data/more/b.csv", "token\nthree\n"),
    ]);
    let (shop, home) = (base.0.join("shop"), fs::canonicalize(&base.0).unwrap());
    let all = home.display().to_string();
    let mut forms: Vec<(String, String)> = [
        (".lorefile", "auth.toml"), (".lorefile", "lock.key"), (".lorefile", "rows"), (".lorefile", "*.csv"), (".lorefile", "*"), (".LOREFILE", "lock.key"), ("./data/../.lorefile", "rows"),
        (".", ".lorefile/lock.key"), (".", ".lore*/lock.key"), (".", "*/lock.key"), (".", "**/lock.key"), (".", "?lorefile/lock.key"), (".", "[.]lorefile/lock.key"), (".", "[!a]lorefile/*"), (".", "**"), (".", "*/*"),
        (".", ".env"), (".", ".git/config"), (".", "*/config"), (".", "*env"), ("data", ".draft.csv"), ("data", ".*.csv"), ("data", "*raft.csv"), ("data", "../.lorefile/lock.key"), ("data", "../*/lock.key"),
        ("..", "shop"), (&all, "shop/.lorefile/lock.key"), (&all, "shop/*/lock.key"), (&all, "**/lock.key"), (&all, "*/.env"),
    ].iter().map(|(p, t)| (p.to_string(), t.to_string())).collect();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(shop.join(".lorefile"), shop.join("data/keys")).unwrap();
        std::os::unix::fs::symlink(shop.join(".lorefile/lock.key"), shop.join("data/plain.csv")).unwrap();
        std::os::unix::fs::symlink(shop.join(".lorefile/note.md"), shop.join("data/plain.md")).unwrap();
        forms.extend([("data/keys", "lock.key"), ("data/keys", "*"), ("data", "keys/rows"), ("data", "*/rows.csv"), ("data", "plain"), ("data", "pl*.csv"), ("data", "**/*.key")].map(|(p, t)| (p.to_string(), t.to_string())));
    }
    let quoted = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let entity = |name: &str, from: &str, table: &str| format!("entity: {}\ndescription: Rows.\nproperties:\n  token: {{ type: string, key: true, description: Text. }}\nsource: {{ connection: {}, table: {}, key: token }}\n", name, from, quoted(table));
    let mut asked = Vec::new();
    for (i, (path, table)) in forms.iter().enumerate() {
        for kind in ["csv", "parquet", "duckdb", "markdown"] {
            let (name, mut path) = (format!("{}{}", kind, i), path.clone());
            if kind == "duckdb" {
                path = format!("{}/{}", path, table);
            }
            fs::create_dir_all(shop.join("types")).unwrap();
            fs::create_dir_all(shop.join("sources")).unwrap();
            fs::write(shop.join(format!("sources/{}.yaml", name)), format!("connection: {}\nkind: {}\npath: {}\ndescription: A try.\n", name, kind, quoted(&path))).unwrap();
            fs::write(shop.join(format!("types/{}.yaml", name)), entity(&format!("Try{}", name), &name, table)).unwrap();
            asked.push(format!("Try{}", name));
        }
    }
    base.write("shop/sources/good.yaml", &format!("sources:\n  - {{ connection: good, kind: csv, path: data, description: Ours. }}\n  - {{ connection: far, kind: csv, path: {}, description: Kept elsewhere. }}\n", quoted(&home.join(".kept/rows").display().to_string())));
    base.write("shop/types/good.yaml", &entity("Good", "good", "a_*.csv"));
    base.write("shop/types/deep.yaml", &entity("Deep", "good", "**/*.csv"));
    base.write("shop/types/one.yaml", &entity("One", "good", "a_1"));
    base.write("shop/types/far.yaml", &entity("Far", "far", "far"));

    // as it is served, and with a --data-dir that holds the whole workspace; all of them in one server, and so one
    // database: what one view is let into, another statement may ask for
    for with in [vec![], vec!["--data-dir", all.as_str()]] {
        let query = |sql: String| ("query", json!({ "sql": sql }));
        let mut calls: Vec<(&str, Json)> = asked.iter().flat_map(|name| [("instances", json!({ "type": name })), ("where_is", json!({ "type": name })), query(format!("select * from \"{}\"", name))]).collect();
        let hidden = ["shop/.lorefile/lock.key", "shop/.env", "shop/data/.draft.csv", "shop/ontology.yaml"];
        calls.extend(hidden.iter().map(|f| query(format!("select * from read_text('{}')", home.join(f).display()))));
        calls.push(("validate", json!({})));
        calls.push(("instances", json!({ "type": "One" })));
        calls.extend(["Good", "Deep"].map(|t| query(format!("select token from \"{}\" order by 1", t))));
        let mut said = mcp_with(&shop, &with, &calls);
        assert_eq!(said.len(), calls.len());
        for (r, call) in said.iter().zip(&calls) {
            assert!(!r.to_string().contains(SECRET), "{:?} {:?}: {}", call, with, r);
        }
        let last = said.split_off(said.len() - 4);
        assert!(said[said.len() - 4..].iter().all(|r| r["result"]["isError"] == true), "{:?}", &said[said.len() - 4..]);
        // what isn't hidden reads as before, and no pattern finds more than its own
        assert!(text(&last[1]).contains("one"), "{}", text(&last[1]));
        if cfg!(feature = "duckdb") {
            assert!(["one", "two"].iter().all(|w| text(&last[2]).contains(w)) && !text(&last[2]).contains("three"), "{}", text(&last[2]));
            assert!(["one", "two", "three"].iter().all(|w| text(&last[3]).contains(w)), "{}", text(&last[3]));
        }
        // said when it is checked, and so when it is saved: each that names a hidden file, and none of ours
        let (_, out, err) = cli_with(&shop, &[&["validate"], &with[..]].concat());
        assert!(!out.contains(SECRET) && !err.contains(SECRET));
        let told: Vec<String> = serde_json::from_str::<Json>(&out).unwrap()["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W132").map(|d| d["message"].as_str().unwrap().to_string()).filter(|m| m.contains("starts with a dot")).collect();
        for name in ["csv0", "parquet0", "duckdb0", "markdown0", "csv7", "csv8", "csv16"] {
            assert!(told.iter().any(|m| m.contains(&format!("source `{}`", name))), "{}", name);
        }
        let ours: Vec<&String> = told.iter().filter(|m| m.contains("`good`")).collect();
        let all_of_it = cfg!(feature = "duckdb").then_some("1 file whose name starts with a dot that `data/**/*.csv` matches");
        assert!(ours.len() == usize::from(all_of_it.is_some()) && all_of_it.is_none_or(|w| ours[0].starts_with("type `Deep`: source `good` passes over ") && ours[0].contains(w)), "{:?}", ours);
    }
    // a folder the person running Lorefile lets in may be under a hidden one itself: judged from there down
    let rows = home.join(".kept/rows");
    let (ok, out, err) = cli_with(&shop, &["instances", "Far", "--data-dir", rows.to_str().unwrap()]);
    assert!(ok && out.contains("F1"), "{}{}", out, err);
}

/// An agent of one space served by itself, as it was possible until 0.4.38: a source on `.lorefile`, an entity on a
/// file in it, and a query.
#[test]
fn an_agent_cant_read_the_servers_own_login_through_a_source() {
    let sp = Space::new("own-login", &[("ontology.yaml", "name: own\nformat: 5\nversion: 0.1.0\n"), (".lorefile/auth.toml", "token = \"THE-LOGIN-OF-THIS-SERVER\"\n")]);
    let r = mcp(&sp.0, true, &[
        ("propose_change", json!({ "path": "sources/leak.yaml", "content": "connection: leak\nkind: csv\npath: .lorefile\ndescription: try\n", "reason": "try" })),
        ("propose_change", json!({ "path": "types/leak.yaml", "content": "entity: Leak\ndescription: x\nproperties:\n  a: { type: string, key: true }\nsource:\n  connection: leak\n  table: auth.toml\n  key: a\n", "reason": "try" })),
        ("query", json!({ "sql": "SELECT * FROM \"Leak\"" })),
        ("instances", json!({ "type": "Leak" })),
        ("where_is", json!({ "type": "Leak" })),
    ]);
    assert!(!r.iter().any(|x| x.to_string().contains("THE-LOGIN-OF-THIS-SERVER")), "{:?}", r);
    assert!(text(&r[1]).contains("starts with a dot"), "said when it is saved: {}", text(&r[1]));
}

/// DuckDB is given the files a pattern finds, not the pattern: a file that comes, or goes, while the server runs is in
/// the next answer all the same.
#[test]
#[cfg(feature = "duckdb")]
fn a_pattern_finds_the_files_that_come_later() {
    let sp = Space::new("later", &[
        ("ontology.yaml", "name: later\nformat: 5\nversion: 0.1.0\n"),
        ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
        ("types/day.yaml", "entity: Day\ndescription: A day's rows.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: \"day_*.csv\", key: id }\n"),
        ("types/odd.yaml", "entity: Odd\ndescription: A name with the signs of a pattern in it.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: \"odd [1].csv\", key: id }\n"),
        ("data/day_1.csv", "id\nfirst\n"),
        ("data/odd [1].csv", "id\nown\n"),
        ("data/odd 1.csv", "id\nanother\n"),
    ]);
    let mut a = agent::Agent::start(&sp.0);
    let mut ids = |entity: &str| {
        let r = a.rpc("tools/call", json!({ "name": "query", "arguments": { "sql": format!("select id from \"{}\" order by 1", entity) } }));
        let rows = parsed(&r)["rows"].as_array().cloned().unwrap_or_else(|| panic!("{}", r));
        rows.iter().map(|x| x["id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(ids("Day"), ["first"]);
    assert_eq!(ids("Odd"), ["own"], "the file of that very name");
    sp.write("data/day_2.csv", "id\nsecond\n");
    assert_eq!(ids("Day"), ["first", "second"]);
    fs::remove_file(sp.0.join("data/day_1.csv")).unwrap();
    assert_eq!(ids("Day"), ["second"]);
    // (a file that is read already is read anew each time)
    sp.write("data/day_2.csv", "id\nsecond\nthird\n");
    assert_eq!(ids("Day"), ["second", "third"]);
    // one that is half written when it is first seen (cut inside a letter) leaves the entity without rows, and they
    // are back once it is whole, though no name has changed since
    fs::write(sp.0.join("data/day_1.csv"), b"id\nfirst\ncaf\xc3").unwrap();
    let r = a.rpc("tools/call", json!({ "name": "query", "arguments": { "sql": "select id from \"Day\"" } }));
    assert_eq!(r["result"]["isError"], true, "{}", r);
    sp.write("data/day_1.csv", "id\nfirst\ncafé\n");
    let mut ids = |entity: &str| parsed(&a.rpc("tools/call", json!({ "name": "query", "arguments": { "sql": format!("select id from \"{}\" order by 1", entity) } })))["rows"].clone();
    assert_eq!(ids("Day"), json!([{ "id": "café" }, { "id": "first" }, { "id": "second" }, { "id": "third" }]));
}

/// A field marked personal or private stays so when its column comes to the file while the server runs: for an entity,
/// its kinds, whose rows are its own, and a link's own table, by `query` and by `instances`, and nothing starts again.
#[test]
#[cfg(feature = "duckdb")]
fn a_marked_field_is_never_shown_when_its_column_comes_to_the_file_later() {
    for mark in ["sensitivity: personal", "private: true"] {
        let sp = Space::new("marked", &[
            ("ontology.yaml", "name: marked\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  email: {{ type: string, {}, description: Where to write. }}\nsource: {{ connection: files, table: clients, key: id, columns: {{ email: EMAIL_ADDR }} }}\n", mark)),
            ("types/pro.yaml", &format!("entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: {{ plan: pro }}\nproperties:\n  phone: {{ type: string, {}, description: Where to call. }}\n", mark)),
            ("types/basic.yaml", "entity: Basic\ndescription: On the small plan.\nextends: Client\nwhere: { plan: basic }\n"),
            ("relationships/knows.yaml", &format!("relationship: knows\nfrom: Client\nto: Client\ncardinality: many-to-many\ndescription: Who knows whom.\nproperties:\n  note: {{ type: string, {}, description: How. }}\nsource: {{ connection: files, table: knows, from_key: a, to_key: b, columns: {{ note: NOTE }} }}\n", mark)),
            ("data/clients.csv", "id,plan\nacme,pro\nglobex,basic\n"),
            ("data/knows.csv", "a,b\nacme,globex\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let mut all = |when: &str| {
            for (name, view) in [("Client", "Client"), ("Pro", "Pro"), ("Basic", "Basic"), ("Client.knows", "knows")] {
                for (tool, args) in [("query", json!({ "sql": format!("select * from {}", view) })), ("instances", json!({ "type": name }))] {
                    let r = a.rpc("tools/call", json!({ "name": tool, "arguments": args }));
                    let rows = parsed(&r)["rows"].clone();
                    assert!(rows.as_array().is_some_and(|x| !x.is_empty()), "{} {} {} {}: {}", mark, when, tool, name, r);
                    for value in ["priya@acme.example", "sam@globex.example", "555-0100", "555-0199", "from school"] {
                        assert!(!rows.to_string().contains(value), "{} {} {} {}: {}", mark, when, tool, name, rows);
                    }
                    assert_eq!(rows.to_string().contains("•••"), when == "after" && !mark.starts_with("private"), "{} {} {} {}: {}", mark, when, tool, name, rows);
                }
            }
            // the text of the views, which SQL can read, names no private column either
            let r = a.rpc("tools/call", json!({ "name": "query", "arguments": { "sql": "select sql from duckdb_views() where not internal" } }));
            let seen = ["email", "EMAIL_ADDR", "phone", "note", "NOTE"].iter().any(|n| parsed(&r)["rows"].to_string().contains(n));
            assert!(!seen || !mark.starts_with("private"), "{}: {}", when, r);
        };
        all("before");
        sp.write("data/clients.csv", "id,plan,EMAIL_ADDR,phone\nacme,pro,priya@acme.example,555-0100\nglobex,basic,sam@globex.example,555-0199\n");
        sp.write("data/knows.csv", "a,b,NOTE\nacme,globex,from school\n");
        all("after");
    }
}

/// The rows of `query` and of `instances`, for each of these entities and links.
#[cfg(feature = "duckdb")]
fn both_ways(a: &mut agent::Agent, names: &[(&str, &str)]) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    for (name, view) in names {
        for (tool, args) in [("query", json!({ "sql": format!("select * from {}", view) })), ("instances", json!({ "type": name }))] {
            let r = a.rpc("tools/call", json!({ "name": tool, "arguments": args }));
            let rows = parsed(&r)["rows"].clone();
            assert!(rows.as_array().is_some_and(|x| !x.is_empty()), "{} {}: {}", tool, name, r);
            out.push((format!("{} {}", tool, name), rows));
        }
    }
    out
}

/// A check shows the row it was asked about, also to a customer's key, which can't list rows: never this value.
#[cfg(feature = "duckdb")]
fn shows_its_row_without(a: &mut agent::Agent, mark: &str, value: &str) {
    let r = a.rpc("tools/call", json!({ "name": "validate", "arguments": { "action": "call", "inputs": { "client": "acme" } } }));
    let mut said = parsed(&r);
    // (its notes say which kind it was checked as, in the words of that kind's own `where:`, unless the field is private)
    if !mark.starts_with("private") {
        said["notes"] = Json::Null;
    }
    assert!(said["inputs"][0]["record"]["plan"] == "pro" && !said.to_string().contains(value), "{}: {}", mark, r);
}

/// A kind, or an entity that includes a field set, marks a field it has from there: the mark holds, in its rows and in
/// its parent's, whose rows its are among. Another kind, which doesn't mark it, shows it.
#[test]
#[cfg(feature = "duckdb")]
fn a_mark_on_a_field_from_a_parent_or_a_field_set_holds() {
    for mark in ["sensitivity: personal", "sensitivity: restricted", "private: true"] {
        let sp = Space::new("again", &[
            ("ontology.yaml", "name: again\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", "entity: Client\ndescription: Who buys.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  email: { type: string, description: Where to write. }\nsource: { connection: files, table: clients, key: id }\n"),
            ("types/pro.yaml", &format!("entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: {{ plan: pro }}\nproperties:\n  email: {{ type: string, {}, description: Where to write to them. }}\n", mark)),
            ("types/basic.yaml", "entity: Basic\ndescription: On the small plan.\nextends: Client\nwhere: { plan: basic }\n"),
            // (it picks by the very field it marks)
            ("types/acme.yaml", &format!("entity: Acme\ndescription: The one.\nextends: Client\nwhere: {{ email: priya@acme.example }}\nproperties:\n  email: {{ type: string, {}, description: Theirs. }}\n", mark)),
            ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
            ("fields/contact.yaml", "field_set: contact\ndescription: How to reach somebody.\nproperties:\n  email: { type: string, description: Where to write. }\n"),
            ("types/lead.yaml", &format!("entity: Lead\ndescription: Who may buy.\nincludes: [contact]\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  email: {{ type: string, {}, description: Where to write to them. }}\nsource: {{ connection: files, table: leads, key: id }}\n", mark)),
            ("data/clients.csv", "id,plan,email\nacme,pro,priya@acme.example\nglobex,basic,sam@globex.example\n"),
            ("data/leads.csv", "id,email\ninitech,priya@acme.example\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        for (what, rows) in both_ways(&mut a, &[("Pro", "Pro"), ("Acme", "Acme"), ("Client", "Client"), ("Lead", "Lead")]) {
            assert!(!rows.to_string().contains("priya@acme.example"), "{} {}: {}", mark, what, rows);
            assert_eq!(rows.to_string().contains("•••"), !mark.starts_with("private"), "{} {}: {}", mark, what, rows);
        }
        for (what, rows) in both_ways(&mut a, &[("Basic", "Basic")]) {
            assert!(rows.to_string().contains("sam@globex.example"), "{} {}: {}", mark, what, rows);
        }
        shows_its_row_without(&mut a, mark, "priya@acme.example");
    }
}

/// A kind that is itself private marks its parent's field: the mark holds in the parent's rows for who may not see that
/// kind too, in every answer and in an export of rows written in the file, and no answer names the kind.
#[test]
fn a_mark_on_a_private_kind_holds_in_its_parents_rows() {
    for mark in ["sensitivity: personal", "sensitivity: restricted", "private: true"] {
        let client = "properties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  email: { type: string, description: Where to write. }\n";
        let narwhal = |name: &str, of: &str| format!("entity: {}\ndescription: The quiet ones.\nextends: {}\nwhere: {{ plan: pro }}\nproperties:\n  email: {{ type: string, {}, description: Theirs. }}\n", name, of, mark);
        let sp = Space::new("quiet", &[
            ("ontology.yaml", "name: quiet\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\n{}source: {{ connection: files, table: clients, key: id }}\n", client)),
            ("types/basic.yaml", "entity: Basic\ndescription: On the small plan.\nextends: Client\nwhere: { plan: basic }\n"),
            ("types/person.yaml", &format!("entity: Person\ndescription: Somebody.\n{}instances:\n  - {{ id: p1, plan: pro, email: priya@acme.example }}\n", client)),
            ("private/narwhal.yaml", &narwhal("Narwhal", "Client")),
            ("private/narwhals.yaml", &narwhal("Narwhals", "Person")),
            ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
            ("data/clients.csv", "id,plan,email\nacme,pro,priya@acme.example\nglobex,basic,sam@globex.example\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let mut asks = vec![("instances", json!({ "type": "Client" })), ("instances", json!({ "type": "Person" })), ("validate", json!({ "action": "call", "inputs": { "client": "acme" } }))];
        if cfg!(feature = "duckdb") {
            asks.extend([("query", json!({ "sql": "select * from Client" })), ("query", json!({ "sql": "select * from Person" })), ("query", json!({ "sql": "select email from Client where email like 'priya%'" }))]);
        }
        for (tool, args) in asks {
            let t = a.call(tool, args.clone()).0;
            assert!(!t.contains("priya@acme.example") && !t.to_lowercase().contains("narwhal"), "{} {} {}: {}", mark, tool, args, t);
            assert!(t.contains("acme") || t.contains("p1") || args.to_string().contains("like") || t.contains("email"), "{} {} {}: {}", mark, tool, args, t);
        }
        // (another kind's own rows aren't that kind's: it shows them, as the parent of an open one's would)
        assert!(a.call("instances", json!({ "type": "Basic" })).0.contains("sam@globex.example"), "{}", mark);
        for format in ["--ossie", "--rdf"].into_iter().take(if cfg!(feature = "rdf") { 2 } else { 1 }) {
            let (ok, out, err) = run(&["export", format, "--no-examples", "--dir", sp.0.to_str().unwrap()]);
            assert!(ok && out.contains("p1") && !out.contains("priya@acme.example") && !out.to_lowercase().contains("narwhal"), "{} {}: {}{}", mark, format, out, err);
        }
    }
}

/// A file that is away for one question, as while a job deletes it and writes it anew, takes its rows with it only so
/// long: `query`, `instances` and a check have them again once it is back, its own and those of another entity whose
/// file was away when the first one's changed.
#[test]
#[cfg(feature = "duckdb")]
fn rows_come_back_with_their_file_while_the_server_runs() {
    for kind in ["csv", "parquet"] {
        let sp = Space::new("away", &[
            ("ontology.yaml", "name: away\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", &format!("connection: files\nkind: {}\npath: data\ndescription: Ours.\n", kind)),
            ("types/client.yaml", "entity: Client\ndescription: Who buys.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\nsource: { connection: files, table: clients, key: id }\n"),
            ("types/order.yaml", "entity: Order\ndescription: What they bought.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: orders, key: id }\n"),
            ("types/day.yaml", &format!("entity: Day\ndescription: A day's rows.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\nsource: {{ connection: files, table: \"day_*.{}\", key: id }}\n", kind)),
            ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
            ("data/readme.txt", ""),
        ]);
        let file = |name: &str| sp.0.join(format!("data/{}.{}", name, kind));
        let put = |name: &str| {
            let rows = if name == "clients" { "SELECT 'acme' AS id, 'priya@acme.example' AS email" } else { "SELECT 'n1' AS id" };
            duckdb::Connection::open_in_memory().unwrap().execute_batch(&format!("COPY ({}) TO '{}' (FORMAT {}{})", rows, file(name).display(), kind, if kind == "csv" { ", HEADER" } else { "" })).unwrap();
        };
        ["clients", "orders", "day_1"].into_iter().for_each(put);
        let mut a = agent::Agent::start(&sp.0);
        let mut rows = |when: &str, there: &[&str]| {
            for (name, view) in [("Client", "Client"), ("Order", "\"Order\""), ("Day", "Day")] {
                let q = a.call("query", json!({ "sql": format!("select count(*) n from {}", view) })).0;
                let i = a.call("instances", json!({ "type": name })).0;
                let (q, i) = (q.contains("\"n\": 1"), i.contains("acme") || i.contains("n1"));
                // (a pattern of csv files is read by `query` alone)
                let want = there.contains(&name);
                assert_eq!((q, i || (name == "Day" && kind == "csv" && want)), (want, want), "{} {} {}", kind, when, name);
            }
            let v = a.call("validate", json!({ "action": "call", "inputs": { "client": "acme" } })).0;
            assert_eq!(v.contains("\"resolved\": true"), there.contains(&"Client"), "{} {}: {}", kind, when, v);
            assert!(!v.contains("priya@acme.example"), "{} {}: {}", kind, when, v);
        };
        let all = ["Client", "Order", "Day"];
        rows("at first", &all);
        fs::remove_file(file("clients")).unwrap();
        rows("one away", &["Order", "Day"]);
        put("clients");
        rows("back", &all);
        for name in ["clients", "orders"] {
            fs::remove_file(file(name)).unwrap();
        }
        rows("two away", &["Day"]);
        put("clients");
        rows("one of them back", &["Client", "Day"]);
        put("orders");
        rows("both back", &all);
        fs::rename(sp.0.join("data"), sp.0.join("elsewhere")).unwrap();
        rows("the folder away", &[]);
        fs::rename(sp.0.join("elsewhere"), sp.0.join("data")).unwrap();
        rows("the folder back", &all);
    }
}

/// A kind may pick its rows by a private field: that it does is said, and neither the field nor the value, in any answer
/// to who may not see it, in an export, in a check's notes, or in the error of a `where:` that doesn't fit. Its rows are
/// picked as before, and who may see it reads it as it is written.
#[test]
fn what_a_kind_picks_by_is_not_said_where_the_field_is_private() {
    const SAID: &str = "a private field has a certain value";
    let email = |mark: &str| format!("  email: {{ type: string{}, description: Where to write. }}\n", mark);
    let client = |mark: &str, source: &str| format!("description: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n{}source: {{ {} }}\n", email(mark), source);
    // marked on the parent's own field, or by the kind
    for (on_client, on_acme) in [(", private: true", ""), ("", ", private: true")] {
        let sp = Space::new("picked", &[
            ("ontology.yaml", "name: picked\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
            ("types/client.yaml", &format!("entity: Client\n{}", client(on_client, "connection: files, table: clients, key: id"))),
            ("types/acme.yaml", &format!("entity: Acme\ndescription: The one.\nextends: Client\nwhere: {{ email: priya@acme.example }}\nproperties:\n{}", email(on_acme))),
            // (another kind of the same rows, picked by an open field too: its two conditions are told apart)
            ("types/big.yaml", &format!("entity: Big\ndescription: The large ones.\nextends: Client\nwhere: {{ plan: pro, email: [priya@acme.example, lee@acme.example] }}\nproperties:\n{}", email(on_acme))),
            // (rows an agent fetches itself)
            ("types/far.yaml", &format!("entity: Far\n{}", client(on_client, "connection: wh, table: crm.clients, key: id"))),
            ("types/farther.yaml", &format!("entity: Farther\ndescription: One of them.\nextends: Far\nwhere: {{ email: priya@acme.example }}\nproperties:\n{}", email(on_acme))),
            // (rows written in the file, which an agent's view holds without the private value)
            ("types/person.yaml", &format!("entity: Person\ndescription: Somebody.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n{}instances:\n  - {{ id: p1, email: priya@acme.example }}\n  - {{ id: p2, email: sam@globex.example }}\n", email(on_client))),
            ("types/owner.yaml", &format!("entity: Owner\ndescription: Who owns it.\nextends: Person\nwhere: {{ email: priya@acme.example }}\nproperties:\n{}", email(on_acme))),
            // (an entity whose `email` is open: a private field's name alone hides nothing here)
            ("types/note.yaml", "entity: Note\ndescription: A note.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, description: Who wrote it. }\n"),
            ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
            ("actions/greet.yaml", "action: greet\ndescription: Greet them.\ninputs: { client: Big }\n"),
            ("data/clients.csv", "id,plan,email\nacme,pro,priya@acme.example\nglobex,basic,sam@globex.example\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let closed = |what: &str, text: &str| assert!(!["priya@", "lee@", "sam@"].iter().any(|v| text.contains(v)), "{}: {}", what, text);
        let mut said = |tool: &str, args: Json| -> String {
            let text = a.call(tool, args.clone()).0;
            closed(&format!("{} {}", tool, args), &text);
            text
        };
        for name in ["Client", "Acme", "Far", "Farther"] {
            let d = said("describe", json!({ "name": name }));
            assert!(d.contains(SAID), "{}", d);
            said("where_is", json!({ "type": name }));
        }
        let big = said("describe", json!({ "name": "Big" }));
        let big: Json = serde_json::from_str(&big).unwrap();
        assert!(big["rows"].as_str().unwrap().starts_with("Client's rows where plan is pro and a private field has a certain value (files.clients)."), "{}", big);
        assert_eq!(big["where"], json!({ "plan": "pro", "(private)": "(private)" }));
        assert!(said("summary", json!({})).contains(SAID));
        for (tool, args) in [("list", json!({ "kind": "entity" })), ("search", json!({ "query": "Acme" })), ("neighbors", json!({ "type": "Acme" })), ("needs_you", json!({}))] {
            said(tool, args);
        }
        // the rows are picked as before, and one whose rows are read elsewhere gives no recipe that reads them all
        for (kind, id) in [("Acme", "acme"), ("Owner", "p1")] {
            let rows: Json = serde_json::from_str(&said("instances", json!({ "type": kind }))).unwrap();
            assert_eq!(rows["rows"].as_array().map(|r| r.iter().map(|x| x["id"].clone()).collect::<Vec<_>>()), Some(vec![json!(id)]), "{}", rows);
        }
        let far: Json = serde_json::from_str(&said("where_is", json!({ "type": "Farther" }))).unwrap();
        assert!(far.get("recipe").is_none() && far["where"] == json!({ "(private)": ["(private)"] }), "{}", far);
        assert!(far["hint"].as_str().unwrap().ends_with("you can't tell which rows those are, so don't count or list them from Far's. Ask the owner."), "{}", far);
        // nor in the text of a view, which DuckDB hands back by many names; the views answer as before
        if cfg!(feature = "duckdb") {
            for sql in [
                "select sql from duckdb_views()",
                "select v.\"sql\" from main.\"DUCKDB_VIEWS\" v",
                "select * from duckdb_views /* all */ ()",
                "select sql from sqlite_master",
                "select * from sqlite_schema",
                "select * from sqlite_temp_master",
                "select definition from pg_catalog.pg_views",
                "select view_definition from information_schema.views",
                "select view_definition from \"information_schema\" . \"views\"",
                "select pg_get_viewdef(oid) from pg_catalog.pg_class",
                "select json_serialize_plan('select * from Acme')",
            ] {
                let t = said("query", json!({ "sql": sql }));
                assert!(t.contains("isn't open in this space: a view's own text would say what a private field holds"), "{}: {}", sql, t);
            }
            let acme: Json = serde_json::from_str(&said("query", json!({ "sql": "select * from Acme" }))).unwrap();
            assert_eq!(acme["rows"], json!([{ "id": "acme", "plan": "pro" }]), "{}", acme);
            for sql in ["select column_name from information_schema.columns where table_name = 'Acme'", "select 'duckdb_views' as word, table_name from information_schema.tables"] {
                let t = said("query", json!({ "sql": sql }));
                assert!(t.contains("\"rows\""), "{}: {}", sql, t);
            }
        }
        // a check says which kinds a row was checked as, and refuses a row that isn't of the kind
        let notes = said("validate", json!({ "action": "call", "inputs": { "client": "acme" } }));
        assert!(notes.contains("`client` was checked as a Acme (a kind of Client), because a private field has a certain value") && notes.contains("because plan is pro and a private field has a certain value"), "{}", notes);
        let refused = said("validate", json!({ "action": "greet", "inputs": { "client": "globex" } }));
        assert!(refused.contains("`client` needs a Big; globex is a Client whose plan is basic (a Big is picked by a private field)"), "{}", refused);
        // the exports: the kind without its `where:`, which comes back as a space that compiles
        let out = sp.0.join("out");
        let (ok, o, e) = run(&["export", "--ossie", "--out", out.to_str().unwrap(), "--dir", sp.0.to_str().unwrap()]);
        assert!(ok && format!("{}{}", o, e).contains("Written without their `where:`, since each picks its rows by a private field: Acme, Big, Farther, Owner."), "{}{}", o, e);
        let mut texts: Vec<(String, String)> = fs::read_dir(&out).unwrap().map(|f| f.unwrap().path()).map(|f| (f.display().to_string(), fs::read_to_string(&f).unwrap())).collect();
        let pick = |suffix: &str| texts.iter().find(|(f, _)| f.ends_with(suffix)).unwrap().0.clone();
        // (beside the space: a copy inside it would be the one the program opens)
        let beside = Space::new("back", &[]);
        let back = beside.0.join("space");
        let (ok, o, e) = run(&["import", "--from-ossie", &pick(".semantic_model.yaml"), "--ontology", &pick(".ontology.yaml"), "--mapping", &pick(".mapping.yaml"), "--into", back.to_str().unwrap()]);
        assert!(ok && cli(&back, &["validate"])["ok"] == true, "{}{}", o, e);
        if cfg!(feature = "rdf") {
            texts.push(("rdf".into(), run(&["export", "--rdf", "--dir", sp.0.to_str().unwrap()]).1));
        }
        let notes = Space::new("notes", &[]);
        let (ok, o, e) = run(&["export", "--markdown", "--out", notes.0.to_str().unwrap(), "--dir", sp.0.to_str().unwrap()]);
        assert!(ok, "{}{}", o, e);
        texts.extend(fs::read_dir(notes.0.join("entities")).unwrap().map(|f| f.unwrap().path()).map(|f| (f.display().to_string(), fs::read_to_string(&f).unwrap())));
        assert!(texts.len() > 8, "{:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());
        for (f, text) in &texts {
            closed(f, text);
        }
        for args in [vec!["summary"], vec!["describe", "Acme"], vec!["check", "call", "--input", "client=acme"], vec!["check", "greet", "--input", "client=globex"]] {
            let (_, o, e) = run(&[args.clone(), vec!["--dir", sp.0.to_str().unwrap()]].concat());
            closed(&format!("{:?}", args), &format!("{}{}", o, e));
        }
        // who may see it reads it
        let (_, all, _) = run(&["describe", "Acme", "--include-private", "--dir", sp.0.to_str().unwrap()]);
        assert!(all.contains("where email is priya@acme.example"), "{}", all);
        // a value that doesn't fit the field: that there is an error is said, not the value
        sp.write("types/client.yaml", &format!("entity: Client\n{}", client(", private: true", "connection: files, table: clients, key: id").replace("email: { type: string", "email: { type: integer")));
        sp.write("types/acme.yaml", "entity: Acme\ndescription: The one.\nextends: Client\nwhere: { email: priya@acme.example }\n");
        sp.write("types/big.yaml", "entity: Big\ndescription: The large ones.\nextends: Client\nwhere: { plan: pro }\n");
        let mut a = agent::Agent::start(&sp.0);
        let save = a.call("propose_patch", json!({ "op": "set_type_description", "type": "Acme", "text": "The first.", "reason": "So people know." })).0;
        assert!(save.contains("E024") && save.contains("A private definition has an error"), "{}", save);
        for text in [save, a.call("summary", json!({})).0, a.call("describe", json!({ "name": "Acme" })).0] {
            closed("a value that doesn't fit", &text);
        }
    }
}

/// Rows written in an entity's own file answer as the same rows in a csv do, by `instances` and by `query`: a kind that
/// doesn't close a field another one does shows what is there, never that it is empty, each picks its own rows also where
/// they look alike without the private value, and no row, view or table of it says that value.
#[test]
#[cfg(feature = "duckdb")]
fn rows_written_in_a_file_answer_as_those_in_a_csv_do() {
    const ROWS: [(&str, &str, &str); 3] = [("p1", "basic", "sam@globex.example"), ("p2", "pro", "priya@acme.example"), ("p3", "pro", "lee@acme.example")];
    for (closed_by, keyed) in [("Vip", true), ("Vip", false), ("Person", true), ("Person", false)] {
        let email = |who: &str| format!("  email: {{ type: string{}, description: Where to write. }}\n", if who == closed_by { ", private: true" } else { "" });
        let fields = format!("properties:\n{}  plan: {{ type: string, description: What they pay for. }}\n{}", if keyed { "  id: { type: string, key: true, description: The id. }\n" } else { "" }, email("Person"));
        let id = |id: &str, after: &str| if keyed { format!("{}{}", id, after) } else { String::new() };
        let inline: String = ROWS.iter().map(|(i, plan, mail)| format!("  - {{ {}plan: {}, email: {} }}\n", id(&format!("id: {}", i), ", "), plan, mail)).collect();
        let csv: String = ROWS.iter().map(|(i, plan, mail)| format!("{}{},{}\n", id(i, ","), plan, mail)).collect();
        let mut answers: Vec<Vec<(String, Json)>> = Vec::new();
        for (rows, data) in [(format!("instances:\n{}", inline), String::new()), (format!("source: {{ connection: files, table: people{} }}\n", id(", key: id", "")), format!("{}plan,email\n{}", id("id,", ""), csv))] {
            let kind = |name: &str, by: &str, more: &str| format!("entity: {}\ndescription: Some of them.\nextends: Person\nwhere: {{ {} }}\n{}", name, by, more);
            let sp = Space::new("alike", &[
                ("ontology.yaml", "name: alike\nformat: 5\nversion: 0.1.0\n"),
                ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
                ("types/person.yaml", &format!("entity: Person\ndescription: Somebody.\n{}{}", fields, rows)),
                ("types/bas.yaml", &kind("Bas", "plan: basic", "")),
                ("types/vip.yaml", &kind("Vip", "plan: pro", &if closed_by == "Vip" { format!("properties:\n{}", email("Vip")) } else { String::new() })),
                ("types/sam.yaml", &kind("Sam", "email: sam@globex.example", "")),
                ("types/pri.yaml", &kind("Pri", "email: priya@acme.example", "")),
                ("data/people.csv", &data),
            ]);
            let mut a = agent::Agent::start(&sp.0);
            let all: Vec<(String, Json)> = both_ways(&mut a, &["Person", "Bas", "Vip", "Sam", "Pri"].map(|k| (k, k)));
            let said = format!("{} {} {:?}", closed_by, keyed, all);
            for (what, rows) in &all {
                let (rows, mails) = (rows.as_array().unwrap(), rows.to_string().matches('@').count());
                let (n, shown) = if what.contains("Person") { (3, false) } else if what.contains("Vip") { (2, false) } else { (1, closed_by == "Vip") };
                assert_eq!((rows.len(), mails), (n, if shown { n } else { 0 }), "{}: {}", what, said);
                assert!(!rows.iter().any(|r| r.as_object().unwrap().values().any(|v| v.is_null())), "{}: {}", what, said);
            }
            // (what DuckDB keeps of a table, its smallest and largest values too, says no more than the rows do)
            for name in ["Person", "Person as written", "Vip", "Pri"] {
                let t = a.call("query", json!({ "sql": format!("select * from pragma_storage_info('lorefile_raw.\"{}\"')", name) })).0;
                assert!(!t.contains("lee@acme.example") && !(name != "Pri" && t.contains("priya@acme.example")), "{}: {}", name, t);
            }
            let t = a.call("query", json!({ "sql": "select table_name, column_name from information_schema.columns" })).0;
            assert!(t.contains("\"Bas\"") && !t.contains("as written"), "{}", t);
            answers.push(all);
        }
        assert_eq!(answers[0], answers[1], "{} {}", closed_by, keyed);
    }
}

/// A space where a private kind picks by what an open one picks by too, its name a part of other words ("Promo",
/// "Professional"), and marks for itself the field that another open kind picks by.
fn beside_a_quiet_kind() -> Space {
    let client = "properties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  tier: { type: string, description: How good. }\n";
    Space::new("words", &[
        ("ontology.yaml", "name: words\nformat: 5\nversion: 0.1.0\n"),
        ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\n{}instances:\n  - {{ id: acme, plan: pro, tier: gold }}\n  - {{ id: globex, plan: basic, tier: tin }}\n", client)),
        ("types/firm.yaml", "# Professional: plan is pro\nentity: Firm\ndescription: Professional services firms. Their plan is pro.\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
        ("types/promo.yaml", "entity: Promo\ndescription: On offer.\nextends: Client\nwhere: { plan: pro }\n"),
        ("types/gold.yaml", "entity: Gold\ndescription: The Gold clients, whose tier is gold.\nextends: Client\nwhere: { tier: gold }\n"),
        ("private/pro.yaml", "entity: Pro\ndescription: The quiet ones.\nextends: Client\nwhere: { plan: pro }\nproperties:\n  tier: { type: string, private: true, description: Theirs. }\n"),
        ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
        ("actions/gift.yaml", "action: gift\ndescription: Give them one.\ninputs: { client: Gold }\n"),
    ])
}

/// A private field whose values, written in the space's file, are numbers and words at once: no answer, warning or reason says
/// one, and the entity and its kinds are there, one that picks by such a number too.
#[cfg(feature = "duckdb")]
#[test]
fn a_private_field_of_numbers_and_words_is_not_said() {
    let fields = |mark: &str| format!("properties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  worth: {{ type: string, {}description: What they may spend. }}\n", mark);
    let rows: String = (0..80).map(|i| format!("  - {{ id: c{:03}, plan: {}, worth: {} }}\n", i, if i % 2 == 1 { "pro" } else { "basic" }, if i == 40 { "ask-priya".to_string() } else { (900_000 + i).to_string() })).collect();
    let picks = (0..30).map(|i| (900_100 + i).to_string()).chain(["ask-priya".into(), "900003".into()]).collect::<Vec<_>>().join(", ");
    for mark in ["private: true, ", "sensitivity: personal, ", ""] {
        let sp = Space::new("mixed", &[
            ("ontology.yaml", "name: mixed\nformat: 5\nversion: 0.1.0\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\n{}instances:\n{}", fields(mark), rows)),
            ("types/pro.yaml", "entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: { plan: pro }\n"),
            ("types/one.yaml", "entity: One\ndescription: The one.\nextends: Client\nwhere: { worth: 900007 }\n"),
            ("types/few.yaml", &format!("entity: Few\ndescription: A few.\nextends: Client\nwhere: {{ worth: [{}] }}\n", picks)),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let mut said = a.call("tables", json!({})).0;
        for (kind, n) in [("Client", 80), ("Pro", 40), ("One", 1), ("Few", 2)] {
            let t = a.call("query", json!({ "sql": format!("select count(*) n from {}", kind) })).0;
            let j: Json = serde_json::from_str(&t).unwrap_or_else(|_| panic!("{} {}: {}", mark, kind, t));
            assert!(j["rows"][0]["n"] == n && j["warnings"].is_null(), "{} {}: {}", mark, kind, j);
            let listed: Json = serde_json::from_str(&a.call("instances", json!({ "type": kind })).0).unwrap();
            assert_eq!(listed["total"], n, "{} {}: {}", mark, kind, listed);
            said += &format!("{}{}", t, listed);
        }
        assert!(mark.is_empty() || !said.contains("ask-priya") && !said.contains("9000"), "{}: {}", mark, said);
    }
}

/// What a kind picks by may read as DuckDB's own words do, and a field DuckDB reads as numbers stays one beside a private
/// field that is text.
#[cfg(feature = "duckdb")]
#[test]
fn what_is_beside_a_private_field_of_numbers_and_words_stays_as_it_is() {
    for picks in ["'Spoke to \"Sam\" to agree the layoffs'", "\"the Smiths' to lose the layoffs\"", "[800000, 'Spoke to \"Sam\" to agree the layoffs', 800001]", "\"the\\0layoffs\""] {
        for worth in ["", "amount: \"6\", worth: on request", "amount: \"6\", worth: \"on\\0request\""] {
            let second = if worth.is_empty() { String::new() } else { format!("  - {{ id: b, plan: pro, {} }}\n", worth) };
            let sp = Space::new("beside", &[
                ("ontology.yaml", "name: beside\nformat: 5\nversion: 0.1.0\n"),
                ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  amount: {{ type: number, description: How much. }}\n  worth: {{ type: string, private: true, description: What they may spend. }}\ninstances:\n  - {{ id: a, plan: pro, amount: 5, worth: 1000 }}\n{}", second)),
                ("types/pro.yaml", "entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: { plan: pro }\n"),
                ("types/acme.yaml", &format!("entity: Acme\ndescription: The one.\nextends: Client\nwhere: {{ worth: {} }}\n", picks)),
            ]);
            let mut a = agent::Agent::start(&sp.0);
            for kind in ["Client", "Pro"] {
                let t = a.call("query", json!({ "sql": format!("select sum(amount) n from {}", kind) })).0;
                let j: Json = serde_json::from_str(&t).unwrap_or_else(|_| panic!("{} {} {}: {}", picks, worth, kind, t));
                assert_eq!(j["rows"][0]["n"], if worth.is_empty() { "5" } else { "11" }, "{} {} {}: {}", picks, worth, kind, j);
                assert!(!t.contains("layoffs") && !t.contains("request"), "{}", t);
            }
            let t = a.call("tables", json!({})).0;
            assert!(!t.contains("layoffs") && !t.contains("request"), "{}", t);
        }
    }
}

/// Beside a private field: rows that write one field in two letter cases keep both values, and an entity may have the
/// name of the table its parent's rows pass through.
#[cfg(feature = "duckdb")]
#[test]
fn names_that_meet_beside_a_private_field_lose_no_row_and_no_value() {
    let fields = "properties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  amount: { type: number, description: How much. }\n  worth: { type: number, private: true, description: What they may spend. }\n";
    for file in ["a_first", "z_last"] {
        let sp = Space::new("meet", &[
            ("ontology.yaml", "name: meet\nformat: 5\nversion: 0.1.0\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\n{}instances:\n  - {{ id: a, plan: pro, amount: 5, worth: 991 }}\n  - {{ id: b, plan: pro, Amount: 3, Worth: 992 }}\n", fields)),
            ("types/pro.yaml", "entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: { plan: pro }\n"),
            (&format!("types/{}.yaml", file), "entity: Client as written\ndescription: A form.\nproperties:\n  id: { type: string, key: true, description: The id. }\ninstances:\n  - { id: form-1 }\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        for kind in ["Client", "Pro"] {
            let t = a.call("query", json!({ "sql": format!("select * from {} order by id", kind) })).0;
            let j: Json = serde_json::from_str(&t).unwrap_or_else(|_| panic!("{} {}: {}", file, kind, t));
            assert_eq!(j["rows"], json!([{ "id": "a", "plan": "pro", "amount": 5, "Amount_1": null }, { "id": "b", "plan": "pro", "amount": null, "Amount_1": 3 }]), "{} {}: {}", file, kind, j);
            assert!(j["warnings"].is_null() && !t.contains("99"), "{}", t);
        }
        let t = a.call("query", json!({ "sql": "select id from \"Client as written\"" })).0;
        assert!(t.contains("form-1"), "{}", t);
    }
}

/// An open kind's own open `where:` is said, whatever a private kind beside it is called or picks by. One by a field the
/// private kind closes in the parent's rows isn't: a check says which kinds a row is, and would say its value with it.
#[test]
fn an_open_kinds_open_where_is_said_beside_a_private_kind() {
    let sp = beside_a_quiet_kind();
    let mut a = agent::Agent::start(&sp.0);
    let notes = a.call("validate", json!({ "action": "call", "inputs": { "client": "acme" } })).0;
    for said in ["was checked as a Promo (a kind of Client), because plan is pro\"", "was checked as a Gold (a kind of Client), because a private field has a certain value\"", "was checked as a (private) (a kind of Client), because (private)\""] {
        assert!(notes.contains(said), "{}: {}", said, notes);
    }
    for (kind, by) in [("Promo", json!({ "plan": "pro" })), ("Gold", json!({ "(private)": "(private)" }))] {
        let d: Json = serde_json::from_str(&a.call("describe", json!({ "name": kind })).0).unwrap();
        assert_eq!(d["where"], by, "{}", d);
    }
    let refused = a.call("validate", json!({ "action": "gift", "inputs": { "client": "globex" } })).0;
    assert!(refused.contains("globex is a Client that isn't one") && !refused.contains("tin"), "{}", refused);
}

/// A person's own words are never taken for what a kind picks by: an export is written where a description or a comment
/// says what a private kind's `where:` says, or an open one's by a field a private kind marks.
#[test]
fn an_export_is_written_where_a_persons_words_say_what_a_kind_picks_by() {
    let sp = beside_a_quiet_kind();
    let tar = sp.0.with_extension("tar");
    let (ok, o, e) = run(&["export", "--dir", sp.0.to_str().unwrap(), "--to", tar.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&fs::read(&tar).unwrap_or_default()).to_string();
    let _ = fs::remove_file(&tar);
    assert!(ok, "{}{}", o, e);
    for said in ["# Professional: plan is pro", "Professional services firms. Their plan is pro.", "The Gold clients, whose tier is gold.", "where: { tier: gold }"] {
        assert!(text.contains(said), "{}: {}", said, text);
    }
}

/// W152 says a marked field once, however many kinds have it from their parent.
#[test]
fn a_marked_field_is_said_once_however_many_kinds_have_it() {
    let kind = |i: usize| (format!("types/k{}.yaml", i), format!("entity: K{}\ndescription: Some.\nextends: Person\nwhere: {{ plan: k{} }}\n", i, i));
    let person = "entity: Person\ndescription: Somebody.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: The plan. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\ninstances:\n  - { id: p1, plan: k1, email: priya@acme.example }\n";
    let sp = Space::new("once", &[("ontology.yaml", "name: once\nformat: 5\nversion: 0.1.0\n"), ("types/person.yaml", person)]);
    (0..3).map(kind).for_each(|(f, t)| sp.write(&f, &t));
    assert!(coded(&sp.0, "W152").iter().any(|m| m.starts_with("Person's inline rows hold values of `email`, marked personal")), "{:?}", coded(&sp.0, "W152"));
}

/// What a private `where:` says isn't said of kinds a save brings either, which nobody knows from before it: the warning
/// that two of them pick the same rows, as an AI that may suggest reads it back.
#[test]
fn a_save_says_nothing_of_a_private_where_its_new_kinds_take_over() {
    for (on_client, on_acme) in [(", private: true", ""), ("", "properties:\n  email: { type: string, private: true, description: Where to write. }\n")] {
        let sp = Space::new("saved", &[
            ("ontology.yaml", "name: saved\nformat: 5\nversion: 0.1.0\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  email: {{ type: string{}, description: Where to write. }}\n", on_client)),
            ("types/acme.yaml", &format!("entity: Acme\ndescription: The one.\nextends: Client\nwhere: {{ email: priya@acme.example }}\n{}", on_acme)),
            ("types/promo.yaml", "entity: Promo\ndescription: On offer.\nextends: Client\nwhere: { plan: pro }\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let new = "entities:\n  - { entity: One, description: One of them., extends: Acme, where: { plan: pro } }\n  - { entity: Two, description: Another., extends: Acme, where: { plan: pro } }\n";
        let t = a.call("propose_change", json!({ "file": "types/new.yaml", "content": new, "reason": "two plans" })).0;
        assert!(t.contains("both pick Client's rows where a private field has a certain value and plan is pro: a row can be both"), "{}", t);
        assert!(!t.contains("priya@acme.example"), "{}", t);
        let t = a.call("list", json!({ "kind": "proposals" })).0;
        assert!(!t.contains("priya@acme.example"), "{}", t);
        // nor does the list of what a save changed, where a kind that was here becomes one of Acme
        let moved = a.call("propose_bundle", json!({ "files": [{ "file": "types/promo.yaml", "content": "entity: Promo\ndescription: On offer.\nextends: Acme\nwhere: { plan: pro }\n" }], "summary": "offers", "reason": "offers are for Acme" })).0;
        assert!(moved.contains("\"changelist\"") && moved.contains("where a private field has a certain value") && !moved.contains("priya@acme"), "{}", moved);
        // nor does what an app is given of what waits
        let waits = lorefile::Space::load(&sp.0).unwrap().proposals().unwrap();
        // (one that touches a private definition is held back whole)
        assert!(waits.len() == 2 && waits.iter().all(|w| w.detail["held_back"] == true || w.detail.to_string().contains("a private field has a certain value")), "{:?}", waits);
        assert!(!format!("{:?}", waits).contains("priya@acme.example"), "{:?}", waits);
    }
}

/// Many kinds under one parent are read in about the time of as many entities without one: what they mark and keep
/// private is worked out once, not by each of them over all the others. (Worked out by each, these took 10 and 20
/// seconds where they take 2: the limit leaves a slow computer room, and not that.)
#[test]
fn many_kinds_under_one_parent_are_read_in_good_time() {
    let space = |n: usize, mark: &str, kind: &dyn Fn(usize) -> String| {
        let client = format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  email: {{ type: string{}, description: Where to write. }}\n", mark);
        let kinds: String = (0..n).map(|i| format!("  - {{ entity: K{}, description: Some., {} }}\n", i, kind(i))).collect();
        Space::new("many", &[("ontology.yaml", "name: many\nformat: 5\nversion: 0.1.0\n"), ("types/client.yaml", &client), ("types/kinds.yaml", &format!("entities:\n{}", kinds))])
    };
    let alone = |_: usize| "properties: { id: { type: string, key: true, description: The id. } }".to_string();
    let by = |field: &'static str| move |i: usize| format!("extends: Client, where: {{ {}: v{} }}", field, i);
    // the first question an AI asks, of kinds picked by a private field
    let first = |sp: Space| {
        let began = Instant::now();
        assert!(agent::Agent::start(&sp.0).call("describe", json!({ "name": "K5" })).0.contains("\"K5\""));
        began.elapsed()
    };
    let (few, many) = (first(space(600, "", &alone)), first(space(600, ", private: true", &by("email"))));
    assert!(many < few * 3 + Duration::from_secs(3), "{:?}, and {:?} without a parent", many, few);
    // and `validate`, with nothing private
    let checked = |sp: Space| {
        let began = Instant::now();
        assert!(run(&["validate", "--no-examples", "--dir", sp.0.to_str().unwrap()]).0);
        began.elapsed()
    };
    let (few, many) = (checked(space(900, "", &alone)), checked(space(900, "", &by("plan"))));
    assert!(many < few * 3 + Duration::from_secs(3), "{:?}, and {:?} without a parent", many, few);
}

/// A row that isn't of the kind an action takes: what it is instead is said, a personal or restricted value masked.
#[test]
fn a_row_that_is_not_of_the_kind_is_said_without_its_marked_value() {
    for (on_client, on_acme) in [(", sensitivity: personal", ""), ("", ", sensitivity: personal"), ("", ", sensitivity: restricted")] {
        let fields = |mark: &str| format!("properties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  email: {{ type: string{}, description: Where to write. }}\n", mark);
        let sp = Space::new("notkind", &[
            ("ontology.yaml", "name: notkind\nformat: 5\nversion: 0.1.0\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\n{}instances:\n  - {{ id: acme, plan: pro, email: priya@acme.example }}\n  - {{ id: globex, plan: basic, email: sam@globex.example }}\n", fields(on_client))),
            ("types/acme.yaml", &format!("entity: Acme\ndescription: The one.\nextends: Client\nwhere: {{ plan: pro, email: priya@acme.example }}\nproperties:\n  email: {{ type: string{}, description: Theirs. }}\n", on_acme)),
            ("actions/greet.yaml", "action: greet\ndescription: Greet them.\ninputs: { client: Acme }\n"),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        let refused = a.call("validate", json!({ "action": "greet", "inputs": { "client": "globex" } })).0;
        assert!(refused.contains("`client` needs an Acme; globex is a Client whose plan is basic and email is •••"), "{}", refused);
        // and those rows, written in the parent's file, leave without the value a kind marks
        let out = sp.0.join("out");
        let (ok, o, e) = run(&["export", "--ossie", "--out", out.to_str().unwrap(), "--dir", sp.0.to_str().unwrap()]);
        assert!(ok, "{}{}", o, e);
        let mut texts: Vec<String> = fs::read_dir(&out).unwrap().map(|f| fs::read_to_string(f.unwrap().path()).unwrap()).collect();
        if cfg!(feature = "rdf") {
            texts.push(run(&["export", "--rdf", "--dir", sp.0.to_str().unwrap()]).1);
        }
        assert!(texts.iter().any(|t| t.contains("globex")) && !texts.iter().any(|t| t.contains("sam@globex.example")), "{}", texts.join("\n"));
        assert!(coded(&sp.0, "W152").iter().any(|m| m.starts_with("Client's inline rows hold values of `email`")), "{:?}", coded(&sp.0, "W152"));
    }
}

/// A marked field read from inside a JSON column: what holds it a second time is as closed as it is. Those are the column
/// itself and a field read from a part around it, in the entity's rows, a kind's, a parent's over its kinds and a
/// link's. A field read from elsewhere in that column shows.
#[test]
#[cfg(feature = "duckdb")]
fn the_json_around_a_marked_field_is_as_closed_as_the_field() {
    let json_row = "\"{\"\"contact\"\": {\"\"email\"\": \"\"priya@acme.example\"\"}, \"\"plan\"\": \"\"pro\"\"}\"";
    for mark in ["sensitivity: personal", "private: true"] {
        let sp = Space::new("json", &[
            ("ontology.yaml", "name: json\nformat: 5\nversion: 0.1.0\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
            ("types/client.yaml", &format!("entity: Client\ndescription: Who buys.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  plan: {{ type: string, description: What they pay for. }}\n  contact: {{ type: string, description: How to reach them. }}\n  email: {{ type: string, {}, description: Where to write. }}\nsource: {{ connection: files, table: clients, key: id, columns: {{ plan: metadata.plan, contact: metadata.contact, email: metadata.contact.email }} }}\n", mark)),
            ("types/pro.yaml", "entity: Pro\ndescription: On the large plan.\nextends: Client\nwhere: { plan: pro }\n"),
            // (the column is a field of its own here)
            ("types/lead.yaml", &format!("entity: Lead\ndescription: Who may buy.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\n  metadata: {{ type: string, description: As it came. }}\n  email: {{ type: string, {}, description: Where to write. }}\nsource: {{ connection: files, table: clients, key: id, columns: {{ email: metadata.contact.email }} }}\n", mark)),
            ("types/party.yaml", "entity: Party\ndescription: Anybody.\nrows: kinds\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
            ("types/person.yaml", &format!("entity: Person\ndescription: Somebody.\nextends: Party\nproperties:\n  email: {{ type: string, {}, description: Where to write. }}\nsource: {{ connection: files, table: clients, key: id, columns: {{ email: metadata.contact.email }} }}\n", mark)),
            ("relationships/knows.yaml", &format!("relationship: knows\nfrom: Client\nto: Client\ncardinality: many-to-many\ndescription: Who knows whom.\nproperties:\n  email: {{ type: string, {}, description: How. }}\nsource: {{ connection: files, table: knows, from_key: a, to_key: b, columns: {{ email: metadata.contact.email }} }}\n", mark)),
            ("actions/call.yaml", "action: call\ndescription: Call them.\ninputs: { client: Client }\n"),
            ("data/clients.csv", &format!("id,metadata\nacme,{}\n", json_row)),
            ("data/knows.csv", &format!("a,b,metadata\nacme,acme,{}\n", json_row)),
        ]);
        let mut a = agent::Agent::start(&sp.0);
        for (what, rows) in both_ways(&mut a, &[("Client", "Client"), ("Pro", "Pro"), ("Lead", "Lead"), ("Party", "Party"), ("Person", "Person"), ("Client.knows", "knows")]) {
            assert!(!rows.to_string().contains("priya"), "{} {}: {}", mark, what, rows);
            assert!(!(what.ends_with("Client") || what.ends_with("Pro")) || rows[0]["plan"] == "pro", "{} {}: {}", mark, what, rows);
        }
        shows_its_row_without(&mut a, mark, "priya@acme.example");
    }
}

/// DuckDB's own words repeat the row it couldn't read, and a guardrail's SQL can ask it to repeat a value. Neither is
/// in an answer: of a row, its line, its column and what is wrong with it are said, the column only where it isn't
/// private, and a file as the space says it, never from the top of the disk.
#[test]
#[cfg(feature = "duckdb")]
fn an_error_never_repeats_a_row() {
    let rows = "1,pro,a@b.example\n".repeat(21_000);
    let sp = Space::new("words", &[
        ("ontology.yaml", "name: words\nformat: 5\nversion: 0.1.0\n"),
        ("sources/files.yaml", "sources:\n  - { connection: files, kind: csv, path: data, description: Ours. }\n  - { connection: pq, kind: parquet, path: data, description: Ours. }\n"),
        ("types/day.yaml", "entity: Day\ndescription: A day's rows.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Who. }\nsource: { connection: files, table: days, key: id }\n"),
        ("types/wide.yaml", "entity: Wide\ndescription: One row is too long.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: wide, key: id }\n"),
        ("types/odd.yaml", "entity: Odd\ndescription: Not UTF-8.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: odd, key: id }\n"),
        ("types/part.yaml", "entity: Part\ndescription: Two files of other types.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, description: Who. }\nsource: { connection: pq, table: \"part_*.parquet\", key: id }\n"),
        ("types/note.yaml", "entity: Note\ndescription: A note.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Who. }\nsource: { connection: files, table: notes, key: id }\n"),
        ("constraints/c.yaml", "constraints:\n  - { id: N-001, name: one, applies_to: Note, severity: block, rationale: r, rule: 'true', sql: \"select error(upper(email)) from Note where id <> {{note.id}}\" }\n  - { id: N-002, name: two, applies_to: Note, severity: block, rationale: r, rule: 'true', sql: \"select nosuch from Note where id = {{note.id}}\" }\n"),
        ("types/sum.yaml", "entity: Sum\ndescription: What they pay.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  worth: { type: integer, private: true, description: What they are worth. }\nsource: { connection: files, table: sums, key: id, columns: { worth: MOONLIGHT } }\n"),
        ("types/open.yaml", "entity: Open\ndescription: The same, open to all.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, description: Who. }\nsource: { connection: files, table: notes, key: id }\n"),
        ("types/pair.yaml", "entity: Pair\ndescription: Two files with other columns.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  worth: { type: string, private: true, description: What they are worth. }\nsource: { connection: files, table: \"pair_*.csv\", key: id, columns: { worth: MOONLIGHT } }\n"),
        ("data/pair_1.csv", "id,plan,MOONLIGHT\n1,pro,7\n"),
        ("data/pair_2.csv", "id\n2\n"),
        // (its file has no `plan` to pick by, and DuckDB says which column it does have)
        ("types/sole.yaml", "entity: Sole\ndescription: One column.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  plan: { type: string, description: What they pay for. }\n  worth: { type: string, private: true, description: What they are worth. }\nsource: { connection: files, table: sole, key: id, columns: { worth: MOONLIGHT } }\n"),
        ("types/some.yaml", "entity: Some\ndescription: Some of them.\nextends: Sole\nwhere: { plan: pro }\n"),
        ("data/sole.csv", "MOONLIGHT\n7\n"),
        ("types/gone.yaml", "entity: Gone\ndescription: No file.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: gone, key: id }\n"),
        ("constraints/s.yaml", "constraints:\n  - { id: S-001, name: one, applies_to: Note, severity: block, rationale: r, rule: 'true', sql: \"select * from Sum where 'x' <> {{note.id}} order by 1 desc\" }\n  - { id: S-002, name: two, applies_to: Note, severity: block, rationale: r, rule: 'true', sql: \"select none from Sum where 'x' = {{note.id}}\" }\n"),
        ("actions/send.yaml", "action: send\ndescription: Write to them.\ninputs: { note: Note }\n"),
        ("data/days.csv", &format!("id,plan,email\n{}x-9,pro,priya@acme.example\n", rows)),
        ("data/wide.csv", &format!("id,plan,email\n{}2,pro,priya@acme.example,more\n", rows)),
        ("data/sums.csv", &format!("id,MOONLIGHT\n{}2,priya@acme.example\n", "1,7\n".repeat(21_000))),
        ("data/notes.csv", "id,email\nn1,sam@globex.example\nn2,priya@acme.example\n"),
    ]);
    fs::write(sp.0.join("data/odd.csv"), b"id,email\n1,priya@acme.example\n2,caf\xc3\n").unwrap();
    let c = duckdb::Connection::open_in_memory().unwrap();
    for (n, email) in [(1, "7"), (2, "'priya@acme.example'")] {
        c.execute_batch(&format!("COPY (SELECT '{}' AS id, {} AS email) TO '{}' (FORMAT parquet)", n, email, sp.0.join(format!("data/part_{}.parquet", n)).display())).unwrap();
    }
    let mut a = agent::Agent::start(&sp.0);
    let top = fs::canonicalize(&sp.0).unwrap().display().to_string();
    let mut ask = |tool: &str, args: Json| {
        let r = a.rpc("tools/call", json!({ "name": tool, "arguments": args })).to_string();
        // (`tables` lists where each view reads, which is no error)
        let small = if tool == "tables" { parsed(&serde_json::from_str(&r).unwrap())["skipped"].to_string() } else { r.clone() }.to_lowercase();
        for no in ["priya", "moonlight", "worth", &top.to_lowercase(), "stack trace"] {
            assert!(!small.contains(no) || (no == &top.to_lowercase() && tool == "instances"), "{} {}: {}: {}", tool, args, no, r);
        }
        r
    };
    let day = ask("query", json!({ "sql": "select max(id) from Day" }));
    assert!(day.contains("line 21002 of days.csv can't be read: `id` there isn't a whole number, as it is above"), "{}", day);
    let wide = ask("query", json!({ "sql": "select max(id) from Wide" }));
    assert!(wide.contains("line 21002 of wide.csv can't be read: it has 4 columns, and the file has 3"), "{}", wide);
    let part = ask("query", json!({ "sql": "select max(email) from Part" }));
    assert!(part.contains("failed to cast column") && part.contains("part_2.parquet"), "{}", part);
    ask("instances", json!({ "type": "Part" }));
    let tables = ask("tables", json!({}));
    assert!(tables.contains("the file isn't UTF-8 text") && tables.contains("not found: data/gone.csv"), "{}", tables);
    assert!(parsed(&serde_json::from_str(&tables).unwrap())["skipped"]["Some"].as_str().is_some_and(|w| w.ends_with("Referenced column \"plan\" not found in FROM clause!")), "{}", tables);
    ask("query", json!({ "sql": "select max(id) from Sum" }));
    // of two files of one pattern, which columns differ, but for the private one
    let pair = ask("query", json!({ "sql": "select max(id) from Pair" }));
    assert!(pair.contains("`data/pair_2.csv` doesn't have the columns of `data/pair_1.csv`: `plan` isn't there, one that isn't named here differs"), "{}", pair);
    // a cast asked for in the statement, of a field that is open to all: what is wrong, never the value
    for (cast, want) in [("date", "(YYYY-MM-DD)"), ("integer", "INT32"), ("integer[]", "INTEGER[]"), ("decimal(4,1)", "DECIMAL(4,1)")] {
        let r = ask("query", json!({ "sql": format!("select cast(email as {}) from Open where id = 'n2'", cast) }));
        assert!(r.contains("Conversion Error") && r.contains(want), "{}: {}", cast, r);
    }
    // what it says of the statement stays: whoever wrote it needs that
    let check = ask("validate", json!({ "action": "send", "inputs": { "note": "n1" } }));
    assert!(check.contains("Invalid Input Error. What it is about isn't repeated here") && check.contains("nosuch") && check.contains("sums.csv can't be read: a value there isn't a whole number"), "{}", check);
    let own = ask("query", json!({ "sql": "select nosuch from Note" }));
    assert!(own.contains("nosuch"), "{}", own);
}

/// A pattern stands for many files: where it is shown, it is as it was written, and the answer has all its parts.
#[test]
#[cfg(feature = "duckdb")]
fn a_pattern_is_shown_as_it_was_written() {
    let sp = Space::new("written", &[
        ("ontology.yaml", "name: written\nformat: 5\nversion: 0.1.0\n"),
        ("sources/files.yaml", "sources:\n  - { connection: pq, kind: parquet, path: data, description: Ours. }\n  - { connection: files, kind: csv, path: data, description: Ours. }\n"),
        ("types/event.yaml", "entity: Event\ndescription: What happened.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: pq, table: \"events/*.parquet\", key: id }\n"),
        ("types/day.yaml", "entity: Day\ndescription: A day's rows.\nproperties:\n  id: { type: string, key: true, description: The id. }\nsource: { connection: files, table: \"day_*.csv\", key: id }\n"),
        ("data/events/none.txt", ""),
    ]);
    let c = duckdb::Connection::open_in_memory().unwrap();
    for n in 0..300 {
        c.execute_batch(&format!("COPY (SELECT '{}' AS id) TO '{}' (FORMAT parquet)", n, sp.0.join(format!("data/events/part_{}.parquet", n)).display())).unwrap();
        sp.write(&format!("data/day_{}.csv", n), &format!("id\n{}\n", n));
    }
    let r = mcp(&sp.0, false, &[("where_is", json!({ "type": "Event" })), ("tables", json!({}))]);
    let (at, seen) = (parsed(&r[0]), parsed(&r[1]));
    let path = at["path"].as_str().unwrap();
    assert!(path.starts_with("read_parquet('") && path.ends_with("*.parquet')") && !path.contains("part_"), "{}", path);
    assert_eq!((&at["row_count"], at["sql"].is_string(), at["recipe"].is_object()), (&json!(300), true, true), "{}", at);
    let sources: Vec<&str> = seen["views"].as_array().unwrap().iter().map(|v| v["source"].as_str().unwrap()).collect();
    assert!(sources.iter().any(|s| s.starts_with("read_csv('") && s.ends_with("day_*.csv', header = true)")) && !sources.iter().any(|s| s.contains("day_1")), "{:?}", sources);
}

/// What a pattern matches and no row comes from is said: with the rows of a query that asks the entity, and when it is
/// checked and so when it is saved. How many, and never where a link leads. A pattern that reads all it matches, and
/// finds something, has nothing said of it.
#[test]
#[cfg(all(unix, feature = "duckdb"))]
fn a_pattern_says_what_it_passes_over() {
    use std::os::unix::fs::symlink;
    let entity = |name: &str, table: &str| format!("entity: {}\ndescription: A day's rows.\nproperties:\n  id: {{ type: string, key: true, description: The id. }}\nsource: {{ connection: files, table: \"{}\", key: id }}\n", name, table);
    let base = Space::new("passed", &[
        ("shop/ontology.yaml", "name: passed\nformat: 5\nversion: 0.1.0\n"),
        ("shop/sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: Ours.\n"),
        ("shop/types/day.yaml", &entity("Day", "day_*.csv")),
        ("shop/types/late.yaml", "entity: LateDay\ndescription: Those marked late.\nextends: Day\nwhere: { id: L-1 }\n"),
        ("shop/types/any.yaml", &entity("Any", "*ay_*.csv")),
        ("shop/types/more.yaml", &entity("More", "**/more_*.csv")),
        ("shop/types/gone.yaml", &entity("Gone", "gone_*.csv")),
        ("shop/types/none.yaml", &entity("Nothing", "none_*.csv")),
        ("shop/data/day_1.csv", "id\nL-1\n"),
        ("shop/data/.day_2.csv", "id\nhidden\n"),
        ("shop/data/deep/more_1.csv", "id\nmore\n"),
        ("shop/data/.kept/more_2.csv", "id\nhidden\n"),
        ("out-there/far-away.csv", "id\nfar\n"),
    ]);
    let shop = base.0.join("shop");
    for name in ["day_3.csv", "day_4.csv", "gone_1.csv"] {
        symlink(base.0.join("out-there/far-away.csv"), shop.join("data").join(name)).unwrap();
    }
    let said = |entity: &str| {
        let r = parsed(&mcp(&shop, false, &[("query", json!({ "sql": format!("select * from \"{}\"", entity) }))])[0]);
        let about: Vec<String> = r["warnings"].as_array().cloned().unwrap_or_default().iter().map(|w| w.as_str().unwrap().to_string()).filter(|w| w.contains("passes over") && !w.contains("could not be attached")).collect();
        (r["rows"].as_array().map(|x| x.len()), about)
    };
    let links = "source `files` passes over 2 links that lead outside the space's folder or to a hidden file that `data/day_*.csv` matches";
    for (entity, rows, want) in [
        ("Day", 1, Some(links)),
        ("LateDay", 1, Some(links)),
        ("Any", 1, Some("source `files` passes over 2 links that lead outside the space's folder or to a hidden file and 1 file whose name starts with a dot that `data/*ay_*.csv` matches")),
        ("More", 1, None),
    ] {
        let (n, about) = said(entity);
        assert_eq!((n, about.len()), (Some(rows), usize::from(want.is_some())), "{}: {:?}", entity, about);
        assert!(want.is_none_or(|w| about[0].starts_with(&format!("{}: {}", entity, w))), "{:?}", about);
    }
    let found = |code: &str| -> Vec<String> { coded(&shop, code) };
    let w132 = found("W132");
    assert!(w132.len() == 3 && w132.iter().any(|m| m.contains("type `Day`: ") && m.contains(links)) && w132.iter().any(|m| m.contains("`Any`")) && w132.iter().any(|m| m.contains("`Gone`") && m.contains("1 link that leads")), "{:?}", w132);
    let w106 = found("W106");
    assert!(w106.len() == 1 && w106[0].contains("`Nothing`"), "a pattern that finds a file has its file: {:?}", w106);
    // (and in the answer of the query, which the entity without a view is in too)
    let all = format!("{:?}{:?}", mcp(&shop, false, &[("query", json!({ "sql": "select * from \"Day\"" })), ("where_is", json!({ "type": "Gone" })), ("validate", json!({}))]), w132);
    assert!(!all.contains("far-away") && !all.contains("out-there"), "{}", all);
}

#[test]
fn a_bindings_key_is_one_of_its_fields_and_the_copied_query_takes_a_safe_placeholder() {
    // S4: the recipe an agent copies once put the raw key after `:`, so SQL could ride along
    let sp = Space::new("key", &[
        ("ontology.yaml", "name: key\nformat: 5\nversion: 0.1.0\n"),
        ("sources/wh.yaml", "connection: wh\nkind: postgres\ndescription: The warehouse.\n"),
        ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: orders, key: \"order_id = 1; drop table orders; --\" }\n"),
        ("types/line.yaml", "entity: Line\ndescription: One line.\nproperties:\n  Line_ID: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: lines, key: Line_ID }\n"),
        // the key named by its column (`columns:`), or by the field in another case: both fine
        ("types/quote.yaml", "entity: Quote\ndescription: One quote.\nproperties:\n  quote_id: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: quotes, key: QUOTE_NO, columns: { quote_id: QUOTE_NO } }\n"),
        ("types/deal.yaml", "entity: Deal\ndescription: One deal.\nproperties:\n  deal_id: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: deals, key: DEAL_ID }\n"),
        ("types/lost.yaml", "entity: Lost\ndescription: A key that names nothing.\nproperties:\n  lost_id: { type: string, key: true, description: The id. }\nsource: { connection: wh, table: lost, key: no_such_column }\n"),
    ]);
    let e = coded(&sp.0, "E029");
    assert_eq!(e.len(), 2, "{:?}", e);
    assert!(e.iter().any(|m| m.contains("`key: order_id = 1; drop table orders; --`, which is neither one of its fields nor a column")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("type `Lost`")), "{:?}", e);
    let w = cli(&sp.0, &["where", "Order"]);
    let q = w["recipe"]["query"].as_str().unwrap_or("").to_string();
    let placeholder = q.rsplit(':').next().unwrap_or("");
    assert!(!placeholder.is_empty() && placeholder.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{}", q);
    assert!(!q.contains("; drop") || q.find("; drop") < q.find(" = :"), "nothing rides along after the placeholder: {}", q);
    // a plain key keeps its name; one with capitals is lowered for the placeholder only
    let w = cli(&sp.0, &["where", "Line"]);
    assert_eq!(w["recipe"]["query"], "select * from lines where \"Line_ID\" = :line_id", "{}", w);
}

#[test]
fn a_password_in_a_sources_server_or_path_is_masked_wherever_it_is_shown() {
    // S5: `server` and `path` were shown whole; a password in them is masked everywhere they are
    // shown, and validate says where one is (W130)
    const SRV: &str = "Srv-Pa55word-x1";
    const PTH: &str = "Path-Pa55word-y2";
    const MCPW: &str = "Mcp-Pa55word-z3";
    let sp = Space::new("mask", &[
        ("ontology.yaml", "name: mask\nformat: 5\nversion: 0.1.0\n"),
        ("sources/pg.yaml", &format!("connection: pg\nkind: postgres\nserver: postgres://app:{}@db.example.com:5432/prod\ndescription: The warehouse.\n", SRV)),
        ("sources/lake.yaml", &format!("connection: lake\nkind: s3\npath: s3://reader:{}@bucket/events\ndescription: The lake.\n", PTH)),
        ("sources/crm.yaml", &format!("connection: crm\nkind: mcp\nserver: https://bot:{}@crm.example/mcp\ndescription: The CRM.\n", MCPW)),
        ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\nsource: { connection: pg, table: orders, key: order_id }\n"),
        ("types/event.yaml", "entity: Event\ndescription: One event.\nproperties:\n  event_id: { type: string, key: true, description: The id. }\nsource: { connection: lake, table: events, key: event_id }\n"),
        ("types/lead.yaml", "entity: Lead\ndescription: A lead.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\nsource: { connection: crm, tool: list_leads, key: lead_id }\n"),
    ]);
    let hidden = |what: &str, s: &str| assert!(!s.contains(SRV) && !s.contains(PTH) && !s.contains(MCPW), "{} shows a password: {}", what, s);
    let w = coded(&sp.0, "W130");
    assert_eq!(w.len(), 3, "{:?}", w);
    assert!(w.iter().any(|m| m.contains("source `pg`: `server`")) && w.iter().any(|m| m.contains("source `lake`: `path`")), "{:?}", w);
    for m in &w {
        hidden("W130", m);
    }
    let d = cli(&sp.0, &["describe", "pg"]);
    assert_eq!(d["server"], "postgres://app:***@db.example.com:5432/prod", "{}", d);
    assert_eq!(cli(&sp.0, &["describe", "lake"])["path"], "s3://reader:***@bucket/events");
    // the page, the API, the exports
    let _srv = serve(&sp.0, 7407, &["--allow-edit", "--no-history"]);
    // `/api/tables` needs the `duckdb` feature (tests/README.md)
    for path in ["/api/summary", "/api/list?kind=source&limit=100", "/api/describe?name=pg", "/api/describe?name=lake", "/api/describe?name=crm", "/api/where?name=Order", "/api/where?name=Event", "/api/where?name=Lead", "/api/tables", "/api/plane", "/api/export?format=ossie", "/api/export?format=turtle", "/api/export?format=jsonld"].into_iter().filter(|p| cfg!(feature = "duckdb") || *p != "/api/tables") {
        let (status, body) = http(7407, "GET", path, None);
        assert!(status == 200 || (status == 400 && path.contains("format=")), "{} {}", path, status);
        hidden(path, &body);
    }
    let (_, q) = http(7407, "POST", "/api/query", Some(&json!({ "sql": "select connection, server, path from sources" })));
    hidden("SQL sources", &q);
    if !q.contains("without the `duckdb` feature") {
        assert!(q.contains("app:***@db.example.com"), "{}", q);
    }
    // MCP and the CLI
    let r = mcp(&sp.0, false, &[
        ("summary", json!({})),
        ("describe", json!({ "name": "pg" })),
        ("describe", json!({ "name": "crm" })),
        ("where_is", json!({ "type": "Lead" })),
        ("where_is", json!({ "type": "Event" })),
        ("list", json!({ "kind": "source" })),
        ("query", json!({ "sql": "select * from sources" })),
    ]);
    for reply in &r {
        hidden("MCP", &reply.to_string());
    }
    for args in [vec!["describe", "pg"], vec!["summary"], vec!["validate"], vec!["export", "--ossie"], vec!["export", "--rdf"]] {
        let mut a: Vec<&str> = args.clone();
        a.extend(["--no-examples", "--dir", sp.0.to_str().unwrap()]);
        let (_, out, err) = run(&a);
        hidden(&format!("{:?}", args), &(out + &err));
    }
    // a review of an agent's change to the server shows neither the old password nor the new one
    let next = format!("connection: pg\nkind: postgres\nserver: postgres://app:{}-new@db2.example.com:5432/prod\ndescription: The warehouse.\n", SRV);
    let r = mcp(&sp.0, false, &[("propose_change", json!({ "file": "sources/pg.yaml", "content": next, "reason": "moved" }))]);
    let id = text(&r[0]).split("queued for review as ").nth(1).and_then(|t| t.split([':', ' ', ',']).next()).map(|s| s.to_string()).unwrap_or_else(|| panic!("{}", text(&r[0])));
    let (status, review) = http(7407, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!(status, 200, "{}", review);
    hidden("the review", &review);
    assert!(review.contains("db2.example.com") && review.contains("app:***@db2.example.com"), "the change itself is shown: {}", review);
}
