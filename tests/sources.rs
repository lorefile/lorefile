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
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.push("--allow-edit");
    }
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
