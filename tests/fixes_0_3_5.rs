//! The 0.3.5 release review's fixes, through the real binary:
//! - B1: a space (or a base it uses, or a graph) in a newer format is refused in E019's one
//!   sentence on every read, check, save and import, never answered from;
//! - B2: every spelling format 4 added marks the space, the ones a compiled space has lost too;
//! - S5, S6: a conversion's `divide_by` and the keys Lorefile doesn't read where it reads by hand;
//! - S7: the format raise sets the manifest's own `format:` key, never a line that looks like it.

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-fix035-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap()
}

fn said(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn diags(dir: &Path) -> Vec<Json> {
    let o = run(dir, &["--json", "validate"]);
    serde_json::from_slice::<Json>(&o.stdout).unwrap_or_else(|_| panic!("{}", said(&o)))["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(dir: &Path, code: &str) -> Vec<String> {
    diags(dir).into_iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

/// MCP over stdio: each call's text and whether it was an error.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<(String, bool)> {
    use std::io::Write;
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = bin().args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| {
            let j: Json = serde_json::from_str(l).unwrap();
            (j["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), j["result"]["isError"].as_bool().unwrap_or(false))
        })
        .collect()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

/// One page request: (status, body).
fn page(port: u16, method: &str, path: &str, body: &Json) -> (u16, Json) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    let text = if method == "GET" { String::new() } else { body.to_string() };
    let req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nOrigin: http://127.0.0.1:{}\r\nX-Lorefile-Me: Priya\r\n\r\n{}", method, path, port, text.len(), port, text);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut r) = (String::new(), rest);
        while let Some((size, after)) = r.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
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
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

const ORDER: &str = "type: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  status: { type: string, description: Where it is. }\n";
const REFUND: &str = "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\n";
const PAID: &str = "constraints:\n  - { id: OR-002, name: Paid first, applies_to: Order, rule: order.status == \"paid\", severity: block, rationale: Only a paid order is refunded. }\n";
const NEWER: &str = "needs a newer Lorefile (format 5)";

/// A space that says `format: 5`, with a rule in a file holding a key 0.3.5 doesn't know.
fn format_5(dir: &Path) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 5\n"),
            ("types/order.yaml", ORDER),
            ("actions/refund.yaml", REFUND),
            ("constraints/paid.yaml", PAID),
            ("constraints/shipped.yaml", "constraints:\n  - { id: OR-010, name: Not shipped, applies_to: Order, rule: order.status != \"shipped\", severity: block, rationale: A shipped order comes back first., extra: { from: format 5 } }\n"),
        ],
    );
}

fn files_of(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in walk(dir) {
        let rel = e.strip_prefix(dir).unwrap().to_string_lossy().to_string();
        if rel.starts_with(".lorefile") {
            continue;
        }
        out.push((rel, fs::read_to_string(&e).unwrap_or_default()));
    }
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

// ---------------- B1: a newer space is refused everywhere ----------------

#[test]
fn b1_a_newer_space_is_refused_by_every_cli_command_but_validate() {
    let dir = scratch("b1-cli");
    format_5(&dir);
    let v = run(&dir, &["validate"]);
    assert!(!v.status.success() && said(&v).contains("E019") && said(&v).contains(NEWER), "{}", said(&v));
    let order = r#"order={"order_id":"O1","status":"paid"}"#;
    for args in [&["check", "refund_order", order][..], &["describe", "Order"], &["summary"], &["search", "order"], &["rules", "Order"], &["export", "--ossie"], &["--json", "check", "refund_order", order]] {
        let o = run(&dir, args);
        assert!(!o.status.success() && said(&o).contains(NEWER), "{:?} answered:\n{}", args, said(&o));
        assert!(!said(&o).contains("may proceed") && !said(&o).contains("\"verdict\""), "{:?}: {}", args, said(&o));
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b1_a_newer_space_is_refused_by_every_mcp_tool_and_nothing_is_written() {
    let dir = scratch("b1-mcp");
    format_5(&dir);
    let before = files_of(&dir);
    let calls = [
        ("summary", json!({})),
        ("describe", json!({ "name": "Order" })),
        ("search", json!({ "query": "order" })),
        ("list", json!({ "kind": "entity" })),
        ("constraints_for", json!({ "name": "Order" })),
        ("validate", json!({ "action": "refund_order", "inputs": { "order": { "order_id": "O1", "status": "paid" } } })),
        ("propose_change", json!({ "file": "types/extra.yaml", "content": "type: Extra\ndescription: More.\nproperties:\n  id: { type: string, key: true, description: Id. }\n", "reason": "r" })),
        ("propose_change", json!({ "file": "types/bogus.yaml", "content": "bogus_key: 1\n", "reason": "r" })),
        ("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" })),
        ("propose_bundle", json!({ "files": [{ "path": "types/b.yaml", "content": "type: B\ndescription: B.\nproperties:\n  id: { type: string, key: true, description: Id. }\n" }], "reason": "r" })),
    ];
    for edit in [true, false] {
        let r = mcp(&dir, edit, &calls);
        assert_eq!(r.len(), calls.len(), "{:?}", r);
        for ((tool, _), (text, error)) in calls.iter().zip(&r) {
            assert!(*error && text.contains(NEWER), "{} (edits {}) answered: {}", tool, if edit { "on" } else { "off" }, text);
        }
    }
    assert_eq!(files_of(&dir), before, "a refused save wrote or queued nothing");
    assert!(!dir.join(".lorefile/proposals").exists() || fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count() == 0, "nothing queued");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b1_a_newer_space_is_refused_by_the_page_for_reads_and_writes() {
    let s = scratch("b1-page");
    let dir = s.join("spaces").join("shop");
    format_5(&dir);
    let before = files_of(&dir);
    let port = free_port();
    let mut child = bin().args(["serve", "--dir"]).arg(s.join("spaces")).args(["--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth", "--no-history"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let asks = [
        ("GET", "/api/summary?space=shop", json!({})),
        ("GET", "/api/describe?space=shop&name=Order", json!({})),
        ("POST", "/api/check?space=shop", json!({ "action": "refund_order", "inputs": { "order": { "order_id": "O1", "status": "paid" } } })),
        ("POST", "/api/tool?space=shop", json!({ "name": "propose_change", "arguments": { "file": "types/bogus.yaml", "content": "bogus_key: 1\n", "reason": "r" } })),
        ("POST", "/api/patch?space=shop", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed." })),
    ];
    let answers: Vec<(u16, Json)> = asks.iter().map(|(m, p, b)| page(port, m, p, b)).collect();
    let _ = child.kill();
    let _ = child.wait();
    for ((m, p, _), (status, body)) in asks.iter().zip(&answers) {
        assert!(*status == 409 && body["code"] == "E019" && body["error"].as_str().unwrap_or("").contains(NEWER), "{} {}: {} {}", m, p, status, body);
    }
    assert_eq!(files_of(&dir), before, "nothing was written");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn b1_a_manifest_named_ontology_yml_is_read_for_its_format_and_raised_in_place() {
    // a newer format there is refused like one in ontology.yaml
    let dir = scratch("b1-yml");
    format_5(&dir);
    fs::rename(dir.join("ontology.yaml"), dir.join("ontology.yml")).unwrap();
    assert!(coded(&dir, "E019").iter().any(|m| m.contains(NEWER)), "{:?}", diags(&dir));
    assert!(said(&run(&dir, &["check", "refund_order", r#"order={"order_id":"O1","status":"paid"}"#])).contains(NEWER));
    let _ = fs::remove_dir_all(&dir);

    // a format 3 ontology.yml that comes to need 4 is raised in place, with no second manifest
    let dir = scratch("b1-yml-raise");
    write(&dir, &[("ontology.yml", "name: shop\nversion: 0.1.0\nformat: 3\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", REFUND)]);
    let rule = "constraints:\n  - { id: OR-020, name: Placed by today, applies_to: Order, rule: order.status != \"\" || today() != \"\", severity: warn, rationale: R. }\n";
    let r = mcp(&dir, true, &[("propose_change", json!({ "file": "constraints/today.yaml", "content": rule, "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    assert!(fs::read_to_string(dir.join("ontology.yml")).unwrap().contains("format: 4"), "{}", fs::read_to_string(dir.join("ontology.yml")).unwrap());
    assert!(!dir.join("ontology.yaml").exists(), "no second manifest");
    assert!(coded(&dir, "W118").is_empty() && coded(&dir, "E001").is_empty(), "{:?}", diags(&dir));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b1_a_base_in_a_newer_format_is_refused_naming_it() {
    let s = scratch("b1-base");
    let base = s.join("base5");
    format_5(&base);
    let client = s.join("client");
    write(&client, &[("ontology.yaml", "name: client\nversion: 0.1.0\nformat: 4\nuses:\n  - { space: base5 }\n")]);
    let e019 = coded(&client, "E019");
    assert!(e019.iter().any(|m| m.contains("space base5") && m.contains(NEWER)), "{:?}", diags(&client));
    let o = run(&client, &["describe", "Order"]);
    assert!(!o.status.success() && said(&o).contains("space base5"), "{}", said(&o));
    let r = mcp(&client, true, &[("summary", json!({})), ("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }))]);
    assert!(r.iter().all(|(t, e)| *e && t.contains("space base5")), "{:?}", r);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn b1_a_turtle_graph_from_a_newer_lorefile_is_refused_and_nothing_is_written() {
    let s = scratch("b1-ttl");
    let space = s.join("shop");
    write(&space, &[("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 4\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", REFUND), ("constraints/paid.yaml", PAID)]);
    let ttl = s.join("shop.ttl");
    let o = bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(&space).arg("--out").arg(&ttl).output().unwrap();
    assert!(o.status.success(), "{}", said(&o));
    let text = fs::read_to_string(&ttl).unwrap();
    let at = text.find("lorefile:formatVersion ").unwrap_or_else(|| panic!("{}", text)) + "lorefile:formatVersion ".len();
    let end = at + text[at..].find(|c: char| !c.is_ascii_digit()).unwrap();
    fs::write(&ttl, format!("{}99{}", &text[..at], &text[end..])).unwrap();
    let into = s.join("imported");
    let o = bin().args(["import", "--from-rdf"]).arg(&ttl).arg("--into").arg(&into).output().unwrap();
    assert!(!o.status.success() && said(&o).contains("needs a newer Lorefile (format 99)"), "{}", said(&o));
    assert!(!into.join("ontology.yaml").exists(), "nothing was written");

    // and a graph of today's format, into a folder that says a newer one, is refused too
    let newer = s.join("newer");
    format_5(&newer);
    let before = files_of(&newer);
    let o = bin().args(["import", "--from-rdf"]).arg(s.join("shop.ttl")).arg("--into").arg(&newer).output().unwrap();
    assert!(!o.status.success(), "{}", said(&o));
    assert_eq!(files_of(&newer), before);
    let _ = fs::remove_dir_all(&s);
}

// ---------------- B2: every format 4 spelling marks the space ----------------

/// A format 3 space with one file changed: (file, text).
fn three(dir: &Path, rel: &str, text: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 3\n"),
            ("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\ndescription: The shop's files.\n"),
            ("types/order.yaml", ORDER),
            ("actions/refund.yaml", REFUND),
        ],
    );
    write(dir, &[(rel, text)]);
}

#[test]
fn b2_each_format_4_spelling_asks_for_the_number_and_the_next_save_writes_it() {
    let order_with = |extra: &str| format!("{}{}", ORDER, extra);
    let cases: Vec<(&str, String, &str)> = vec![
        ("types/order.yaml", order_with("source: { connection: shop, table: orders, key: [order_id] }\n"), "`key:` written as a list"),
        ("types/order.yaml", order_with("sample: { connection: shop, table: orders, key: [order_id] }\n"), "`key:` written as a list"),
        ("types/order.yaml", order_with("source: { connection: shop, table: orders, key: order_id, columns: { status: metadata.status } }\n"), "a path inside JSON"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs:\n  order: { type: Order }\n".into(), "its long form"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs:\n  order: { one_of: [Order] }\n".into(), "its long form"),
        ("types/order.yaml", order_with("waivers: []\n"), "`waivers:`"),
        ("types/order.yaml", order_with("forbidden: []\n"), "`forbidden:`"),
        ("types/order.yaml", order_with("copies: []\n"), "`copies:`"),
        ("types/order.yaml", order_with("source: { connection: shop, table: orders, key: order_id, filter: {} }\n"), "`filter:`"),
        ("types/order.yaml", order_with("source: { connection: shop, table: orders, key: order_id, convert: {} }\n"), "`convert:`"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\nwaivers: []\n".into(), "`waivers:`"),
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 3\nuses: []\n".into(), "`uses:`"),
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 3\nparams: {}\n".into(), "`params:`"),
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 3\noverrides: []\n".into(), "`overrides:`"),
        // round 2 (N3): an empty list of decisions, and a format 4 key with nothing after it
        ("types/order.yaml", order_with("decided: []\n"), "`decided:`"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\ndecided: []\n".into(), "`decided:`"),
        ("types/order.yaml", "type: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  status: { type: string, description: Where it is., sensitivity: ~ }\n".into(), "`forbidden:` or a field's `sensitivity`"),
        ("ontology.yaml", "name: shop\nversion: 0.1.0\nformat: 3\ntime_zone:\n".into(), "`time_zone:`"),
    ];
    for (rel, text, words) in &cases {
        let dir = scratch("b2");
        three(&dir, rel, text);
        let w = coded(&dir, "W118");
        assert!(w.iter().any(|m| m.contains(words) && m.contains("add `format: 4`")), "{} with\n{}\nW118: {:?}\nall: {:?}", rel, text, w, diags(&dir));
        // any save then writes the number, and says so
        let r = mcp(&dir, true, &[("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }))]);
        let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
        assert!(manifest.contains("format: 4"), "{} ({}): {}\n{:?}", rel, words, manifest, r);
        assert!(r[0].0.contains("says `format: 4` with this change"), "{:?}", r);
        assert!(coded(&dir, "W118").is_empty(), "{:?}", coded(&dir, "W118"));
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn b2_a_json_path_column_marks_the_space_where_0_3_3_would_read_null() {
    // the misread the review found: 0.3.3 reads `metadata.status` as a column of that name (null),
    // so a block on `status` passes there; here the space says format 4, and 0.3.3 refuses it
    let dir = scratch("b2-jpath");
    three(&dir, "types/order.yaml", &format!("{}source: {{ connection: shop, table: orders, key: order_id, columns: {{ status: metadata.status }} }}\n", ORDER));
    write(&dir, &[("data/orders.csv", "order_id,metadata\nO1,\"{\"\"status\"\": \"\"refunded\"\"}\"\n"), ("constraints/r.yaml", "constraints:\n  - { id: OR-030, name: Not refunded twice, applies_to: Order, rule: order.status != \"refunded\", severity: block, rationale: Once is enough. }\n")]);
    assert!(coded(&dir, "W118").iter().any(|m| m.contains("a path inside JSON")), "{:?}", diags(&dir));
    let o = run(&dir, &["--json", "check", "refund_order", "order=O1"]);
    let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", said(&o)));
    assert_eq!(j["verdict"], "fail", "the path is read inside the JSON: {}", j);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn b2_a_queued_save_that_raises_the_format_carries_the_manifest_and_stays_one_change() {
    let dir = scratch("b2-queue");
    three(&dir, "types/order.yaml", &format!("{}waivers: []\n", ORDER));
    let r = mcp(&dir, false, &[("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }))]);
    assert!(r[0].0.contains("says `format: 4` with this change"), "{:?}", r);
    let queued: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().filter_map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).ok()?).ok()).collect();
    assert_eq!(queued.len(), 1, "{:?}", queued);
    let p = &queued[0];
    assert_ne!(p["kind"], "batch", "{}", p);
    let manifest = p["files"].as_array().unwrap().iter().find(|f| f["file"] == "ontology.yaml").unwrap_or_else(|| panic!("no ontology.yaml in {}", p));
    assert!(manifest["content"].as_str().unwrap().contains("format: 4"), "{}", manifest);
    assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("format: 3"), "nothing written until Accept");
    let _ = fs::remove_dir_all(&dir);
}

// ---------------- S7: the raise sets the manifest's own key ----------------

#[test]
fn s7_the_format_raise_never_writes_into_a_line_that_only_looks_like_the_key() {
    let dir = scratch("s7");
    three(&dir, "constraints/today.yaml", "constraints:\n  - { id: OR-020, name: By today, applies_to: Order, rule: today() != \"\", severity: warn, rationale: R. }\n");
    let decoy = "name: shop\ndescription: \"a\n  format: 1\n  b\"\nformat: 1\nversion: 0.1.0\n";
    let r = mcp(&dir, true, &[("propose_change", json!({ "file": "ontology.yaml", "content": decoy, "reason": "r" }))]);
    assert!(!r[0].1, "{:?}", r);
    let text = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
    assert_eq!(v["format"].as_u64(), Some(4), "{}", text);
    assert!(v["description"].as_str().unwrap().contains("format: 1"), "the description is untouched: {}", text);
    let _ = fs::remove_dir_all(&dir);

    // a manifest in flow style, or with the key quoted, is set too (or the save says why not)
    for manifest in ["{ name: shop, version: 0.1.0, format: 3 }\n", "name: shop\nversion: 0.1.0\n\"format\": 3\n"] {
        let dir = scratch("s7-flow");
        three(&dir, "constraints/today.yaml", "constraints:\n  - { id: OR-020, name: By today, applies_to: Order, rule: today() != \"\", severity: warn, rationale: R. }\n");
        fs::write(dir.join("ontology.yaml"), manifest).unwrap();
        let r = mcp(&dir, true, &[("propose_patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order placed.", "reason": "r" }))]);
        let text = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap_or_else(|e| panic!("{}: {}\n{:?}", e, text, r));
        assert_eq!(v["format"].as_u64(), Some(4), "{}\n{:?}", text, r);
        let _ = fs::remove_dir_all(&dir);
    }
}

// ---------------- round 2: the re-check's findings ----------------

/// A space whose payments read through a conversion that divides by `by`, with rules that name the
/// field, one that lets null through, a `sql:` template that reads it, and one that doesn't name it.
fn refused(dir: &Path, by: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: pay\nversion: 0.1.0\nformat: 4\n"),
            ("sources/payments.yaml", "connection: payments\nkind: csv\npath: data\ndescription: The export.\n"),
            ("data/payments.csv", "payment_id,amount\nP1,500000\n"),
            ("actions/refund.yaml", "action: refund_payment\ndescription: Refund.\ninputs: { payment: Payment }\n"),
            (
                "constraints/pay.yaml",
                "constraints:\n  - { id: PA-001, name: Small, applies_to: Payment, rule: payment.amount < 1000.0, severity: block, rationale: R. }\n  - { id: PA-002, name: Not negative, applies_to: Payment, rule: payment.amount == null || payment.amount >= 0.0, severity: block, rationale: R. }\n  - id: PA-003\n    name: No twin\n    applies_to: Payment\n    rule: 'true'\n    sql: \"select payment_id from Payment where payment_id = {{payment.payment_id}} and amount < 0\"\n    severity: block\n    rationale: R.\n  - { id: PA-004, name: Has an id, applies_to: Payment, rule: payment.payment_id != \"\", severity: block, rationale: R. }\n",
            ),
        ],
    );
    write(dir, &[("types/payment.yaml", &format!("type: Payment\ndescription: A payment.\nsource: {{ connection: payments, table: payments, key: payment_id, convert: {{ amount: {{ divide_by: {} }} }} }}\nproperties:\n  payment_id: {{ type: string, key: true, description: Id. }}\n  amount: {{ type: number, description: Pounds. }}\n", by))]);
}

#[test]
fn n1_a_rule_that_names_a_field_whose_conversion_is_refused_answers_unknown_whatever_it_says() {
    for by in ["-1", "0", ".inf", ".nan"] {
        let dir = scratch("n1");
        refused(&dir, by);
        assert!(coded(&dir, "E035").iter().any(|m| m.contains("every rule that names it, and every `sql:` that reads it")), "{}: {:?}", by, diags(&dir));
        let o = run(&dir, &["--json", "check", "refund_payment", "payment=P1"]);
        let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", said(&o)));
        assert_eq!(j["verdict"], "unknown", "divide_by {}: {}", by, j);
        let result = |id: &str| j["results"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap_or_else(|| panic!("{} in {}", id, j));
        // the null guard, the comparison and the `sql:` that read the field: unknown, never pass or fail
        for id in ["PA-001", "PA-002", "PA-003"] {
            let r = result(id);
            assert!(r["error"].as_str().unwrap_or("").contains("`amount` can't be read"), "divide_by {}, {}: {}", by, id, r);
        }
        // a rule that doesn't name it holds as before
        assert_eq!(result("PA-004")["passed"], true, "{}", j);
        let _ = fs::remove_dir_all(&dir);
    }
    // a divisor Lorefile reads is read as before
    let dir = scratch("n1-ok");
    refused(&dir, "100");
    let o = run(&dir, &["--json", "check", "refund_payment", "payment=P1"]);
    let j: Json = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["verdict"], "fail", "5000 is not under 1000: {}", j);
    let _ = fs::remove_dir_all(&dir);
}

/// Accept one waiting proposal through the page: (status, body).
fn accept(port: u16, id: &str) -> (u16, Json) {
    page(port, "POST", "/api/proposals/accept?space=shop", &json!({ "id": id }))
}

fn serve(spaces: &Path) -> (std::process::Child, u16) {
    let port = free_port();
    let child = bin().args(["serve", "--dir"]).arg(spaces).args(["--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth", "--no-history"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    (child, port)
}

fn queue_change(dir: &Path, file: &str, content: &str) -> String {
    let r = mcp(dir, false, &[("propose_change", json!({ "file": file, "content": content, "reason": "r" }))]);
    let j: Json = serde_json::from_str(&r[0].0).unwrap_or_else(|_| panic!("{:?}", r));
    j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string()
}

const TODAY_RULE: &str = "constraints:\n  - { id: OR-020, name: By today, applies_to: Order, rule: 'today() != \"\"', severity: warn, rationale: R. }\n";
const DUE_RULE: &str = "constraints:\n  - { id: OR-021, name: Due, applies_to: Order, rule: 'now() != \"\"', severity: warn, rationale: R. }\n";

#[test]
fn n2_two_waiting_changes_that_each_raise_the_format_are_both_accepted() {
    let s = scratch("n2");
    let dir = s.join("shop");
    three(&dir, "constraints/none.yaml", "constraints: []\n");
    let first = queue_change(&dir, "constraints/today.yaml", TODAY_RULE);
    let second = queue_change(&dir, "constraints/due.yaml", DUE_RULE);
    let (mut child, port) = serve(&s);
    let one = accept(port, &first);
    let two = accept(port, &second);
    let _ = child.kill();
    let _ = child.wait();
    assert!(one.0 == 200 && one.1["written"] == true, "{:?}", one);
    assert!(two.0 == 200 && two.1["written"] == true, "the second waits on nothing but the format the first raised: {:?}", two);
    assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("format: 4"));
    assert!(dir.join("constraints/today.yaml").exists() && dir.join("constraints/due.yaml").exists());
    let _ = fs::remove_dir_all(&s);

    // a person's own edit to ontology.yaml in between still stops a whole-file proposal: it is kept
    let s = scratch("n2-stale");
    let dir = s.join("shop");
    three(&dir, "constraints/none.yaml", "constraints: []\n");
    let id = queue_change(&dir, "constraints/today.yaml", TODAY_RULE);
    let m = dir.join("ontology.yaml");
    fs::write(&m, format!("{}description: Described by a person after the proposal.\n", fs::read_to_string(&m).unwrap())).unwrap();
    let (mut child, port) = serve(&s);
    let r = accept(port, &id);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(r.0, 409, "{:?}", r);
    assert!(fs::read_to_string(&m).unwrap().contains("Described by a person"), "the person's edit is kept");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn n4_a_format_that_is_no_whole_number_is_refused_everywhere() {
    for said in ["5.0", "4.0", "'5'", "\"4\"", "99999999999999999999999", "-1", "[5]", "{ major: 5 }"] {
        let dir = scratch("n4");
        format_5(&dir);
        fs::write(dir.join("ontology.yaml"), format!("name: shop\nversion: 0.1.0\nformat: {}\n", said)).unwrap();
        let before = files_of(&dir);
        assert!(coded(&dir, "E019").iter().any(|m| m.contains("is not a format this Lorefile can read")), "{}: {:?}", said, diags(&dir));
        let o = run(&dir, &["check", "refund_order", r#"order={"order_id":"O1","status":"paid"}"#]);
        assert!(!o.status.success() && said_of(&o).contains("is not a format this Lorefile can read"), "{}: {}", said, said_of(&o));
        let r = mcp(&dir, true, &[("summary", json!({})), ("validate", json!({ "action": "refund_order", "inputs": { "order": { "order_id": "O1", "status": "paid" } } })), ("propose_change", json!({ "file": "types/extra.yaml", "content": "type: Extra\ndescription: More.\nproperties:\n  id: { type: string, key: true, description: Id. }\n", "reason": "r" }))]);
        assert!(r.iter().all(|(t, e)| *e && t.contains("is not a format this Lorefile can read")), "{}: {:?}", said, r);
        assert_eq!(files_of(&dir), before, "{}: nothing written", said);
        let _ = fs::remove_dir_all(&dir);
    }
    // a base that says one, named
    let s = scratch("n4-base");
    format_5(&s.join("odd"));
    fs::write(s.join("odd/ontology.yaml"), "name: odd\nversion: 0.1.0\nformat: \"5\"\n").unwrap();
    let client = s.join("client");
    write(&client, &[("ontology.yaml", "name: client\nversion: 0.1.0\nformat: 4\nuses:\n  - { space: odd }\n")]);
    assert!(coded(&client, "E019").iter().any(|m| m.contains("space odd") && m.contains("is not a format")), "{:?}", diags(&client));
    // and `lorefile new` makes no space on a base it can't read
    let o = bin().args(["new", "acme", "--from", "odd", "--dir"]).arg(&s).output().unwrap();
    assert!(!o.status.success() && said_of(&o).contains("Nothing was made"), "{}", said_of(&o));
    assert!(!s.join("acme").exists());
    format_5(&s.join("five"));
    let o = bin().args(["new", "acme", "--from", "five", "--dir"]).arg(&s).output().unwrap();
    assert!(!o.status.success() && said_of(&o).contains("needs a newer Lorefile (format 5)"), "{}", said_of(&o));
    let _ = fs::remove_dir_all(&s);
}

fn said_of(o: &Output) -> String {
    said(o)
}

#[test]
fn n5_a_param_filled_as_default_is_held_to_the_bases_values() {
    let s = scratch("n5");
    write(&s.join("base"), &[("ontology.yaml", "name: base\nversion: 0.1.0\nformat: 4\nparams:\n  tier: { description: The tier., values: [gold, silver], default: gold }\n"), ("types/desk.yaml", "type: Desk\ndescription: A desk in {{tier}}.\nproperties:\n  id: { type: string, key: true, description: Id. }\n")]);
    for (filled, warned) in [("{ default: zzz }", true), ("{ value: zzz }", true), ("zzz", true), ("{ default: silver }", false), ("silver", false)] {
        let client = s.join("client");
        let _ = fs::remove_dir_all(&client);
        write(&client, &[("ontology.yaml", &format!("name: client\nversion: 0.1.0\nformat: 4\nuses:\n  - {{ space: base }}\nparams:\n  tier: {}\n", filled))]);
        let w = coded(&client, "W148");
        assert_eq!(w.iter().any(|m| m.contains("not one of the values the base allows")), warned, "{}: {:?}", filled, w);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_bundle_that_raises_the_format_says_so_and_an_empty_manifest_is_left_alone() {
    let dir = scratch("bundle-says");
    three(&dir, "constraints/none.yaml", "constraints: []\n");
    let r = mcp(&dir, false, &[("propose_bundle", json!({ "files": [{ "path": "constraints/today.yaml", "content": TODAY_RULE }], "reason": "r" }))]);
    assert!(r[0].0.contains("says `format: 4` with this change"), "{:?}", r);
    let _ = fs::remove_dir_all(&dir);

    // an empty ontology.yaml is read as none, as before: the save goes through, nothing is raised
    // into it (a manifest of `format: 4` alone has no `name:`), and W118 still asks
    let dir = scratch("empty-manifest");
    three(&dir, "constraints/none.yaml", "constraints: []\n");
    fs::write(dir.join("ontology.yaml"), "").unwrap();
    let r = mcp(&dir, true, &[("propose_change", json!({ "file": "constraints/today.yaml", "content": TODAY_RULE, "reason": "r" }))]);
    assert!(!r[0].1 && r[0].0.contains("\"written\": true"), "{:?}", r);
    assert_eq!(fs::read_to_string(dir.join("ontology.yaml")).unwrap(), "");
    assert!(!coded(&dir, "W118").is_empty());
    let _ = fs::remove_dir_all(&dir);
}

/// A space where a check binds only a Payment, and a guardrail's `sql:` reads the Fee view, whose
/// `cost` converts by dividing by `by` (the re-check's R1), or reads the Payment's own `amount`
/// without spelling it (`columns('am.*')`).
fn cross_view(dir: &Path, by: &str, payment_by: &str, sql: &str) {
    write(
        dir,
        &[
            ("ontology.yaml", "name: cross\nversion: 0.1.0\nformat: 4\n"),
            ("sources/pay.yaml", "connection: pay\nkind: csv\npath: data\ndescription: Export.\n"),
            ("data/fees.csv", "fee_id,cost,payment_id\nF1,500000,P1\n"),
            ("data/payments.csv", "payment_id,amount\nP1,500000\n"),
            ("actions/a.yaml", "action: refund\ndescription: Refund.\ninputs: { payment: Payment }\n"),
        ],
    );
    write(dir, &[("types/fee.yaml", &format!("type: Fee\ndescription: A fee.\nsource: {{ connection: pay, table: fees, key: fee_id, convert: {{ cost: {{ divide_by: {} }} }} }}\nproperties:\n  fee_id: {{ type: string, key: true, description: Id. }}\n  cost: {{ type: number, description: Pounds. }}\n  payment_id: {{ type: string, description: Its payment. }}\n", by))]);
    write(dir, &[("types/payment.yaml", &format!("type: Payment\ndescription: Money.\nsource: {{ connection: pay, table: payments, key: payment_id, convert: {{ amount: {{ divide_by: {} }} }} }}\nproperties:\n  payment_id: {{ type: string, key: true, description: Id. }}\n  amount: {{ type: number, description: Pounds. }}\n", payment_by))]);
    write(dir, &[("constraints/p.yaml", &format!("constraints:\n  - id: PA-010\n    name: Checked in SQL\n    applies_to: Payment\n    rule: 'true'\n    severity: block\n    rationale: Finance.\n    sql: \"{}\"\n", sql))]);
}

#[test]
fn n1_a_sql_that_reads_another_entitys_refused_field_answers_unknown_too() {
    for (by, payment_by, sql, said) in [
        // 0.3.4: the fee read -500000, so the query found it and the check was blocked
        ("-1", "100", "select f.fee_id from Fee f where f.payment_id = {{payment.payment_id}} and f.cost < 0", "Fee's binding divides it by -1"),
        // 0.3.4: the fee read unconverted, 500000, so `cost > 1000` found it
        ("0", "100", "select f.fee_id from Fee f where f.payment_id = {{payment.payment_id}} and f.cost > 1000", "Fee's binding divides it by 0"),
        // the payment's own amount, reached without its name: the view is enough
        ("100", "0", "select x.payment_id from (select payment_id, columns('am.*') as v from Payment) x where x.payment_id = {{payment.payment_id}} and x.v > 1000", "Payment's binding divides it by 0"),
    ] {
        let dir = scratch("n1-sql");
        cross_view(&dir, by, payment_by, sql);
        let o = run(&dir, &["--json", "check", "refund", "payment=P1"]);
        let j: Json = serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{}", said_of(&o)));
        assert_eq!(j["verdict"], "unknown", "{}: {}", sql, j);
        let err = j["results"][0]["error"].as_str().unwrap_or("");
        assert!(err.contains("can't be read") && err.contains(said), "{}: {}", sql, j);
        let _ = fs::remove_dir_all(&dir);
    }
    // the same query over a fee whose divisor Lorefile reads answers as before
    let dir = scratch("n1-sql-ok");
    cross_view(&dir, "100", "100", "select f.fee_id from Fee f where f.payment_id = {{payment.payment_id}} and f.cost > 1000");
    let o = run(&dir, &["--json", "check", "refund", "payment=P1"]);
    let j: Json = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["verdict"], "fail", "5000 is over 1000: {}", j);
    let _ = fs::remove_dir_all(&dir);
}
