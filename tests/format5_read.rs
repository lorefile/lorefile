//! Format 5 in memory (format 5 spec, build step 1): an older space is read as it would be in
//! format 5, warned about (W157) and never saved to until a person runs `lorefile migrate`; a format
//! 5 file that still uses a format 4 spelling gets E039 and nothing else; the two closed lists
//! (a link's `cardinality`, a field's `sensitivity`) are E042 in format 5 and moved in memory in
//! format 4. Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-f5r-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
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

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The format a space's manifest says (1 when it says none).
fn said(dir: &Path) -> u64 {
    let t = fs::read_to_string(dir.join("ontology.yaml")).unwrap_or_default();
    serde_yaml::from_str::<serde_yaml::Value>(&t).ok().and_then(|v| v.get("format").and_then(|f| f.as_u64())).unwrap_or(1)
}

/// A small shop in format 4's spelling.
fn shop4() -> Vec<(&'static str, &'static str)> {
    vec![
        ("ontology.yaml", "name: shop\nformat: 4\ndomains:\n  - name: Orders\n    types: [Order]\n"),
        ("types/order.yaml", "# One order.\ntype: Order\ndescription: One order from the shop.\ndomain: Orders\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  total: { type: number, description: What it cost. }\n  note: { type: string, description: A note., sensitivity: persnal }\nrelationships:\n  lines: { to: Line, cardinality: one-many, description: Its lines. }\n"),
        ("types/line.yaml", "type: Line\ndescription: One line of an order.\nproperties:\n  line_id: { type: string, key: true, description: The id. }\n"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\nrequires_approval_from: Store manager\n"),
    ]
}

#[test]
fn every_older_fixture_example_and_pack_loads_with_w157_and_no_error() {
    let mut dirs: Vec<PathBuf> = ["tests/fixtures/format2", "tests/fixtures/format3", "tests/fixtures/format4-everything"].iter().map(|d| root().join(d)).collect();
    for group in ["examples", "packs"] {
        for e in fs::read_dir(root().join(group)).unwrap().flatten() {
            if e.path().join("ontology.yaml").exists() {
                dirs.push(e.path());
            }
        }
    }
    for dir in dirs {
        let ds = diags(&dir);
        assert!(errors(&ds).is_empty(), "{}: {:?}", dir.display(), errors(&ds));
        let w = coded(&ds, "W157");
        if said(&dir) < 5 {
            assert_eq!(w.len(), 1, "{}: {:?}", dir.display(), ds);
            assert!(w[0].contains("lorefile migrate --dry-run"), "{}", w[0]);
        } else {
            assert!(w.is_empty(), "{}: {:?}", dir.display(), w);
        }
        assert!(coded(&ds, "E039").is_empty(), "an older space is read through the steps, never told its spelling is old: {:?}", ds);
    }
}

#[test]
fn format4_everything_keeps_every_grade() {
    let dir = root().join("tests/fixtures/format4-everything");
    let ds = diags(&dir);
    assert!(coded(&ds, "W113").is_empty(), "a grade reads as changed after the in-memory move: {:?}", coded(&ds, "W113"));
    let t = cli(&dir, &["trust"]);
    let changed: Vec<&Json> = t["items"].as_array().map(|a| a.iter().filter(|i| i["changed"] == true).collect()).unwrap_or_default();
    assert!(changed.is_empty(), "{:?}", changed);
}

#[test]
fn an_older_space_reads_and_checks_as_before() {
    let sp = Space::new("read", &shop4());
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", errors(&ds));
    // the approver as format 4 said it, byte for byte
    let j = cli(&sp.0, &["check", "refund_order", r#"order={"order_id":"o1","total":10}"#]);
    assert_eq!(j["requires_approval_from"], "Store manager", "{}", j);
    // an unknown sensitivity is read as restricted (masks more, never less)
    let d = cli(&sp.0, &["describe", "Order"]);
    let note = d["properties"].as_array().and_then(|ps| ps.iter().find(|p| p["name"] == "note")).cloned().unwrap_or(Json::Null);
    assert!(note.to_string().contains("restricted") || d.to_string().contains("restricted"), "{}", d);
}

#[test]
fn a_save_to_an_older_space_is_refused_on_the_cli_mcp_and_the_page() {
    let sp = Space::new("save", &shop4());
    let before = sp.read("types/order.yaml");
    // MCP, with edits allowed
    let mut child = bin().args(["mcp", "--dir", sp.0.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"set_type_description","type":"Order","text":"An order a customer placed."}}});
        writeln!(stdin, "{}", call).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let reply = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(reply.contains("will not save to it") && reply.contains("lorefile migrate"), "{}", reply);
    assert_eq!(sp.read("types/order.yaml"), before, "nothing written over MCP");
    // the CLI: an import into the space (a Turtle import, which needs the `rdf` feature: without
    // it the missing feature is refused first; tests/README.md)
    if cfg!(feature = "rdf") {
        let out = bin().args(["import", "--from-rdf"]).arg(root().join("tests/fixtures/rdf").read_dir().unwrap().flatten().next().unwrap().path()).args(["--into"]).arg(&sp.0).args(["--no-examples"]).output().unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!out.status.success() && said.contains("will not save to it"), "{}", said);
        assert_eq!(sp.read("types/order.yaml"), before, "nothing written by the CLI");
    }
    // the page's API
    let port = 7731;
    let mut srv = bin().args(["serve", "--dir", sp.0.to_str().unwrap(), "--port", &port.to_string(), "--allow-edit", "--no-examples", "--no-auth", "--no-history"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let body = json!({ "file": "types/order.yaml", "content": before.replace("One order from the shop.", "Changed.") }).to_string();
    let origin = format!("http://127.0.0.1:{}", port);
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(s, "POST /api/edit HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nOrigin: {}\r\nContent-Length: {}\r\n\r\n{}", port, origin, body.len(), body).unwrap();
    let mut got = String::new();
    let _ = s.read_to_string(&mut got);
    let _ = srv.kill();
    let _ = srv.wait();
    assert!(got.contains("will not save to it"), "{}", got);
    assert_eq!(sp.read("types/order.yaml"), before, "nothing written by the page");
}

#[test]
fn a_format_5_file_with_a_format_4_spelling_gets_e039_and_nothing_else() {
    let cases: [(&str, &str, &str, &str); 5] = [
        ("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n", "type", "entity"),
        ("types/order.yaml", "entity: Order\ndomain: Orders\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n", "domain", "area"),
        ("types/all.yaml", "types:\n  - entity: Order\n    description: One order.\n    properties:\n      order_id: { type: string, key: true }\n", "types", "entities"),
        ("actions/a.yaml", "action: refund_order\ndescription: Money back.\ninputs: { order: Order }\nrequires_approval_from: Owner\n", "requires_approval_from", "approvals"),
        ("ontology.yaml", "name: shop\nformat: 5\ndomains:\n  - name: Orders\n    entities: [Order]\n", "domains", "areas"),
    ];
    for (rel, text, old, new) in cases {
        let mut files = vec![("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n")];
        files.retain(|(r, _)| *r != rel && !(rel == "types/all.yaml" && *r == "types/order.yaml"));
        files.push((rel, text));
        let sp = Space::new("e039", &files);
        let ds = diags(&sp.0);
        let e = coded(&ds, "E039");
        assert_eq!(e.len(), 1, "{}: {:?}", rel, ds);
        assert!(e[0].contains(&format!("`{}:` is format 4's spelling. Format 5 writes `{}:`.", old, new)), "{}", e[0]);
        assert_eq!(errors(&ds).len(), 1, "E039 and no unknown field beside it: {:?}", errors(&ds));
        assert!(coded(&ds, "W157").is_empty());
    }
    // an area's `types:` in a format 5 manifest
    let sp = Space::new("e039-area", &[("ontology.yaml", "name: shop\nformat: 5\nareas:\n  - name: Orders\n    types: [Order]\n"), ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n")]);
    let e = coded(&diags(&sp.0), "E039");
    assert_eq!(e.len(), 1, "{:?}", e);
    assert!(e[0].contains("`types:` is format 4's spelling. Format 5 writes `entities:`."), "{}", e[0]);
}

#[test]
fn closed_words_are_e042_in_format_5_and_moved_in_format_4() {
    let link = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  note: { type: string, sensitivity: persnal }\nrelationships:\n  lines: { to: Line, cardinality: one-many }\n";
    let line = "entity: Line\ndescription: A line.\nproperties:\n  line_id: { type: string, key: true }\n";
    let sp = Space::new("e042", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", link), ("types/line.yaml", line)]);
    let e = coded(&diags(&sp.0), "E042");
    assert_eq!(e.len(), 2, "{:?}", e);
    assert!(e.iter().any(|m| m.contains("`cardinality: one-many` on Order.lines is not one of one-to-one, one-to-many, many-to-one, many-to-many.")), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("`sensitivity: persnal` on Order.note")), "{:?}", e);
    // the same words in a format 4 space load, and the dry run says where they went
    let sp = Space::new("e042-4", &shop4());
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "E042").is_empty(), "{:?}", ds);
    let out = bin().args(["migrate", "--dry-run", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let words = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(words.contains("cardinality `one-many` is not one of") && words.contains("kept as extra.cardinality"), "{}", words);
    assert!(words.contains("sensitivity `persnal`") && words.contains("restricted"), "{}", words);
}

/// Amendment M6: a field's `type` stays read as written in format 5, as in 0.3.x (an alias is read as
/// its word, any other word as text); only an input's value type is a closed list.
#[test]
fn a_fields_type_is_read_as_written_in_format_5() {
    let order = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: uuid, key: true }\n  total: { type: money }\n  qty: { type: int }\n  note: { type: text }\n";
    let sp = Space::new("m6", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", order)]);
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "E042").is_empty(), "{:?}", ds);
    // an input's value type is closed, as it was
    let sp = Space::new("m6-input", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", order), ("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order, amount: money }\n")]);
    assert!(!errors(&diags(&sp.0)).is_empty(), "an input's value type is a closed list");
}

#[test]
fn a_functions_callers_change_no_verdict_in_a_format_4_space() {
    let sp = Space::new(
        "callers",
        &[
            ("ontology.yaml", "name: shop\nformat: 4\n"),
            ("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n"),
            ("actions/send.yaml", "action: send_report\ndescription: Send the report.\ninputs: { order: Order }\ndoes: send_report_email\n"),
            ("logic/fns.yaml", "functions:\n  - function: send_report_email\n    description: Mails it.\n    inputs: { order: Order }\n    runs: { kind: manual }\n    may_be_called_by: [reporting-agent]\n"),
        ],
    );
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
    let j = cli(&sp.0, &["check", "send_report", r#"order={"order_id":"o1"}"#]);
    assert_eq!(j["verdict"], "pass", "a function's list is honoured only once the space is format 5 on disk: {}", j);
    let out = bin().args(["migrate", "--dry-run", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let words = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(words.contains("send_report does send_report_email, which is limited to [reporting-agent]"), "{}", words);
}

#[test]
fn plain_yaml_anchors_tags_and_merge_keys_are_e043_and_migrate_writes_an_anchor_out() {
    // format 5: each is E043 with its line
    let files = |order: &'static str| vec![("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", order)];
    let cases = [
        ("entity: Order\ndescription: &d One order.\nproperties:\n  order_id: { type: string, key: true }\n  note: { type: string, description: *d }\n", "line 2 uses an anchor (`&d`)"),
        ("entity: Order\ndescription: !!str One order.\nproperties:\n  order_id: { type: string, key: true }\n", "line 2 uses a tag (`!!str`)"),
    ];
    for (order, says) in cases {
        let sp = Space::new("e043", &files(order));
        let e = coded(&diags(&sp.0), "E043");
        assert!(e.iter().any(|m| m.contains(says)), "{}: {:?}", says, e);
    }
    // format 4, moved: the anchor's value written out, and no anchor left
    let sp = Space::new(
        "anchor4",
        &[("ontology.yaml", "name: shop\nformat: 4\n"), ("types/order.yaml", "type: Order\ndescription: &d One order.\nproperties:\n  order_id: { type: string, key: true }\n  note: { type: string, description: *d }\n")],
    );
    let out = bin().args(["migrate", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let moved = sp.read("types/order.yaml");
    assert!(!moved.contains('&') && !moved.contains('*') && moved.matches("One order.").count() == 2 && moved.contains("entity: Order"), "{}", moved);
    assert!(coded(&diags(&sp.0), "E043").is_empty());
    // a tag stops the move at its line, nothing written
    let tagged = "type: Order\ndescription: !!str One order.\nproperties:\n  order_id: { type: string, key: true }\n";
    let sp = Space::new("tag4", &[("ontology.yaml", "name: shop\nformat: 4\n"), ("types/order.yaml", tagged)]);
    let out = bin().args(["migrate", "--no-examples", "--dir"]).arg(&sp.0).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success() && said.contains("types/order.yaml line 2 uses a tag") && said.contains("Take it out by hand"), "{}", said);
    assert_eq!(sp.read("types/order.yaml"), tagged);
}
