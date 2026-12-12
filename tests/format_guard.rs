//! The format guard (Lorefile 0.3.5, `specs/2026-12-02-format-freeze.md`, moved to 0.4.x's one number
//! by format 5): every export says format 5 (N1), a save never writes another number (N3), the
//! everything fixture (N5), pinned verdicts (N7) and the written promise (N8). Through the real binary.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-guard-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn ok(out: Output, what: &str) -> Output {
    assert!(out.status.success(), "{} failed:\n{}{}", what, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    out
}

fn json(args: &[&str], dir: &Path) -> Json {
    let out = ok(bin().arg("--json").args(args).arg("--no-examples").arg("--dir").arg(dir).output().unwrap(), &format!("{:?} on {}", args, dir.display()));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn diags(dir: &Path) -> Vec<Json> {
    json(&["validate"], dir)["diagnostics"].as_array().cloned().unwrap_or_default()
}

/// The Turtle export's `lorefile:formatVersion`. Gated like its callers, so a caller without the
/// gate fails to compile in a build without RDF instead of failing when it runs (tests/README.md).
#[cfg(feature = "rdf")]
fn turtle_format(space: &Path, work: &Path) -> i64 {
    let ttl = work.join("space.ttl");
    ok(bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(space).arg("--out").arg(&ttl).output().unwrap(), "export --rdf");
    let t = fs::read_to_string(&ttl).unwrap();
    let at = t.find("formatVersion").unwrap_or_else(|| panic!("no formatVersion in the Turtle of {}", space.display()));
    t[at..].split_whitespace().nth(1).unwrap().trim_end_matches([';', '.']).parse().unwrap()
}

/// The format the Ossie export's Lorefile part says the space needs (1 when it says none).
fn ossie_format(space: &Path) -> u64 {
    let b = json(&["export", "--ossie"], space);
    let ext = b["semantic_model"]["nonportable_extensions"].as_array().unwrap().iter().find(|e| e["vendor_name"] == "lorefile").cloned().unwrap();
    ext["data"]["manifest"]["format"].as_u64().unwrap_or(1)
}

/// Exports `space` to Ossie in `work` and imports the three files back into `work/imp`.
fn ossie_round_trip(space: &Path, work: &Path) -> PathBuf {
    let out = work.join("exp");
    ok(bin().args(["export", "--ossie", "--include-private", "--no-examples", "--dir"]).arg(space).arg("--out").arg(&out).output().unwrap(), "export --ossie");
    let found: Vec<PathBuf> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).collect();
    let pick = |suffix: &str| found.iter().find(|p| p.to_string_lossy().ends_with(suffix)).cloned().unwrap_or_else(|| panic!("no {} in {:?}", suffix, found));
    let imp = work.join("imp");
    ok(bin().arg("import").arg("--from-ossie").arg(pick(".semantic_model.yaml")).arg("--ontology").arg(pick(".ontology.yaml")).arg("--mapping").arg(pick(".mapping.yaml")).arg("--into").arg(&imp).output().unwrap(), "import --from-ossie");
    imp
}

/// Exports `space` to Turtle in `work` and imports it back into `work/imp-ttl` (needs `rdf`, as
/// `turtle_format`).
#[cfg(feature = "rdf")]
fn turtle_round_trip(space: &Path, work: &Path) -> PathBuf {
    let ttl = work.join("space.ttl");
    ok(bin().args(["export", "--rdf", "--include-private", "--no-examples", "--dir"]).arg(space).arg("--out").arg(&ttl).output().unwrap(), "export --rdf");
    let imp = work.join("imp-ttl");
    ok(bin().arg("import").arg("--from-rdf").arg(&ttl).arg("--into").arg(&imp).output().unwrap(), "import --from-rdf");
    imp
}

// ---------------- N1: one function decides the format ----------------

/// Every shipped example and pack, and the older format fixtures. In 0.x each one's number was
/// pinned here (what 0.3.4's Turtle export said); in 0.4.x there is one number, and every export of
/// any of them says it: format 5, so a 0.x copy refuses the export (E019) instead of misreading it.
const SPACES: [&str; 20] = [
    "tests/fixtures/format2",
    "tests/fixtures/format3",
    "examples/b2b-sales",
    "examples/ecommerce",
    "examples/saas-pricing",
    "examples/supply-chain",
    "examples/supply-chain-parquet",
    "packs/agency-client-starter",
    "packs/airbyte",
    "packs/amplitude",
    "packs/crm",
    "packs/fivetran",
    "packs/gcp-billing-export",
    "packs/google-ads",
    "packs/google-sheets",
    "packs/meta-ads",
    "packs/personal",
    "packs/shopify",
    "packs/stripe",
    "packs/vercel",
];

#[test]
fn n1_every_export_says_format_5() {
    for rel in SPACES {
        let space = root().join(rel);
        let work = scratch(&format!("n1-{}", rel.replace('/', "-")));
        #[cfg(feature = "rdf")]
        assert_eq!(turtle_format(&space, &work), 5, "{}: the Turtle export's formatVersion", rel);
        assert_eq!(ossie_format(&space), 5, "{}: the Ossie export's format", rel);
        let w118: Vec<Json> = diags(&space).into_iter().filter(|d| d["code"] == "W118").collect();
        assert!(w118.is_empty(), "{}: W118 is retired in 0.4.x (W157 says to migrate): {:?}", rel, w118);
        let _ = fs::remove_dir_all(&work);
    }
}

#[test]
fn n1_every_shipped_example_and_pack_is_in_the_table() {
    // a new pack or example gets its row, so its exports are checked from its first release
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if !p.join("ontology.yaml").is_file() {
                continue;
            }
            let rel = format!("{}/{}", top, p.file_name().unwrap().to_string_lossy());
            assert!(SPACES.contains(&rel.as_str()), "{} has no row in SPACES", rel);
        }
    }
}

#[test]
fn n1_an_ossie_or_turtle_round_trip_writes_format_5() {
    // a rule on a field set (once a format 4 feature no one file could show): a format 5 space
    // round trips as format 5
    let space = scratch("n1-ossie-set");
    for (rel, text) in [
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 5\n"),
        ("fields/validity.yaml", "field_set: validity\ndescription: When a thing holds.\nproperties:\n  valid_from: { type: date, description: From. }\n  valid_to: { type: date, description: To. }\n"),
        ("types/shift.yaml", "entity: Shift\ndescription: One shift.\nincludes: [validity]\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
        ("constraints/validity.yaml", "constraints:\n  - { id: VA-001, name: Ends after it starts, applies_to: validity, rule: valid_to == null || valid_from <= valid_to, severity: block, rationale: A span runs forward. }\n"),
        ("actions/plan.yaml", "action: plan_shift\ndescription: Plan a shift.\ninputs: { shift: Shift }\n"),
    ] {
        let p = space.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    assert_eq!(ossie_format(&space), 5);
    let work = scratch("n1-ossie-set-out");
    let imp = ossie_round_trip(&space, &work);
    let manifest = fs::read_to_string(imp.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("format: 5"), "{}", manifest);
    assert!(diags(&imp).iter().all(|d| d["code"] != "W157" && d["code"] != "W118"), "{:?}", diags(&imp));
    #[cfg(feature = "rdf")]
    {
        assert_eq!(turtle_format(&space, &work), 5);
        let imp = turtle_round_trip(&space, &work);
        let manifest = fs::read_to_string(imp.join("ontology.yaml")).unwrap();
        assert!(manifest.contains("format: 5"), "{}", manifest);
    }
    let _ = fs::remove_dir_all(&space);
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn n2_every_pack_says_format_5_and_uses_no_preview() {
    for e in fs::read_dir(root().join("packs")).unwrap() {
        let p = e.unwrap().path();
        let Ok(m) = fs::read_to_string(p.join("ontology.yaml")) else { continue };
        let said: i64 = m.lines().find_map(|l| l.strip_prefix("format:")).map(|n| n.split('#').next().unwrap().trim().parse().unwrap()).unwrap_or(1);
        assert_eq!(said, 5, "{} says format {}: a shipped pack is format 5", p.display(), said);
        assert!(!m.lines().any(|l| l.starts_with("preview:")), "{}: a shipped pack never uses a preview", p.display());
    }
}

// ---------------- N3: every save asks the compiled space ----------------

/// One MCP session over stdio (`--allow-edit` when asked): one reply text per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<String> {
    use std::io::Write;
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
    let mut child = bin().args(&args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", serde_json::json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str::<Json>(l).unwrap()["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()).collect()
}

/// A format 5 space with a field set that a shift includes, and no rule on it yet.
fn rota(dir: &Path) {
    for (rel, text) in [
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 5\n"),
        ("fields/validity.yaml", "field_set: validity\ndescription: When a thing holds.\nproperties:\n  valid_from: { type: date, description: From. }\n  valid_to: { type: date, description: To. }\n"),
        ("types/shift.yaml", "entity: Shift\ndescription: One shift.\nincludes: [validity]\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
        ("actions/plan.yaml", "action: plan_shift\ndescription: Plan a shift.\ninputs: { shift: Shift }\n"),
    ] {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

const ON_THE_SET: &str = "constraints:\n  - { id: VA-001, name: Ends after it starts, applies_to: validity, rule: valid_to == null || valid_from <= valid_to, severity: block, rationale: A span runs forward. }\n";

fn w118(dir: &Path) -> Vec<String> {
    diags(dir).into_iter().filter(|d| d["code"] == "W118").map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

/// The `format:` lines a manifest says.
fn formats(text: &str) -> Vec<String> {
    text.lines().filter(|l| l.starts_with("format:")).map(|l| l.to_string()).collect()
}

#[test]
fn n3_a_save_keeps_format_5_and_writes_no_other_number() {
    // a rule on a field set through add_constraint (a format 4 feature 0.3.5 wrote the number for)
    let dir = scratch("n3-patch");
    rota(&dir);
    let r = mcp(&dir, true, &[("propose_patch", serde_json::json!({ "op": "add_constraint", "applies_to": "validity", "name": "Ends after it starts", "rule": "valid_to == null || valid_from <= valid_to", "severity": "block", "rationale": "A span runs forward.", "reason": "r" }))]);
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert_eq!(formats(&manifest), ["format: 5"], "{}\n{:?}", manifest, r);
    assert!(fs::read_dir(dir.join("constraints")).map(|d| d.count()).unwrap_or(0) > 0, "the rule was written: {:?}", r);
    assert!(w118(&dir).is_empty(), "{:?}", w118(&dir));
    let _ = fs::remove_dir_all(&dir);
    // by hand, then any save: still format 5, nothing asked
    let dir = scratch("n3-hand");
    rota(&dir);
    fs::write(dir.join("constraints.yaml"), ON_THE_SET).unwrap();
    assert!(w118(&dir).is_empty(), "{:?}", w118(&dir));
    let r = mcp(&dir, true, &[("propose_patch", serde_json::json!({ "op": "set_type_description", "type": "Shift", "text": "One shift on the rota.", "reason": "r" }))]);
    assert_eq!(formats(&fs::read_to_string(dir.join("ontology.yaml")).unwrap()), ["format: 5"], "{:?}", r);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn n3_propose_bundle_queues_no_manifest_change() {
    let dir = scratch("n3-bundle");
    rota(&dir);
    let r = mcp(&dir, false, &[("propose_bundle", serde_json::json!({ "files": [{ "path": "constraints/validity.yaml", "content": ON_THE_SET }], "reason": "the span rule" }))]);
    let j: Json = serde_json::from_str(&r[0]).unwrap_or_else(|_| panic!("{:?}", r));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j));
    let p: Json = serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap();
    assert!(!p["files"].as_array().unwrap().iter().any(|f| f["file"] == "ontology.yaml"), "nothing to raise in 0.4.x: {}", p["files"]);
    let _ = fs::remove_dir_all(&dir);
}

fn write_csvs(dir: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(dir).unwrap();
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
}

#[test]
fn n3_a_sheets_import_says_format_5() {
    // into a space: one proposal, which leaves ontology.yaml as it is
    let s = scratch("n3-sheets");
    let dir = s.join("rota");
    rota(&dir);
    let book = s.join("book");
    write_csvs(&book, &[("guardrails.csv", "id,applies_to,name,rule,severity,rationale\nVA-001,validity,Ends after it starts,valid_to == null || valid_from <= valid_to,block,A span runs forward.\n")]);
    ok(bin().args(["import", "--from-sheets"]).arg(&book).arg("--into").arg(&dir).args(["--by", "Priya"]).output().unwrap(), "import --from-sheets into a space");
    let queued: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().filter_map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).ok()?).ok()).collect();
    assert_eq!(queued.len(), 1, "{:?}", queued);
    assert!(!queued[0]["files"].as_array().unwrap().iter().any(|f| f["file"] == "ontology.yaml" && !f["content"].as_str().unwrap_or("").contains("format: 5")), "{}", queued[0]["files"]);

    // into a new folder: written, saying format 5
    let book = s.join("book2");
    write_csvs(
        &book,
        &[
            ("field_sets.csv", "set,field,type,description\nvalidity,valid_from,date,From.\nvalidity,valid_to,date,To.\n"),
            ("entities.csv", "name,description,key,includes\nShift,One shift.,id,validity\n"),
            ("fields.csv", "entity,field,type,description,key\nShift,id,string,The id.,true\n"),
            ("guardrails.csv", "id,applies_to,name,rule,severity,rationale\nVA-001,validity,Ends after it starts,valid_to == null || valid_from <= valid_to,block,A span runs forward.\n"),
        ],
    );
    let new = s.join("fresh");
    ok(bin().args(["import", "--from-sheets"]).arg(&book).arg("--into").arg(&new).args(["--by", "Priya"]).output().unwrap(), "import --from-sheets into a new folder");
    assert_eq!(formats(&fs::read_to_string(new.join("ontology.yaml")).unwrap()), ["format: 5"], "{}", fs::read_to_string(new.join("ontology.yaml")).unwrap());
    assert!(diags(&new).iter().all(|d| d["code"] != "W157" && d["code"] != "W118"), "{:?}", diags(&new));
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn n3_format_4_field_keys_are_plain_format_5_keys() {
    // a field's `sensitivity` or `decided` in a field set or on a link, and `overrides:`, marked a
    // space format 4 in 0.x; in format 5 they are keys like any other, and a save keeps format 5
    let cases: [(&str, &str); 3] = [
        ("fields/contact.yaml", "field_set: contact\ndescription: How to reach someone.\nproperties:\n  email: { type: string, description: Their address., sensitivity: personal }\n"),
        ("types/team.yaml", "entity: Team\ndescription: A team.\nproperties:\n  id: { type: string, key: true, description: The id. }\nrelationships:\n  staffs:\n    to: Shift\n    cardinality: one-to-many\n    description: The shifts it staffs.\n    properties:\n      since: { type: date, description: Since when., decided: [{ by: Ops lead, at: 2026-11-20, statement: Teams own their shifts. }] }\n"),
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 5\noverrides: [{ kind: entity, name: Shift, base: abc }]\n"),
    ];
    for (rel, text) in cases {
        let dir = scratch("n3-leaks");
        rota(&dir);
        fs::write(dir.join(rel), text).unwrap();
        assert!(w118(&dir).is_empty(), "{}: {:?}", rel, w118(&dir));
        let _ = fs::remove_dir_all(&dir);
        if rel == "ontology.yaml" {
            continue;
        }
        let dir = scratch("n3-leaks-save");
        rota(&dir);
        let r = mcp(&dir, true, &[("propose_change", serde_json::json!({ "file": rel, "content": text, "reason": "r" }))]);
        assert_eq!(formats(&fs::read_to_string(dir.join("ontology.yaml")).unwrap()), ["format: 5"], "{}: {:?}", rel, r);
        assert!(dir.join(rel).exists(), "{}: written: {:?}", rel, r);
        let _ = fs::remove_dir_all(&dir);
    }
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// One page request (`X-Lorefile: page`, the person's name): (status, body).
fn page(port: u16, path: &str, who: &str, body: &Json) -> (u16, Json) {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    let text = body.to_string();
    let req = format!("POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\nX-Lorefile: page\r\nX-Lorefile-Me: {}\r\n\r\n{}", path, port, text.len(), who, text);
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

#[test]
fn n3_a_page_save_to_a_draft_branch_keeps_format_5() {
    if !has_git() {
        return;
    }
    let s = scratch("n3-draft");
    let dir = s.join("spaces").join("rota");
    rota(&dir);
    for args in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["-c", "user.name=Dev", "-c", "user.email=dev@example.com", "commit", "-qm", "start"]] {
        git(&dir, args);
    }
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut child = bin().args(["serve", "--dir"]).arg(s.join("spaces")).args(["--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let body = serde_json::json!({ "op": "add_constraint", "applies_to": "validity", "name": "Ends after it starts", "rule": "valid_to == null || valid_from <= valid_to", "severity": "block", "rationale": "A span runs forward." });
    let (status, r) = page(port, "/api/patch?space=rota", "Vinay", &body);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(status, 200, "{}", r);
    assert_eq!(r["draft"]["branch"], "drafts/vinay", "{}", r);
    assert_eq!(formats(&git(&dir, &["show", "drafts/vinay:ontology.yaml"])), ["format: 5"], "the draft's ontology.yaml");
    assert!(git(&dir, &["show", "drafts/vinay:constraints/validity.yaml"]).contains("VA-"), "the rule is on the draft: {}", git(&dir, &["ls-tree", "-r", "--name-only", "drafts/vinay"]));
    assert!(!dir.join("constraints").exists(), "main is untouched until Publish");
    let _ = fs::remove_dir_all(&s);
}

// ---------------- N5: the everything fixture ----------------

fn everything() -> PathBuf {
    root().join("tests/fixtures/format5-everything")
}

/// Every definition a space has, by kind and name, read from its Ossie export (which lists them all,
/// its private ones too with `--include-private`).
fn definitions(space: &Path) -> Vec<String> {
    let b = json(&["export", "--ossie", "--include-private"], space);
    let mut out: Vec<String> = b["ontology"]["ontology"].as_array().unwrap().iter().map(|c| format!("concept {}", c["concept"].as_str().unwrap())).collect();
    let ext = b["semantic_model"]["nonportable_extensions"].as_array().unwrap().iter().find(|e| e["vendor_name"] == "lorefile").cloned().unwrap();
    for (list, key) in [("constraints", "id"), ("actions", "action"), ("functions", "function"), ("sources", "connection"), ("field_sets", "field_set"), ("glossary", "term")] {
        for x in ext["data"][list].as_array().into_iter().flatten() {
            out.push(format!("{} {}", list, x[key].as_str().unwrap_or("?")));
        }
    }
    out.extend(ext["data"]["metric_order"].as_array().into_iter().flatten().map(|m| format!("metric {}", m.as_str().unwrap())));
    out.sort();
    out
}

#[test]
fn n5_the_everything_fixture_validates_with_no_errors_and_no_warnings() {
    let ds = diags(&everything());
    // but W170, once: SU-003 calls app("invoice_risk", …), and the program was given no app function (#114)
    let (w170, rest): (Vec<&Json>, Vec<&Json>) = ds.iter().partition(|d| d["code"] == "W170");
    assert!(rest.is_empty(), "{:#?}", rest);
    assert!(w170.len() == 1 && w170[0]["message"].as_str().unwrap_or("").contains("app(\"invoice_risk\""), "{:#?}", w170);
    let base = diags(&root().join("tests/fixtures/format5-base"));
    assert!(base.is_empty(), "{:#?}", base);
    // format 4's fixture, read in memory: no error, W157, and W165 once for the key it keeps on purpose
    let four = diags(&root().join("tests/fixtures/format4-everything"));
    assert!(four.iter().all(|d| d["level"] != "error"), "{:#?}", four);
    let w165: Vec<&Json> = four.iter().filter(|d| d["code"] == "W165").collect();
    assert!(w165.len() == 1 && w165[0]["message"].as_str().unwrap_or("").contains("param `region` says `unit:`"), "{:#?}", w165);
    assert_eq!(four.iter().filter(|d| d["code"] == "W157").count(), 1, "{:#?}", four);
}

#[test]
fn n5_the_everything_fixture_survives_ossie_and_turtle_round_trips() {
    let before = definitions(&everything());
    assert!(before.len() > 40, "{:?}", before);
    let work = scratch("n5-ossie");
    let imp = ossie_round_trip(&everything(), &work);
    assert_eq!(definitions(&imp), before, "an Ossie round trip changed the definitions");
    let errors: Vec<Json> = diags(&imp).into_iter().filter(|d| d["level"] == "error").collect();
    assert!(errors.is_empty(), "{:?}", errors);
    assert!(fs::read_to_string(imp.join("ontology.yaml")).unwrap().contains("format: 5"));
    let _ = fs::remove_dir_all(&work);

    #[cfg(feature = "rdf")]
    {
        let work = scratch("n5-turtle");
        let imp = turtle_round_trip(&everything(), &work);
        assert_eq!(definitions(&imp), before, "a Turtle round trip changed the definitions");
        let errors: Vec<Json> = diags(&imp).into_iter().filter(|d| d["level"] == "error").collect();
        assert!(errors.is_empty(), "{:?}", errors);
        assert!(fs::read_to_string(imp.join("ontology.yaml")).unwrap().contains("format: 5"));
        let _ = fs::remove_dir_all(&work);
    }
}

// ---------------- N6: the fields each tool answers with ----------------

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

/// Every field path in an answer: `results[].id`, `summary`. A map keyed by names is listed by
/// those names, which the fixture fixes.
fn paths(prefix: &str, v: &Json, out: &mut std::collections::BTreeSet<String>) {
    match v {
        Json::Object(m) => {
            for (k, x) in m {
                let p = if prefix.is_empty() { k.clone() } else { format!("{}.{}", prefix, k) };
                out.insert(p.clone());
                paths(&p, x, out);
            }
        }
        Json::Array(a) => {
            for x in a {
                paths(&format!("{}[]", prefix), x, out);
            }
        }
        _ => {}
    }
}

/// `generated` equals `stability/<file>`, or the test fails with the lines that differ;
/// `LOREFILE_BLESS=1` writes it instead.
fn same_as_checked_in(file: &str, generated: &str, why: &str) {
    let path = root().join("stability").join(file);
    if std::env::var("LOREFILE_BLESS").map(|v| v == "1").unwrap_or(false) {
        fs::write(&path, generated).unwrap();
        return;
    }
    let have = fs::read_to_string(&path).unwrap_or_default();
    same_as(file, &have, generated, why);
}

/// `generated` equals `have` (a checked-in list, or the part of it this build can answer), or the
/// test fails with the lines that differ.
fn same_as(file: &str, have: &str, generated: &str, why: &str) {
    let h: std::collections::BTreeSet<&str> = have.lines().collect();
    let g: std::collections::BTreeSet<&str> = generated.lines().collect();
    let mut lines: Vec<String> = g.difference(&h).map(|l| format!("  + {}", l)).collect();
    lines.extend(h.difference(&g).map(|l| format!("  - {}", l)));
    assert!(have == generated, "\n\n{}\n\n{}\n\n(stability/{} differs from what the code answers.)\n", why, lines.join("\n"), file);
}

/// The baseline's lines for a tool in `stable` that `now` no longer has (STABILITY.md, rule 7: a
/// stable answer field is never removed; new ones may appear, an experimental tool's may go).
fn fields_lost(baseline: &str, now: &str, stable: &std::collections::BTreeSet<String>) -> Vec<String> {
    let have: std::collections::BTreeSet<&str> = now.lines().collect();
    baseline.lines().filter(|l| !l.starts_with('#')).filter(|l| l.split_whitespace().next().is_some_and(|t| stable.contains(t))).filter(|l| !have.contains(l)).map(|l| format!("  {}", l)).collect()
}

/// `fields_lost` against `stability/answers-0.4.txt` (written by the 0.4.0 commit), for the tools
/// STABILITY.md calls stable; empty while there is no baseline.
fn answer_fields_lost(now: &str) -> Vec<String> {
    let Ok(baseline) = fs::read_to_string(root().join("stability/answers-0.4.txt")) else { return vec![] };
    let page = fs::read_to_string(root().join("STABILITY.md")).unwrap();
    let stable = &page[page.find("## Stable").expect("a Stable section")..];
    let block = &stable[stable.find("MCP tools").expect("an MCP tools list")..];
    let tools: std::collections::BTreeSet<String> = block.lines().skip(1).take_while(|l| !l.trim().is_empty()).flat_map(|l| l.split(',')).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    assert!(tools.contains("validate") && tools.contains("summary"), "STABILITY.md's stable tools: {:?}", tools);
    fields_lost(&baseline, now, &tools)
}

/// A line of `stability/answers.txt` that only a build with DuckDB answers: the `tables` and
/// `query` tools, and the SQL `where_is` offers for sample rows read here.
fn with_duckdb_only(line: &str) -> bool {
    let mut words = line.split_whitespace();
    matches!((words.next(), words.next()), (Some("tables" | "query"), _) | (Some("where_is"), Some("sample.recipe.sql")))
}

#[test]
fn n6_a_stable_tools_answer_field_may_not_go() {
    let base = "# header\nsummary          (text)\nsearch           [].file\nsearch           [].kind\nquery            [].one\n";
    let stable: std::collections::BTreeSet<String> = ["summary", "search"].iter().map(|s| s.to_string()).collect();
    assert!(fields_lost(base, base, &stable).is_empty());
    assert!(fields_lost(base, &format!("{}search           [].grade\n", base), &stable).is_empty(), "a new field may appear");
    assert_eq!(fields_lost(base, "summary          (text)\nsearch           [].file\nquery            [].one\n", &stable), ["  search           [].kind"]);
    assert!(fields_lost(base, "summary          (text)\nsearch           [].file\nsearch           [].kind\n", &stable).is_empty(), "an experimental tool's field may go");
}

#[test]
fn n6_the_answer_fields_equal_the_checked_in_list() {
    // a copy of the fixture and its base, side by side, so nothing the server keeps lands in the repository
    let s = scratch("n6-answers");
    copy_dir(&everything(), &s.join("format4-everything"));
    copy_dir(&root().join("tests/fixtures/format4-base"), &s.join("format4-base"));
    let dir = s.join("format4-everything");
    let mut calls: Vec<(&str, Json)> = vec![
        ("summary", serde_json::json!({})),
        ("search", serde_json::json!({ "query": "project" })),
        ("list", serde_json::json!({ "kind": "entity" })),
        ("describe", serde_json::json!({ "name": "Project" })),
        ("neighbors", serde_json::json!({ "name": "Project" })),
        ("path", serde_json::json!({ "from": "Invoice", "to": "Client" })),
        ("constraints_for", serde_json::json!({ "name": "close_project" })),
        ("validate", serde_json::json!({ "action": "start_project", "inputs": { "project": "P-1", "person": "PE-1" } })),
        ("where_is", serde_json::json!({ "type": "Project" })),
        ("instances", serde_json::json!({ "type": "Office" })),
        ("match_file", serde_json::json!({ "file_name": "projects.csv", "columns": [{ "name": "project_id", "examples": ["P-1"] }, { "name": "budget", "examples": [12000] }] })),
    ];
    // `tables` and `query` answer from DuckDB: their fields are checked only in a build with it
    // (`with_duckdb_only`); every other tool's fields are checked in every build (tests/README.md)
    if cfg!(feature = "duckdb") {
        calls.push(("tables", serde_json::json!({})));
        calls.push(("query", serde_json::json!({ "sql": "select 1 as one" })));
    }
    use std::io::Write;
    let mut child = bin().args(["mcp", "--no-examples", "--dir"]).arg(&dir).env("LOREFILE_NOW", "2026-12-02T12:00:00Z").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", serde_json::json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Json> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), calls.len());
    let mut lines: Vec<String> = Vec::new();
    for ((tool, _), r) in calls.iter().zip(&replies) {
        assert!(r["result"]["isError"].as_bool() != Some(true), "{}: {}", tool, r);
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or("");
        match serde_json::from_str::<Json>(text) {
            Ok(v) => {
                let mut found = std::collections::BTreeSet::new();
                paths("", &v, &mut found);
                lines.extend(found.into_iter().map(|p| format!("{:<16} {}", tool, p).trim_end().to_string()));
            }
            Err(_) => lines.push(format!("{:<16} (text)", tool)),
        }
    }
    let mut file = String::from("# The fields each read tool answered with on tests/fixtures/format4-everything. Generated by\n# `LOREFILE_BLESS=1 cargo test --test format_guard n6`. Within 0.4.x a stable tool's field is never removed (STABILITY.md, rule 7); new ones may appear.\n");
    for l in lines {
        file.push_str(&l);
        file.push('\n');
    }
    let why = "An MCP answer changed shape. A new field is allowed; regenerate the list so the change shows in review, and say it in the CHANGELOG. A stable tool's field may not go within 0.4.x.";
    if cfg!(feature = "duckdb") {
        same_as_checked_in("answers.txt", &file, why);
    } else {
        // the checked-in list without what only DuckDB answers; never blessed from here, since that
        // would drop those lines
        let have = fs::read_to_string(root().join("stability/answers.txt")).unwrap();
        let without: String = have.lines().filter(|l| !with_duckdb_only(l)).map(|l| format!("{}\n", l)).collect();
        same_as("answers.txt", &without, &file, why);
    }
    // from the 0.4.0 commit on, answers-0.4.txt is the baseline: no stable tool loses a field it had
    // (in a build without DuckDB, but for what only DuckDB answers)
    let gone: Vec<String> = answer_fields_lost(&file).into_iter().filter(|l| cfg!(feature = "duckdb") || !with_duckdb_only(l)).collect();
    assert!(gone.is_empty(), "\n\nA stable tool's answer lost a field since 0.4.0 (STABILITY.md, rule 7):\n\n{}\n", gone.join("\n"));
    let _ = fs::remove_dir_all(&s);
}

// ---------------- N7: pinned verdicts ----------------

#[derive(serde::Deserialize, Clone)]
struct PinFile {
    space: String,
    now: String,
    /// `space_hash` of the space when its pins were blessed (0.3.6); empty in a release before it
    #[serde(default)]
    space_sha256: String,
    checks: Vec<Pin>,
}

/// The SHA-256 of a pinned space's files and of every base its `uses:` names (a shipped pack by
/// name, a space beside it), at any depth: a check's answer comes from those files as much as from
/// the code, so a pin fails when they change and nobody blessed the change. Every file counts
/// (rows in `data/` too) but Markdown and dot-files (`.lorefile/`, `.gitignore`), each by its path
/// from `top` and its bytes, with CRLF read as LF so a checkout that writes CRLF hashes the same.
fn space_hash(top: &Path, space: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut todo = vec![top.join(space)];
    while let Some(dir) = todo.pop() {
        if folders.contains(&dir) {
            continue;
        }
        let manifest = fs::read_to_string(dir.join("ontology.yaml")).or_else(|_| fs::read_to_string(dir.join("ontology.yml"))).unwrap_or_default();
        let m: serde_yaml::Value = serde_yaml::from_str(&manifest).unwrap_or(serde_yaml::Value::Null);
        for u in m["uses"].as_sequence().into_iter().flatten() {
            if let Some(p) = u["pack"].as_str() {
                todo.push(top.join("packs").join(p.trim()));
            }
            if let (Some(s), Some(beside)) = (u["space"].as_str(), dir.parent()) {
                todo.push(beside.join(s.trim()));
            }
        }
        folders.push(dir);
    }
    folders.sort();
    let mut h = Sha256::new();
    for dir in &folders {
        assert!(dir.is_dir(), "{} uses {}, which is not there", space, dir.display());
        for e in walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')) {
            let e = e.unwrap();
            if !e.file_type().is_file() || e.path().extension().is_some_and(|x| x == "md") {
                continue;
            }
            let rel = e.path().strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/");
            let bytes = fs::read(e.path()).unwrap();
            let mut lf = Vec::with_capacity(bytes.len());
            for (i, b) in bytes.iter().enumerate() {
                if !(*b == b'\r' && bytes.get(i + 1) == Some(&b'\n')) {
                    lf.push(*b);
                }
            }
            h.update(rel.as_bytes());
            h.update([0u8]);
            h.update((lf.len() as u64).to_le_bytes());
            h.update(lf);
        }
    }
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

#[derive(serde::Deserialize, Clone)]
struct Pin {
    pin: String,
    action: String,
    inputs: Vec<String>,
    #[serde(flatten)]
    outcome: Outcome,
}

/// What a check answered: the verdict and the rules it ran, failed, could not evaluate, skipped
/// and found waived for the row.
#[derive(serde::Deserialize, Clone, PartialEq, Debug, Default)]
struct Outcome {
    verdict: String,
    #[serde(default)]
    ran: Vec<String>,
    #[serde(default)]
    failed: Vec<String>,
    #[serde(default)]
    unknown: Vec<String>,
    #[serde(default)]
    skipped: Vec<String>,
    #[serde(default)]
    waived: Vec<String>,
}

fn pin_files() -> Vec<(PathBuf, PinFile)> {
    let dir = root().join("tests/fixtures/verdicts");
    let mut out: Vec<(PathBuf, PinFile)> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("yaml"))
        .map(|p| {
            let f: PinFile = serde_yaml::from_str(&fs::read_to_string(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {}", p.display(), e));
            (p, f)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The pin's outcome, and the whole answer `lorefile check --json` gave.
fn run_pin(f: &PinFile, p: &Pin) -> (Outcome, Json) {
    let out = bin().env("LOREFILE_NOW", &f.now).args(["--json", "check", &p.action]).args(&p.inputs).args(["--no-examples", "--dir"]).arg(root().join(&f.space)).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}: {}{}", p.pin, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    let ids = |keep: &dyn Fn(&Json) -> bool| -> Vec<String> {
        let mut v: Vec<String> = j["results"].as_array().into_iter().flatten().filter(|r| keep(r)).filter_map(|r| r["id"].as_str().map(String::from)).collect();
        v.sort();
        v.dedup();
        v
    };
    let mut skipped: Vec<String> = j["skipped"].as_array().into_iter().flatten().filter_map(|s| s["id"].as_str().map(String::from)).collect();
    skipped.sort();
    let outcome = Outcome {
        verdict: j["verdict"].as_str().unwrap_or("?").to_string(),
        ran: ids(&|_| true),
        failed: ids(&|r| r["passed"] == false && r["error"].is_null()),
        unknown: ids(&|r| !r["error"].is_null()),
        skipped,
        waived: ids(&|r| !r["waived"].is_null()),
    };
    (outcome, j)
}

/// Built without DuckDB, a rule that needs it answers unknown (STABILITY.md: the verdict a
/// `lorefile` built with the same features gives), and only that, as `tests/library_pins.rs`
/// allows: the same rules ran, were skipped and waived; every rule the pin calls unknown still is;
/// a rule unknown now held or failed in the pin, and says DuckDB is missing; the verdict is the
/// pin's or unknown, never a pass or a fail it wasn't. Always false in a build with DuckDB.
fn unknown_only_for_want_of_duckdb(want: &Outcome, got: &Outcome, answer: &Json) -> bool {
    if cfg!(feature = "duckdb") {
        return false;
    }
    let says_no_duckdb = |r: &Json| r["error"].as_str().is_none_or(|e| e.contains("without DuckDB") || e.contains("without the `duckdb` feature"));
    got.ran == want.ran
        && got.skipped == want.skipped
        && got.waived == want.waived
        && want.unknown.iter().all(|id| got.unknown.contains(id))
        && got.failed.iter().all(|id| want.failed.contains(id))
        && want.failed.iter().filter(|id| !got.failed.contains(id)).all(|id| got.unknown.contains(id))
        && (got.verdict == want.verdict || got.verdict == "unknown")
        && answer["results"].as_array().into_iter().flatten().filter(|r| !r["id"].as_str().is_some_and(|id| want.unknown.iter().any(|w| w == id))).all(says_no_duckdb)
}

/// A pin file written back with these outcomes and the space's hash (`LOREFILE_BLESS=1`), its
/// header kept.
fn render_pins(path: &Path, f: &PinFile, outcomes: &[Outcome], hash: &str) -> String {
    let text = fs::read_to_string(path).unwrap();
    let header: String = text.lines().take_while(|l| l.starts_with('#')).map(|l| format!("{}\n", l)).collect();
    let list = |v: &[String]| format!("[{}]", v.join(", "));
    let mut out = format!("{}space: {}\nnow: \"{}\"\nspace_sha256: {}\nchecks:\n", header, f.space, f.now, hash);
    for (p, o) in f.checks.iter().zip(outcomes) {
        out.push_str(&format!("  - pin: {}\n    action: {}\n    inputs:\n", p.pin, p.action));
        for i in &p.inputs {
            out.push_str(&format!("      - '{}'\n", i.replace('\'', "''")));
        }
        out.push_str(&format!("    verdict: {}\n    ran: {}\n    failed: {}\n    unknown: {}\n    skipped: {}\n    waived: {}\n", o.verdict, list(&o.ran), list(&o.failed), list(&o.unknown), list(&o.skipped), list(&o.waived)));
    }
    out
}

#[test]
fn n7_every_pinned_verdict_holds() {
    let bless = std::env::var("LOREFILE_BLESS").map(|v| v == "1").unwrap_or(false);
    assert!(!bless || cfg!(feature = "duckdb"), "bless the pins from a build with every feature: one without DuckDB would write unknown into them");
    let mut changed: Vec<String> = Vec::new();
    let mut edited: Vec<String> = Vec::new();
    let mut needs_duckdb = 0;
    for (path, f) in pin_files() {
        let answers: Vec<(Outcome, Json)> = f.checks.iter().map(|p| run_pin(&f, p)).collect();
        let outcomes: Vec<Outcome> = answers.iter().map(|(o, _)| o.clone()).collect();
        for (p, (o, answer)) in f.checks.iter().zip(&answers) {
            if &p.outcome != o {
                if unknown_only_for_want_of_duckdb(&p.outcome, o, answer) {
                    needs_duckdb += 1;
                    continue;
                }
                changed.push(format!("  {}: pinned {:?}\n  {}  answers {:?}", p.pin, p.outcome, " ".repeat(p.pin.len()), o));
            }
        }
        let hash = space_hash(root(), &f.space);
        if f.space_sha256 != hash {
            edited.push(format!("  {} (pinned in {})", f.space, path.strip_prefix(root()).unwrap_or(&path).display()));
        }
        if bless {
            fs::write(&path, render_pins(&path, &f, &outcomes, &hash)).unwrap();
        }
    }
    if needs_duckdb > 0 {
        eprintln!("{} pins answered unknown for a rule that needs DuckDB, as a build without it does", needs_duckdb);
    }
    assert!(
        bless || changed.is_empty(),
        "\n\nA check answers differently from its pin:\n\n{}\n\nA fix that changes a verdict ships with its five things (specs/2026-12-02-format-freeze.md, step 2a):\nwrite the new answer into the pin (LOREFILE_BLESS=1), and add a [[change]] naming the pin to stability/verdict-changes.toml.\n",
        changed.join("\n")
    );
    assert!(
        bless || edited.is_empty(),
        "\n\nA pinned space changed since its pins were blessed (its files, or a base it uses):\n\n{}\n\nEvery pin on it still answers as pinned (this test ran them). If the edit is meant, record the space as it is now\nwith LOREFILE_BLESS=1 cargo test --test format_guard n7, so the pin file's diff shows the change in review.\n",
        edited.join("\n")
    );
}

#[test]
fn n7_a_pin_file_keeps_its_spaces_hash_and_an_edit_moves_it() {
    // the hash a pin file keeps, on a scratch tree: a space that uses a pack and a space beside it
    let top = scratch("n7-hash");
    let put = |rel: &str, text: &str| {
        let p = top.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("spaces/shop/ontology.yaml", "name: shop\nformat: 4\nuses:\n  - { pack: base }\n  - { space: brand, prefix: Brand }\n");
    put("spaces/shop/types/order.yaml", "type: Order\n");
    put("spaces/shop/data/orders.csv", "order_id,total\nO1,10\n");
    put("spaces/brand/ontology.yaml", "name: brand\n");
    put("packs/base/ontology.yaml", "name: base\n");
    put("packs/other/ontology.yaml", "name: other\n");
    let was = space_hash(&top, "spaces/shop");
    // what a check can't read leaves it as it is: Markdown, dot-files, CRLF for LF, a pack it doesn't use
    put("spaces/shop/README.md", "# The shop\n");
    put("spaces/shop/.lorefile/proposals/1.json", "{}");
    put("spaces/shop/types/order.yaml", "type: Order\r\n");
    put("packs/other/ontology.yaml", "name: other, changed\n");
    assert_eq!(space_hash(&top, "spaces/shop"), was);
    // a row, a definition, the pack it uses and the space beside it each move it
    for (rel, text) in [("spaces/shop/data/orders.csv", "order_id,total\nO1,-10\n"), ("spaces/shop/types/order.yaml", "type: Order\ndescription: x\n"), ("packs/base/ontology.yaml", "name: base, changed\n"), ("spaces/brand/types/b.yaml", "type: B\n")] {
        let before = space_hash(&top, "spaces/shop");
        put(rel, text);
        assert_ne!(space_hash(&top, "spaces/shop"), before, "{}", rel);
    }
    let _ = fs::remove_dir_all(&top);

    // every pin file in the repository keeps one, and a released pin file without it still reads
    assert!(pin_files().iter().all(|(_, f)| f.space_sha256.len() == 64), "every pin file has its space_sha256 (LOREFILE_BLESS=1)");
    let old: PinFile = serde_yaml::from_str("space: x\nnow: \"2026-12-02T12:00:00Z\"\nchecks: []\n").unwrap();
    assert!(old.space_sha256.is_empty());
}

#[test]
fn n7_every_example_and_pack_has_a_pass_a_fail_and_an_unknown_pinned() {
    let files = pin_files();
    let verdicts = |space: &str| -> std::collections::BTreeSet<String> {
        files.iter().filter(|(_, f)| f.space == space).flat_map(|(_, f)| f.checks.iter().map(|p| if p.outcome.verdict == "warn" { "fail".to_string() } else { p.outcome.verdict.clone() })).collect()
    };
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if !p.join("ontology.yaml").is_file() {
                continue;
            }
            let space = format!("{}/{}", top, p.file_name().unwrap().to_string_lossy());
            let mut have = verdicts(&space);
            // the agency starter's settings rules need a client's params: its pass and unknown run on a client space made from it
            if space == "packs/agency-client-starter" {
                have.extend(verdicts("tests/fixtures/verdicts/spaces/agency-client"));
            }
            for want in ["pass", "fail", "unknown"] {
                assert!(have.contains(want), "{} has no pinned check that answers {} (tests/fixtures/verdicts/)", space, want);
            }
        }
    }
}

/// A pin as a release has it, or as it is now: the check it runs (space, clock, action and inputs,
/// in one line) and what it answers. A pin is the same pin only while its check is the same.
#[derive(Clone, PartialEq, Debug, Default)]
struct Pinned {
    check: String,
    outcome: Outcome,
}

fn pinned(f: &PinFile) -> Vec<(String, Pinned)> {
    f.checks.iter().map(|p| (p.pin.clone(), Pinned { check: format!("{} at {}: check {} {}", f.space, f.now, p.action, p.inputs.join(" ")), outcome: p.outcome.clone() })).collect()
}

/// One `[[change]]` of stability/verdict-changes.toml.
#[derive(Debug, Default, Clone)]
struct Change {
    id: String,
    since: String,
    direction: String,
    changelog: String,
    pins: Vec<String>,
}

/// The `[[change]]` tables of the file: `key = "text"` and `key = ["a", "b"]`, nothing else.
fn changes(text: &str) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line == "[[change]]" {
            out.push(Change::default());
            continue;
        }
        let (k, v) = line.split_once('=').unwrap_or_else(|| panic!("not `key = value`: {}", line));
        let v = v.trim();
        let text = || v.trim_matches('"').to_string();
        let c = out.last_mut().unwrap_or_else(|| panic!("a key before any [[change]]: {}", line));
        match k.trim() {
            "id" => c.id = text(),
            "since" => c.since = text(),
            "direction" => c.direction = text(),
            "changelog" => c.changelog = text(),
            "pins" => c.pins = v.trim_matches(|x| x == '[' || x == ']').split(',').map(|p| p.trim().trim_matches('"').to_string()).filter(|p| !p.is_empty()).collect(),
            "warning" => {}
            other => panic!("verdict-changes.toml: unknown key `{}`", other),
        }
    }
    out
}

fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).map(|x| x.parse().unwrap()).collect()
}

/// What is wrong between the pins at the last release (`old`, with its version), the pins now, the
/// announced changes and the CHANGELOG: a pin that moved, was re-aimed (its space, clock, action or
/// inputs changed) or was dropped with no line naming it, a line naming no pin, and a line whose
/// sentence the CHANGELOG doesn't carry under its version.
fn problems(old: &std::collections::BTreeMap<String, Pinned>, released: &str, now: &std::collections::BTreeMap<String, Pinned>, changes: &[Change], changelog: &str) -> Vec<String> {
    let mut out = Vec::new();
    let named = |pin: &str| changes.iter().any(|c| c.pins.iter().any(|p| p == pin) && version_key(&c.since) > version_key(released));
    for (pin, was) in old {
        if named(pin) {
            continue;
        }
        match now.get(pin) {
            None => out.push(format!("{} was pinned in {} and is gone, and no [[change]] since {} names it: a released pin stays", pin, released, released)),
            Some(is) if is.check != was.check => out.push(format!("{} runs another check than in {} (now `{}`, then `{}`), and no [[change]] since {} names it: a released pin keeps its check", pin, released, is.check, was.check, released)),
            Some(is) if is.outcome != was.outcome => out.push(format!("{} answers {:?} where {} answered {:?}, and no [[change]] since {} names it", pin, is.outcome.verdict, released, was.outcome.verdict, released)),
            Some(_) => {}
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for c in changes {
        if !ids.insert(c.id.clone()) {
            out.push(format!("two changes are called {}", c.id));
        }
        // `neither`: a key that reads differently, which may move a verdict either way (format 5, E4)
        if !matches!(c.direction.as_str(), "stricter" | "looser" | "neither") {
            out.push(format!("{}: direction is stricter, looser or neither, not `{}`", c.id, c.direction));
        }
        for p in &c.pins {
            if !now.contains_key(p) && !old.contains_key(p) {
                out.push(format!("{} names pin {}, which no file in tests/fixtures/verdicts/ has (nor had at {})", c.id, p, released));
            }
        }
        if c.pins.is_empty() {
            out.push(format!("{} names no pin", c.id));
        }
        // the version's own section of the CHANGELOG
        let head = format!("\n## {} ", c.since);
        let Some(at) = changelog.find(&head).or_else(|| changelog.find(&format!("\n## {}\n", c.since))) else {
            out.push(format!("{}: the CHANGELOG has no section for {}", c.id, c.since));
            continue;
        };
        let rest = &changelog[at + 1..];
        let section = &rest[..rest[3..].find("\n## ").map(|i| i + 3).unwrap_or(rest.len())];
        // from 0.3.5 on, under the fixed heading
        let place = if version_key(&c.since) > version_key("0.3.4") {
            match section.find("### Checks whose answer changes") {
                Some(i) => {
                    let s = &section[i + 4..];
                    &s[..s.find("\n### ").unwrap_or(s.len())]
                }
                None => {
                    out.push(format!("{}: the CHANGELOG's {} section has no \"### Checks whose answer changes\"", c.id, c.since));
                    continue;
                }
            }
        } else {
            section
        };
        if !place.contains(&c.changelog) {
            out.push(format!("{}: the CHANGELOG's {} section does not say \"{}\"", c.id, c.since, c.changelog));
        }
    }
    out
}

fn pinned_now() -> std::collections::BTreeMap<String, Pinned> {
    pin_files().into_iter().flat_map(|(_, f)| pinned(&f)).collect()
}

/// Is this tag a release (`vX.Y.Z`, no pre-release suffix)?
fn is_release(tag: &str) -> bool {
    tag.strip_prefix('v').map(|v| v.split('.').count() == 3 && v.split('.').all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))).unwrap_or(false)
}

/// The last release before this commit: the newest release tag not on HEAD, so the run on a
/// release's own tag compares it with the release before it (as scripts/format-guard.sh does).
fn last_release() -> Option<String> {
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(root()).args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let here = git(&["tag", "--points-at", "HEAD"]);
    let here: Vec<&str> = here.lines().collect();
    git(&["tag", "--list", "v*", "--sort=-v:refname"]).lines().find(|l| is_release(l) && !here.contains(l)).map(String::from)
}

/// The pins as the last release has them, when git and the tags are here.
fn pinned_at_release() -> (String, std::collections::BTreeMap<String, Pinned>) {
    let Some(tag) = last_release() else {
        return ("0.0.0".into(), Default::default());
    };
    let mut old = std::collections::BTreeMap::new();
    let listed = Command::new("git").arg("-C").arg(root()).args(["ls-tree", "--name-only", &tag, "tests/fixtures/verdicts/"]).output().unwrap();
    for file in String::from_utf8_lossy(&listed.stdout).lines().filter(|f| f.ends_with(".yaml")) {
        let shown = Command::new("git").arg("-C").arg(root()).args(["show", &format!("{}:{}", tag, file)]).output().unwrap();
        // a released pin file that doesn't read would drop its pins from the comparison unseen
        let f = serde_yaml::from_slice::<PinFile>(&shown.stdout).unwrap_or_else(|e| panic!("{} at {} does not read as a pin file ({}), so its pins can't be compared with the release", file, tag, e));
        old.extend(pinned(&f));
    }
    (tag[1..].to_string(), old)
}

#[test]
fn n7_a_pin_that_moved_since_the_release_has_its_line_and_its_changelog_sentence() {
    let (released, old) = pinned_at_release();
    let lines = changes(&fs::read_to_string(root().join("stability/verdict-changes.toml")).unwrap());
    assert!(lines.iter().any(|c| c.id == "0.3.4-links") && lines.iter().any(|c| c.id == "0.3.4-null-fields"), "{:?}", lines);
    let found = problems(&old, &released, &pinned_now(), &lines, &fs::read_to_string(root().join("CHANGELOG.md")).unwrap());
    assert!(found.is_empty(), "\n{}\n", found.join("\n"));
}

#[test]
fn n7_a_changed_pin_without_its_line_or_its_sentence_fails() {
    // on copies of the three files in a temp folder
    let s = scratch("n7-copies");
    fs::copy(root().join("stability/verdict-changes.toml"), s.join("verdict-changes.toml")).unwrap();
    fs::copy(root().join("CHANGELOG.md"), s.join("CHANGELOG.md")).unwrap();
    let old = pinned_now();
    let mut now = old.clone();
    now.get_mut("ecommerce/cancel_order/pass").unwrap().outcome.verdict = "fail".into();
    let read = |f: &str| fs::read_to_string(s.join(f)).unwrap();

    let found = problems(&old, "0.3.5", &now, &changes(&read("verdict-changes.toml")), &read("CHANGELOG.md"));
    assert!(found.iter().any(|p| p.contains("ecommerce/cancel_order/pass") && p.contains("no [[change]]")), "{:?}", found);

    let mut toml = read("verdict-changes.toml");
    toml.push_str("\n[[change]]\nid        = \"9.9.9-cancel\"\nsince     = \"9.9.9\"\ndirection = \"stricter\"\nwarning   = \"W156\"\nchangelog = \"A delivered order no longer cancels.\"\npins      = [\"ecommerce/cancel_order/pass\"]\n");
    fs::write(s.join("verdict-changes.toml"), &toml).unwrap();
    let found = problems(&old, "0.3.5", &now, &changes(&read("verdict-changes.toml")), &read("CHANGELOG.md"));
    assert_eq!(found.len(), 1, "{:?}", found);
    assert!(found[0].contains("9.9.9-cancel") && found[0].contains("no section"), "{:?}", found);

    let log = read("CHANGELOG.md").replacen("# Changelog\n", "# Changelog\n\n## 9.9.9 (unreleased)\n\n### Upgrading\n\n- Something.\n", 1);
    fs::write(s.join("CHANGELOG.md"), &log).unwrap();
    let found = problems(&old, "0.3.5", &now, &changes(&read("verdict-changes.toml")), &read("CHANGELOG.md"));
    assert!(found.len() == 1 && found[0].contains("Checks whose answer changes"), "{:?}", found);

    let log = read("CHANGELOG.md").replacen("- Something.\n", "- Something.\n\n### Checks whose answer changes\n\n- **A delivered order no longer cancels.** Stricter.\n", 1);
    fs::write(s.join("CHANGELOG.md"), &log).unwrap();
    let found = problems(&old, "0.3.5", &now, &changes(&read("verdict-changes.toml")), &read("CHANGELOG.md"));
    assert!(found.is_empty(), "{:?}", found);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn n7_a_released_pin_cannot_be_dropped_or_re_aimed_unseen() {
    let old = pinned_now();
    let lines = changes(&fs::read_to_string(root().join("stability/verdict-changes.toml")).unwrap());
    let log = fs::read_to_string(root().join("CHANGELOG.md")).unwrap();

    // dropped: the pin is gone
    let mut now = old.clone();
    now.remove("ecommerce/cancel_order/pass");
    let found = problems(&old, "0.3.5", &now, &lines, &log);
    assert!(found.len() == 1 && found[0].contains("ecommerce/cancel_order/pass") && found[0].contains("is gone"), "{:?}", found);

    // re-aimed: same name and answer, other inputs (or clock, or action)
    let mut now = old.clone();
    now.get_mut("ecommerce/cancel_order/pass").unwrap().check.push_str(" --kind x=Other");
    let found = problems(&old, "0.3.5", &now, &lines, &log);
    assert!(found.len() == 1 && found[0].contains("ecommerce/cancel_order/pass") && found[0].contains("another check"), "{:?}", found);

    // a line since the release naming it lets either through (its sentence is checked as for any line)
    let mut with = lines.clone();
    with.push(Change { id: "9.9.9-cancel".into(), since: "9.9.9".into(), direction: "stricter".into(), changelog: "x".into(), pins: vec!["ecommerce/cancel_order/pass".into()] });
    let mut dropped = old.clone();
    dropped.remove("ecommerce/cancel_order/pass");
    let found = problems(&old, "0.3.5", &dropped, &with, &log);
    assert!(found.iter().all(|p| p.contains("9.9.9-cancel") && p.contains("no section")), "{:?}", found);
}

#[test]
fn n7_the_release_compared_with_is_never_this_commits_own_tag() {
    // the run on a release's tag compares it with the release before it
    if let Some(tag) = last_release() {
        let here = Command::new("git").arg("-C").arg(root()).args(["tag", "--points-at", "HEAD"]).output().unwrap();
        assert!(!String::from_utf8_lossy(&here.stdout).lines().any(|l| l == tag), "{} is on HEAD", tag);
    }
    assert!(is_release("v0.3.5") && !is_release("v0.3.5-rc.1") && !is_release("v1.0") && !is_release("vx.y.z"));
}

/// A scratch git repository for scripts/format-guard.sh, the step ci.yml and release.yml run.
struct GuardRepo {
    dir: PathBuf,
}

impl GuardRepo {
    fn new(name: &str) -> GuardRepo {
        let r = GuardRepo { dir: scratch(name) };
        r.git(&["init", "-q"]);
        r.git(&["checkout", "-q", "-b", "main"]);
        r
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git").arg("-C").arg(&self.dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "tag.gpgSign=false", "-c", "commit.gpgSign=false"]).args(args).output().unwrap();
        assert!(o.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Write the list (or other files) and commit; the new commit's id.
    fn commit(&self, files: &[(&str, &str)], message: &str) -> String {
        for (rel, text) in files {
            let p = self.dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// The guard with the tags and `main` already here; `frozen` is FROZEN's "N:commit" pairs.
    fn guard(&self, frozen: &str) -> (bool, String) {
        self.guard_with(frozen, Some("refs/heads/main"))
    }

    /// The guard with `main` named as `main`, or as the script names it (`None`).
    fn guard_with(&self, frozen: &str, main: Option<&str>) -> (bool, String) {
        let mut c = Command::new("sh");
        c.arg(root().join("scripts/format-guard.sh")).current_dir(&self.dir).env("FORMAT_GUARD_NO_FETCH", "1").env("FORMAT_GUARD_FROZEN", frozen).env_remove("FORMAT_GUARD_MAIN");
        if let Some(m) = main {
            c.env("FORMAT_GUARD_MAIN", m);
        }
        let o = c.output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }
}

impl Drop for GuardRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

const LIST: &str = "stability/format-4.txt";

#[test]
fn n4_the_ci_format_guard_compares_with_the_last_release_and_fails_on_an_edit_or_a_removal() {
    if !has_git() {
        return;
    }
    // the release tags alone (no frozen copy named)
    let r = GuardRepo::new("n4-guard");
    let list = r.dir.join(LIST);
    r.commit(&[(LIST, "action.name  text\n")], "one");
    assert!(r.guard("").0, "no release yet: {}", r.guard("").1);
    r.git(&["tag", "-a", "v0.3.5", "-m", "0.3.5"]);
    let (passed, said) = r.guard("");
    assert!(passed && said.contains("the last release before it: none"), "on the first release's own tag: {}", said);

    r.commit(&[(LIST, "action.name  text\naction.approvals  list of text\n")], "an edit");
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("differs from the one released in v0.3.5"), "an edit after the release: {}", said);
    // the same edit carrying the next release's tag is still compared with v0.3.5
    r.git(&["tag", "-a", "v0.3.6", "-m", "0.3.6"]);
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("the last release before it: v0.3.5"), "an edit on its own tag: {}", said);

    // put back, then removed
    r.commit(&[(LIST, "action.name  text\n")], "put back");
    r.git(&["tag", "-d", "v0.3.6"]);
    assert!(r.guard("").0, "the list as released: {}", r.guard("").1);
    r.git(&["rm", "-q", LIST]);
    r.git(&["commit", "-qm", "removed"]);
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("is gone"), "a removed list: {}", said);
    // a list no release has yet may change (git took the empty folder away with the file)
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    r.commit(&[(LIST, "action.name  text\n"), ("stability/format-5.txt", "entity.name  text\n")], "five");
    let (passed, said) = r.guard("");
    assert!(passed && said.contains("format-5.txt is not in v0.3.5 yet"), "an unreleased list: {}", said);
}

#[test]
fn n4_the_guard_trusts_no_tag_off_main_and_holds_a_frozen_list_to_its_first_copy() {
    if !has_git() {
        return;
    }
    // a frozen list with no release tag at all (0.3.5 and 0.3.6 were never tagged): its first copy
    let r = GuardRepo::new("n4-frozen");
    let first = r.commit(&[(LIST, "action.name  text\n")], "the first frozen copy");
    let frozen = format!("4:{}", first);
    let (passed, said) = r.guard(&frozen);
    assert!(passed && said.contains("format-4.txt is as first frozen"), "{}", said);
    r.commit(&[(LIST, "action.name  text\naction.approvals  list of text\n")], "an edit, no tag anywhere");
    let (passed, said) = r.guard(&frozen);
    assert!(!passed && said.contains("differs from its first frozen copy"), "no tag and an edit: {}", said);
    // a release tag made on the edited commit, and a commit after it: the tag agrees, the first copy doesn't
    r.git(&["tag", "-a", "v0.3.6", "-m", "0.3.6"]);
    r.commit(&[("README.md", "after the bad tag\n")], "later");
    let (passed, said) = r.guard(&frozen);
    assert!(!passed && said.contains("the last release before it: v0.3.6") && said.contains("differs from its first frozen copy"), "a bad tag on main: {}", said);
    // a frozen list removed
    r.git(&["rm", "-q", LIST]);
    r.git(&["commit", "-qm", "removed"]);
    let (passed, said) = r.guard(&frozen);
    assert!(!passed && said.contains("is frozen") && said.contains("is gone"), "{}", said);
    drop(r);

    // a release tag moved off main (onto a side branch's commit with an edited list)
    let r = GuardRepo::new("n4-off-main");
    let first = r.commit(&[(LIST, "action.name  text\n")], "one");
    r.git(&["tag", "-a", "v0.3.5", "-m", "0.3.5"]);
    r.git(&["checkout", "-q", "-b", "side"]);
    let side = r.commit(&[(LIST, "action.name  text\naction.approvals  list of text\n")], "on a side branch");
    r.git(&["checkout", "-q", "main"]);
    r.commit(&[(LIST, "action.name  text\naction.approvals  list of text\n")], "the same edit on main");
    assert!(!r.guard("").0, "compared with v0.3.5 on main, the edit fails");
    r.git(&["tag", "-a", "-f", "v0.3.5", "-m", "0.3.5, moved", &side]);
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("v0.3.5 names") && said.contains("which is not on main"), "a tag moved off main: {}", said);
    // a tag that names no commit here
    r.git(&["tag", "-d", "v0.3.5"]);
    fs::write(r.dir.join(".git/refs/tags/v0.3.5"), "1111111111111111111111111111111111111111\n").unwrap();
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("names no commit that is here"), "a tag with no commit: {}", said);
    fs::remove_file(r.dir.join(".git/refs/tags/v0.3.5")).unwrap();
    // a release tag on this commit, which main doesn't have
    r.git(&["checkout", "-q", "side"]);
    r.git(&["tag", "-a", "v0.3.7", "-m", "0.3.7"]);
    let (passed, said) = r.guard("");
    assert!(!passed && said.contains("v0.3.7 is on this commit") && said.contains("not on main"), "a release tagged off main: {}", said);
    // a first frozen copy named off main
    r.git(&["checkout", "-q", "main"]);
    let (passed, said) = r.guard(&format!("4:{}", side));
    assert!(!passed && said.contains("which is not on main"), "a frozen copy off main: {}", said);
    let (passed, said) = r.guard(&format!("4:{}", first));
    assert!(!passed && said.contains("differs from its first frozen copy"), "{}", said);
    drop(r);

    // no main at all: refused in words, never passed
    let r = GuardRepo::new("n4-no-main");
    r.commit(&[(LIST, "action.name  text\n")], "one");
    let (passed, said) = r.guard_with("", None);
    assert!(!passed && said.contains("There is no refs/remotes/origin/main here"), "{}", said);
}

#[test]
fn n4_a_tag_named_origin_main_does_not_stand_in_for_main() {
    if !has_git() {
        return;
    }
    // main where CI has it (refs/remotes/origin/main), and a release tagged on a side commit
    let r = GuardRepo::new("n4-origin-main-tag");
    let first = r.commit(&[(LIST, "action.name  text\n")], "the first frozen copy");
    let frozen = format!("4:{}", first);
    r.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    assert!(r.guard_with(&frozen, None).0, "on main: {}", r.guard_with(&frozen, None).1);
    r.git(&["checkout", "-q", "-b", "side"]);
    r.commit(&[("README.md", "a side commit\n")], "on a side branch");
    r.git(&["tag", "-a", "v0.3.7", "-m", "0.3.7"]);
    let (passed, said) = r.guard_with(&frozen, None);
    assert!(!passed && said.contains("v0.3.7 is on this commit") && said.contains("not on main"), "a release tagged off main: {}", said);
    // a tag called origin/main on that commit: git reads a bare `origin/main` as this tag before
    // the remote branch, so the old default took the side commit for main and passed
    r.git(&["tag", "origin/main"]);
    let (passed, said) = r.guard_with(&frozen, Some("origin/main"));
    assert!(passed, "the hole this closes: a bare origin/main is the tag: {}", said);
    // the script names main in full, and the tag stands in for nothing
    let (passed, said) = r.guard_with(&frozen, None);
    assert!(!passed && said.contains("v0.3.7 is on this commit") && said.contains("not on main"), "a tag named origin/main: {}", said);
}

#[test]
fn n4_the_guard_names_format_4s_first_frozen_copy_and_main_in_full_and_no_workflow_overrides_them() {
    // A guard kept in the repository it guards can be edited with what it guards: emptying FROZEN in
    // the commit that edits format-4.txt would pass the job. This test makes that a change to two
    // files, and to a line a reviewer reads (RELEASING.md asks about both).
    let script = fs::read_to_string(root().join("scripts/format-guard.sh")).unwrap();
    let frozen = script.lines().find(|l| l.starts_with("FROZEN=")).expect("format-guard.sh sets FROZEN");
    let pairs = frozen.strip_prefix("FROZEN=${FORMAT_GUARD_FROZEN-\"").and_then(|r| r.strip_suffix("\"}")).unwrap_or_else(|| panic!("FROZEN's default is a quoted list of pairs: {}", frozen));
    // format 4's first frozen copy is the commit main released 0.3.5 from, and format 5's the commit
    // main released 0.4.0 from (the v0.4.0 tag), each for good: a later format adds its pair beside
    // them, never in their place
    let pairs: Vec<&str> = pairs.split_whitespace().collect();
    assert!(pairs.contains(&"4:d52dbf4c24c6eaf737f077254886d35480395c05"), "format 4's first frozen copy is d52dbf4: {}", frozen);
    assert!(pairs.contains(&"5:f02fedcec0fca6bee1d8c0f5156e4cdee598d018"), "format 5's first frozen copy is f02fedc, the v0.4.0 tag's commit: {}", frozen);
    let pair = regex::Regex::new(r"^([0-9]+):[0-9a-f]{40}$").unwrap();
    for p in &pairs {
        let n = &pair.captures(p).unwrap_or_else(|| panic!("a pair is N:<full commit id>: {}", p))[1];
        assert!(root().join(format!("stability/format-{}.txt", n)).exists(), "FROZEN names format {}, which has no list", n);
    }
    assert!(script.lines().any(|l| l == "main=${FORMAT_GUARD_MAIN:-refs/remotes/origin/main}"), "the guard names main in full");
    // the variables are for tests/format_guard.rs only
    for wf in [".github/workflows/ci.yml", ".github/workflows/release.yml"] {
        let text = fs::read_to_string(root().join(wf)).unwrap();
        assert!(text.contains("scripts/format-guard.sh"), "{} runs the guard", wf);
        assert!(!text.contains("FORMAT_GUARD_"), "{} sets one of the guard's test-only variables", wf);
    }
}

#[test]
fn n4_the_guard_fetches_main_and_the_tags_in_a_shallow_clone_and_makes_it_whole() {
    if !has_git() {
        return;
    }
    // the way CI's checkout leaves a clone without fetch-depth: 0, from a scratch "remote"
    let r = GuardRepo::new("n4-remote");
    let first = r.commit(&[(LIST, "action.name  text\n")], "one");
    r.git(&["tag", "-a", "v0.3.5", "-m", "0.3.5"]);
    r.commit(&[("README.md", "two\n")], "two");
    let clone = scratch("n4-clone");
    let _ = fs::remove_dir_all(&clone);
    let url = format!("file://{}", r.dir.display());
    let o = Command::new("git").args(["clone", "-q", "--depth=1", "--no-tags", &url]).arg(&clone).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let git = |args: &[&str]| String::from_utf8_lossy(&Command::new("git").arg("-C").arg(&clone).args(args).output().unwrap().stdout).trim().to_string();
    assert_eq!(git(&["rev-parse", "--is-shallow-repository"]), "true");
    let o = Command::new("sh").arg(root().join("scripts/format-guard.sh")).current_dir(&clone).env("FORMAT_GUARD_FROZEN", format!("4:{}", first)).output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success() && said.contains("the last release before it: v0.3.5") && said.contains("is as first frozen"), "{}", said);
    assert_eq!(git(&["rev-parse", "--is-shallow-repository"]), "false", "the clone is whole afterwards");
    let _ = fs::remove_dir_all(&clone);
}

// ---------------- N8: the promise in writing ----------------

#[test]
fn n8_version_says_the_file_format() {
    let out = ok(bin().arg("--version").output().unwrap(), "--version");
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // then how this build keeps history (#54, from 0.4.6) and the previews this copy has, when it has
    // any (format freeze spec, 1d; from 0.4.4): `lorefile 0.4.6 (file format 5; history: built-in;
    // previews: extend@1, review-by@1, origin-policy@1)`
    let re = regex::Regex::new(r"^lorefile \d+\.\d+\.\d+ \(file format 5; history: (built-in|git program)(; previews: [a-z0-9@, _-]+)?\)$").unwrap();
    assert!(re.is_match(&line), "{}", line);
    assert!(line.contains("previews: extend@1"), "{}", line);
    let built_in = line.contains("; history: built-in");
    assert_eq!(built_in, cfg!(feature = "git-builtin"), "{}", line);
}

#[test]
fn n8_every_file_stability_md_names_exists() {
    let text = fs::read_to_string(root().join("STABILITY.md")).unwrap();
    let re = regex::Regex::new(r"`((?:stability|tests/fixtures|specs)/[A-Za-z0-9._/\-]+)`").unwrap();
    let named: Vec<String> = re.captures_iter(&text).map(|c| c[1].to_string()).collect();
    assert!(named.iter().any(|n| n == "stability/format-4.txt") && named.iter().any(|n| n == "stability/mcp.txt"), "{:?}", named);
    for n in &named {
        assert!(root().join(n).exists(), "STABILITY.md names {}, which is not in the repository", n);
    }
    // and the README's format section points at it
    assert!(fs::read_to_string(root().join("README.md")).unwrap().contains("[STABILITY.md](STABILITY.md)"));
}
