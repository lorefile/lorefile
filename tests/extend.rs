//! Preview `extend@1` (#71) beside bound rows: a space built on a copy of the supply-chain example,
//! whose Part rows come from `data/parts.csv`. An extension only adds, so a row it adds with a key
//! the base reads from its file never stands in for the real one (the 0.4.4 review, engineer 1).
//! Every name here is made up, the example's own rows aside.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Folder(PathBuf);
impl Folder {
    fn new(tag: &str) -> Folder {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-extend-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&n)) } else { fs::copy(e.path(), dst.join(&n)).unwrap(); }
    }
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn json(dir: &Path, args: &[&str]) -> Json {
    let out = bin().arg("--json").args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// `sc` (the supply-chain example, its Part rows in data/parts.csv) and `mine` built on it with the
/// preview on and `types/part.yaml` as given.
fn spaces(f: &Folder, part: &str) -> (PathBuf, PathBuf) {
    let sc = f.0.join("sc");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain"), &sc);
    let mine = f.0.join("mine");
    fs::create_dir_all(mine.join("types")).unwrap();
    // a base's file sources are read from the space's own data/ folder, as in 0.4.3
    copy_dir(&sc.join("data"), &mine.join("data"));
    fs::write(mine.join("ontology.yaml"), "name: mine\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\nuses:\n  - { space: sc }\n").unwrap();
    fs::write(mine.join("types/part.yaml"), part).unwrap();
    (sc, mine)
}

const SWITCH: [&str; 4] = ["switch_supplier", "part=BRK-220", "from=V-10001", "to=V-10105"];

#[test]
fn an_extension_row_never_stands_in_for_a_row_the_base_reads_from_its_file() {
    let f = Folder::new("csv");
    let (sc, mine) = spaces(&f, "entity: Part\nextend: true\ninstances:\n  - { part_id: BRK-220, name: Clash with a csv row }\n  - { part_id: NEW-001, name: A part only this space has }\n");
    let mut args = vec!["check"];
    args.extend_from_slice(&SWITCH);
    let base = json(&sc, &args);
    let here = json(&mine, &args);
    assert_eq!(base["verdict"], here["verdict"], "the same verdict with the extension: {} / {}", base, here);
    // the base's row is the one listed, once; the extension's other row is added
    let rows = json(&mine, &["instances", "Part", "--limit", "500"]);
    let rows = rows["rows"].as_array().unwrap_or_else(|| panic!("{}", rows));
    let brk: Vec<&Json> = rows.iter().filter(|r| r["part_id"] == "BRK-220").collect();
    assert_eq!(brk.len(), 1, "{:?}", brk);
    assert_eq!(brk[0]["name"], "Brake caliper housing", "{:?}", brk);
    assert!(rows.iter().any(|r| r["part_id"] == "NEW-001"), "the added row is there");
    // `validate --rows` says which row is left out, and why
    let v = json(&mine, &["validate", "--rows"]);
    let e044: Vec<String> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "E044").map(|d| d["message"].as_str().unwrap().to_string()).collect();
    assert!(e044.iter().any(|m| m.starts_with("Part's row `BRK-220` in types/part.yaml is left out: space sc's Part already has a row with that key, read through its binding")), "{:?}", e044);
    // an agent's set_row on a key the base reads from its file is refused in words
    let mut child = bin().args(["mcp", "--dir"]).arg(&mine).args(["--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"set_row","type":"Part","key":"BRK-220","set":{"name":"Mine"},"reason":"r"}}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let reply: Json = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(reply["result"]["isError"], true, "{}", text);
    assert!(text.contains("Part's row BRK-220 comes from space sc; an extension adds rows"), "{}", text);
}

/// The 0.4.4 review, ontology 1: a field of the row's own called `from` keeps its value; where each
/// row comes from is said beside the rows (`row_from`), on the command line and over MCP.
#[test]
fn a_field_called_from_keeps_its_value_and_row_from_sits_beside_the_rows() {
    let f = Folder::new("from");
    let org = f.0.join("org");
    let sales = f.0.join("sales");
    fs::create_dir_all(org.join("types")).unwrap();
    fs::create_dir_all(sales.join("types")).unwrap();
    fs::write(org.join("ontology.yaml"), "name: org\nversion: 0.1.0\nformat: 5\n").unwrap();
    fs::write(org.join("types/lead.yaml"), "entity: Lead\ndescription: Someone who wrote to us.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n  from: { type: string, description: Where the lead came from. }\ninstances:\n  - { lead_id: l1, from: webinar }\n").unwrap();
    fs::write(sales.join("ontology.yaml"), "name: sales\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\nuses:\n  - { space: org }\n").unwrap();
    fs::write(sales.join("types/lead.yaml"), "entity: Lead\nextend: true\ninstances:\n  - { lead_id: l2, from: referral }\n").unwrap();
    let all = json(&sales, &["instances", "Lead"]);
    assert_eq!(all["rows"][0]["from"], "webinar", "{}", all);
    assert_eq!(all["rows"][1]["from"], "referral", "{}", all);
    assert_eq!(all["row_from"], json!(["space org", "types/lead.yaml"]), "{}", all);
    // the text form says it on its own line
    let out = bin().args(["instances", "Lead", "--no-examples", "--dir"]).arg(&sales).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("rows 1 from space org, 2 from types/lead.yaml"), "{}", String::from_utf8_lossy(&out.stderr));
    // MCP, a page of one row
    let mut child = bin().args(["mcp", "--dir"]).arg(&sales).args(["--no-examples", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"instances","arguments":{"type":"Lead","offset":1,"limit":1}}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let reply: Json = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    let a: Json = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(a["rows"][0]["from"], "referral", "{}", a);
    assert_eq!(a["row_from"], json!(["types/lead.yaml"]), "{}", a);
}

/// The 0.4.4 review, ontology 5: two layers extending one entity. The count line, `added_in` and
/// E044 name the layer that really holds each field.
#[test]
fn two_layers_extending_one_entity_are_each_named() {
    let f = Folder::new("layers");
    let w = |rel: &str, text: &str| {
        let p = f.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    w("org/ontology.yaml", "name: org\nversion: 0.1.0\nformat: 5\n");
    w("org/types/lead.yaml", "entity: Lead\ndescription: Someone who wrote to us.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: Their name. }\n  score: { type: number, description: How likely they buy. }\n");
    w("sales/ontology.yaml", "name: sales\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\nuses:\n  - { space: org }\n");
    w("sales/types/lead.yaml", "entity: Lead\nextend: true\nproperties:\n  stage: { type: string, description: Where in the funnel. }\n");
    w("sam/ontology.yaml", "name: sam\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\nuses:\n  - { space: sales }\n");
    w("sam/types/lead.yaml", "entity: Lead\nextend: true\nproperties:\n  note: { type: string, description: Sam's note. }\ninstances:\n  - { lead_id: l1, name: Ana, note: met at a fair }\n");
    let sam = f.0.join("sam");
    let out = bin().args(["validate", "--no-examples", "--dir"]).arg(&sam).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(said.contains("Lead: 3 fields from space org, 1 added in space sales, 1 added here · 1 row here"), "{}", said);
    let d = json(&sam, &["describe", "Lead"]);
    let props = d["properties"].as_array().unwrap();
    let at = |n: &str| props.iter().find(|p| p["name"] == n).map(|p| p["added_in"].clone()).unwrap_or(Json::Null);
    assert_eq!(at("stage"), "space sales (types/lead.yaml)", "{}", d);
    assert_eq!(at("note"), "types/lead.yaml", "{}", d);
    assert_eq!(at("score"), Json::Null, "{}", d);
    // the org later adds a field Sam's extension has: E044 names the org, which holds it
    w("org/types/lead.yaml", "entity: Lead\ndescription: Someone who wrote to us.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: Their name. }\n  score: { type: number, description: How likely they buy. }\n  note: { type: string, description: The org's note. }\n");
    let v = json(&sam, &["validate"]);
    let e044: Vec<String> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "E044").map(|d| d["message"].as_str().unwrap().to_string()).collect();
    assert!(e044.iter().any(|m| m.starts_with("`note` already exists on Lead from space org;")), "{:?}", e044);
}

/// The 0.4.4 review, engineer 5: a base's extension that finds nothing in that base's own `uses:`
/// adds to nothing, and never lands on another base's entity of the same name.
#[test]
fn a_bases_dangling_extension_never_lands_on_another_bases_entity() {
    let f = Folder::new("dangling");
    let w = |rel: &str, text: &str| {
        let p = f.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    w("a/ontology.yaml", "name: a\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\n");
    w("a/types/lead.yaml", "entity: Lead\nextend: true\nproperties:\n  stray: { type: string, description: A field for nobody. }\n");
    w("b/ontology.yaml", "name: b\nversion: 0.1.0\nformat: 5\n");
    w("b/types/lead.yaml", "entity: Lead\ndescription: B's lead.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n");
    w("top/ontology.yaml", "name: top\nversion: 0.1.0\nformat: 5\npreview: [extend@1]\nuses:\n  - { space: a }\n  - { space: b }\n");
    let top = f.0.join("top");
    let v = json(&top, &["validate"]);
    let e044: Vec<String> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "E044").map(|d| d["message"].as_str().unwrap().to_string()).collect();
    assert!(e044.iter().any(|m| m.starts_with("Lead in uses/space-a/types/lead.yaml says `extend: true`, but space a uses no pack or space that defines Lead")), "{:?}", e044);
    let d = json(&top, &["describe", "Lead"]);
    assert_eq!(d["description"], "B's lead.", "{}", d);
    assert!(!d["properties"].as_array().unwrap().iter().any(|p| p["name"] == "stray"), "{}", d);
}
