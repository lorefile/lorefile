//! The format guard (Lorefile 0.3.5, `specs/2026-12-02-format-freeze.md`): one function decides a
//! space's format number (N1), every save asks the compiled space for it (N3), the everything
//! fixture (N5), pinned verdicts (N7) and the written promise (N8). Through the real binary.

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

/// The Turtle export's `lorefile:formatVersion`.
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
    ok(bin().args(["export", "--ossie", "--no-examples", "--dir"]).arg(space).arg("--out").arg(&out).output().unwrap(), "export --ossie");
    let found: Vec<PathBuf> = fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).collect();
    let pick = |suffix: &str| found.iter().find(|p| p.to_string_lossy().ends_with(suffix)).cloned().unwrap_or_else(|| panic!("no {} in {:?}", suffix, found));
    let imp = work.join("imp");
    ok(bin().arg("import").arg("--from-ossie").arg(pick(".semantic_model.yaml")).arg("--ontology").arg(pick(".ontology.yaml")).arg("--mapping").arg(pick(".mapping.yaml")).arg("--into").arg(&imp).output().unwrap(), "import --from-ossie");
    imp
}

/// Exports `space` to Turtle in `work` and imports it back into `work/imp-ttl`.
fn turtle_round_trip(space: &Path, work: &Path) -> PathBuf {
    let ttl = work.join("space.ttl");
    ok(bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(space).arg("--out").arg(&ttl).output().unwrap(), "export --rdf");
    let imp = work.join("imp-ttl");
    ok(bin().arg("import").arg("--from-rdf").arg(&ttl).arg("--into").arg(&imp).output().unwrap(), "import --from-rdf");
    imp
}

// ---------------- N1: one function decides the format ----------------

/// The number each shipped space and format fixture needs, as Lorefile 0.3.4's Turtle export said
/// it (`lorefile:formatVersion`, worked out by the code `Ontology::format_needed` replaced). The
/// Shopify pack says `format: 3` and needs 1.
const BEFORE: [(&str, i64); 19] = [
    ("tests/fixtures/format2", 2),
    ("tests/fixtures/format3", 3),
    ("examples/b2b-sales", 1),
    ("examples/ecommerce", 1),
    ("examples/saas-pricing", 1),
    ("examples/supply-chain", 1),
    ("examples/supply-chain-parquet", 1),
    ("packs/agency-client-starter", 4),
    ("packs/airbyte", 4),
    ("packs/amplitude", 4),
    ("packs/crm", 4),
    ("packs/fivetran", 4),
    ("packs/gcp-billing-export", 4),
    ("packs/google-ads", 3),
    ("packs/google-sheets", 4),
    ("packs/meta-ads", 3),
    ("packs/shopify", 1),
    ("packs/stripe", 4),
    ("packs/vercel", 4),
];

#[test]
fn n1_every_fixture_example_and_pack_gets_the_same_number_as_before() {
    for (rel, want) in BEFORE {
        let space = root().join(rel);
        let work = scratch(&format!("n1-{}", rel.replace('/', "-")));
        assert_eq!(turtle_format(&space, &work), want, "{}: the Turtle export's formatVersion changed", rel);
        assert_eq!(ossie_format(&space) as i64, want, "{}: the Ossie export's format is not the one the space needs", rel);
        let w118: Vec<Json> = diags(&space).into_iter().filter(|d| d["code"] == "W118").collect();
        assert!(w118.is_empty(), "{}: {:?}", rel, w118);
        let _ = fs::remove_dir_all(&work);
    }
}

#[test]
fn n1_every_shipped_example_and_pack_is_in_the_table() {
    // a new pack or example gets its row, so its number is pinned from its first release
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let p = e.unwrap().path();
            if !p.join("ontology.yaml").is_file() {
                continue;
            }
            let rel = format!("{}/{}", top, p.file_name().unwrap().to_string_lossy());
            // the personal pack is being built beside this release; it gets its row when it lands
            if rel == "packs/personal" {
                continue;
            }
            assert!(BEFORE.iter().any(|(r, _)| *r == rel), "{} has no row in BEFORE", rel);
        }
    }
}

#[test]
fn n1_an_ossie_round_trip_keeps_the_number_a_single_file_cannot_show() {
    // a rule on a field set needs format 4, and no one file says so: the export carries the number
    let space = scratch("n1-ossie-set");
    for (rel, text) in [
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 4\n"),
        ("fields/validity.yaml", "field_set: validity\ndescription: When a thing holds.\nproperties:\n  valid_from: { type: date, description: From. }\n  valid_to: { type: date, description: To. }\n"),
        ("types/shift.yaml", "type: Shift\ndescription: One shift.\nincludes: [validity]\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
        ("constraints/validity.yaml", "constraints:\n  - { id: VA-001, name: Ends after it starts, applies_to: validity, rule: valid_to == null || valid_from <= valid_to, severity: block, rationale: A span runs forward. }\n"),
        ("actions/plan.yaml", "action: plan_shift\ndescription: Plan a shift.\ninputs: { shift: Shift }\n"),
    ] {
        let p = space.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    assert_eq!(ossie_format(&space), 4);
    let work = scratch("n1-ossie-set-out");
    let imp = ossie_round_trip(&space, &work);
    let manifest = fs::read_to_string(imp.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("format: 4"), "{}", manifest);
    let w118: Vec<Json> = diags(&imp).into_iter().filter(|d| d["code"] == "W118").collect();
    assert!(w118.is_empty(), "{:?}", w118);
    // Turtle says the number (`formatVersion 4`), and its import, which compiles, writes it
    assert_eq!(turtle_format(&space, &work), 4);
    let imp = turtle_round_trip(&space, &work);
    let manifest = fs::read_to_string(imp.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("format: 4"), "{}", manifest);
    let _ = fs::remove_dir_all(&space);
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn n2_every_pack_says_at_least_the_format_it_needs() {
    for e in fs::read_dir(root().join("packs")).unwrap() {
        let p = e.unwrap().path();
        let Ok(m) = fs::read_to_string(p.join("ontology.yaml")) else { continue };
        let said: i64 = m.lines().find_map(|l| l.strip_prefix("format:")).map(|n| n.trim().parse().unwrap()).unwrap_or(1);
        let work = scratch(&format!("n2-pack-{}", p.file_name().unwrap().to_string_lossy()));
        let need = turtle_format(&p, &work);
        assert!(said >= need, "{} says format {} and needs {}", p.display(), said, need);
        let _ = fs::remove_dir_all(&work);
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

/// A format 3 space with a field set that a shift includes, and no rule on it yet.
fn rota(dir: &Path) {
    for (rel, text) in [
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 3\n"),
        ("fields/validity.yaml", "field_set: validity\ndescription: When a thing holds.\nproperties:\n  valid_from: { type: date, description: From. }\n  valid_to: { type: date, description: To. }\n"),
        ("types/shift.yaml", "type: Shift\ndescription: One shift.\nincludes: [validity]\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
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

#[test]
fn n3_a_rule_on_a_field_set_saved_through_add_constraint_writes_format_4_in_the_same_save() {
    let dir = scratch("n3-patch");
    rota(&dir);
    let r = mcp(&dir, true, &[("propose_patch", serde_json::json!({ "op": "add_constraint", "applies_to": "validity", "name": "Ends after it starts", "rule": "valid_to == null || valid_from <= valid_to", "severity": "block", "rationale": "A span runs forward.", "reason": "r" }))]);
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(manifest.contains("format: 4"), "{}\n{:?}", manifest, r);
    assert!(w118(&dir).is_empty(), "{:?}", w118(&dir));
    let _ = fs::remove_dir_all(&dir);

    // by hand: W118 names it, and the next save of anything writes the number
    let dir = scratch("n3-hand");
    rota(&dir);
    fs::write(dir.join("constraints.yaml"), ON_THE_SET).unwrap();
    assert!(w118(&dir).iter().any(|m| m.contains("a rule on a field set") && m.contains("add `format: 4`")), "{:?}", w118(&dir));
    let r = mcp(&dir, true, &[("propose_patch", serde_json::json!({ "op": "set_type_description", "type": "Shift", "text": "One shift on the rota.", "reason": "r" }))]);
    assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("format: 4"), "{:?}", r);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn n3_propose_bundle_queues_ontology_yaml_with_the_number() {
    let dir = scratch("n3-bundle");
    rota(&dir);
    let r = mcp(&dir, false, &[("propose_bundle", serde_json::json!({ "files": [{ "path": "constraints/validity.yaml", "content": ON_THE_SET }], "reason": "the span rule" }))]);
    let j: Json = serde_json::from_str(&r[0]).unwrap_or_else(|_| panic!("{:?}", r));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j));
    let p: Json = serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap();
    let manifest = p["files"].as_array().unwrap().iter().find(|f| f["file"] == "ontology.yaml").unwrap_or_else(|| panic!("no ontology.yaml in {}", p["files"]));
    assert!(manifest["content"].as_str().unwrap().contains("format: 4"), "{}", manifest);
    let _ = fs::remove_dir_all(&dir);
}

fn write_csvs(dir: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(dir).unwrap();
    for (name, text) in files {
        fs::write(dir.join(name), text).unwrap();
    }
}

#[test]
fn n3_a_sheets_import_writes_the_number_the_compiled_space_needs() {
    // into a space: one proposal, whose ontology.yaml says format 4
    let s = scratch("n3-sheets");
    let dir = s.join("rota");
    rota(&dir);
    let book = s.join("book");
    write_csvs(&book, &[("guardrails.csv", "id,applies_to,name,rule,severity,rationale\nVA-001,validity,Ends after it starts,valid_to == null || valid_from <= valid_to,block,A span runs forward.\n")]);
    ok(bin().args(["import", "--from-sheets"]).arg(&book).arg("--into").arg(&dir).args(["--by", "Priya"]).output().unwrap(), "import --from-sheets into a space");
    let queued: Vec<Json> = fs::read_dir(dir.join(".lorefile/proposals")).unwrap().filter_map(|e| serde_json::from_str(&fs::read_to_string(e.unwrap().path()).ok()?).ok()).collect();
    assert_eq!(queued.len(), 1, "{:?}", queued);
    let manifest = queued[0]["files"].as_array().unwrap().iter().find(|f| f["file"] == "ontology.yaml").unwrap_or_else(|| panic!("no ontology.yaml in {}", queued[0]["files"]));
    assert!(manifest["content"].as_str().unwrap().contains("format: 4"), "{}", manifest);

    // into a new folder: written, saying format 4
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
    assert!(fs::read_to_string(new.join("ontology.yaml")).unwrap().contains("format: 4"), "{}", fs::read_to_string(new.join("ontology.yaml")).unwrap());
    assert!(w118(&new).is_empty(), "{:?}", w118(&new));
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn n3_a_field_sets_or_a_links_format_4_field_keys_mark_the_space() {
    // a field's `sensitivity` or `decided` in a field set or on a link, and `overrides:`, are format 4
    // keys a format 3 Lorefile refuses: each marks the space, by hand and in a save
    let cases: [(&str, &str, &str); 3] = [
        ("fields/contact.yaml", "field_set: contact\ndescription: How to reach someone.\nproperties:\n  email: { type: string, description: Their address., sensitivity: personal }\n", "a field's `sensitivity`"),
        ("types/team.yaml", "type: Team\ndescription: A team.\nproperties:\n  id: { type: string, key: true, description: The id. }\nrelationships:\n  staffs:\n    to: Shift\n    cardinality: one-to-many\n    description: The shifts it staffs.\n    properties:\n      since: { type: date, description: Since when., decided: [{ by: Ops lead, at: 2026-11-20, statement: Teams own their shifts. }] }\n", "`decided:`"),
        ("ontology.yaml", "name: rota\nversion: 0.1.0\nformat: 3\noverrides: [{ kind: entity, name: Shift, base: abc }]\n", "`overrides:`"),
    ];
    for (rel, text, words) in cases {
        let dir = scratch("n3-leaks");
        rota(&dir);
        fs::write(dir.join(rel), text).unwrap();
        assert!(w118(&dir).iter().any(|m| m.contains(words) && m.contains("add `format: 4`")), "{}: {:?}", rel, w118(&dir));
        let _ = fs::remove_dir_all(&dir);
        if rel == "ontology.yaml" {
            continue;
        }
        let dir = scratch("n3-leaks-save");
        rota(&dir);
        let r = mcp(&dir, true, &[("propose_change", serde_json::json!({ "file": rel, "content": text, "reason": "r" }))]);
        assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("format: 4"), "{}: {:?}", rel, r);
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
fn n3_a_page_save_to_a_draft_branch_writes_the_number_on_the_draft() {
    if !has_git() {
        return;
    }
    let s = scratch("n3-draft");
    let dir = s.join("spaces").join("rota");
    rota(&dir);
    for args in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["-c", "user.name=Dev", "-c", "user.email=dev@example.com", "commit", "-qm", "start"]] {
        git(&dir, args);
    }
    let port = 7873;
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
    assert!(git(&dir, &["show", "drafts/vinay:ontology.yaml"]).contains("format: 4"), "the draft's ontology.yaml: {}", git(&dir, &["show", "drafts/vinay:ontology.yaml"]));
    assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("format: 3"), "main is untouched until Publish");
    let _ = fs::remove_dir_all(&s);
}

// ---------------- N5: the everything fixture ----------------

fn everything() -> PathBuf {
    root().join("tests/fixtures/format4-everything")
}

/// Every definition a space has, by kind and name, read from its Ossie export (which lists them all).
fn definitions(space: &Path) -> Vec<String> {
    let b = json(&["export", "--ossie"], space);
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
    // W151 would only say the google-sheets pack's GS-001 changed since the fixture recorded its override
    let ds: Vec<Json> = diags(&everything()).into_iter().filter(|d| d["code"] != "W151").collect();
    assert!(ds.is_empty(), "{:#?}", ds);
    let base = diags(&root().join("tests/fixtures/format4-base"));
    assert!(base.is_empty(), "{:#?}", base);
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
    assert!(fs::read_to_string(imp.join("ontology.yaml")).unwrap().contains("format: 4"));
    let _ = fs::remove_dir_all(&work);

    let work = scratch("n5-turtle");
    let imp = turtle_round_trip(&everything(), &work);
    assert_eq!(definitions(&imp), before, "a Turtle round trip changed the definitions");
    let errors: Vec<Json> = diags(&imp).into_iter().filter(|d| d["level"] == "error").collect();
    assert!(errors.is_empty(), "{:?}", errors);
    assert!(fs::read_to_string(imp.join("ontology.yaml")).unwrap().contains("format: 4"));
    let _ = fs::remove_dir_all(&work);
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
    let h: std::collections::BTreeSet<&str> = have.lines().collect();
    let g: std::collections::BTreeSet<&str> = generated.lines().collect();
    let mut lines: Vec<String> = g.difference(&h).map(|l| format!("  + {}", l)).collect();
    lines.extend(h.difference(&g).map(|l| format!("  - {}", l)));
    assert!(have == generated, "\n\n{}\n\n{}\n\n(stability/{} differs from what the code answers.)\n", why, lines.join("\n"), file);
}

#[test]
fn n6_the_answer_fields_equal_the_checked_in_list() {
    // a copy of the fixture and its base, side by side, so nothing the server keeps lands in the repository
    let s = scratch("n6-answers");
    copy_dir(&everything(), &s.join("format4-everything"));
    copy_dir(&root().join("tests/fixtures/format4-base"), &s.join("format4-base"));
    let dir = s.join("format4-everything");
    let calls: Vec<(&str, Json)> = vec![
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
        ("tables", serde_json::json!({})),
        ("query", serde_json::json!({ "sql": "select 1 as one" })),
    ];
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
    let mut file = String::from("# The fields each read tool answered with on tests/fixtures/format4-everything. Generated by\n# `LOREFILE_BLESS=1 cargo test --test format_guard n6`. Before 1.0 an answer may change (STABILITY.md).\n");
    for l in lines {
        file.push_str(&l);
        file.push('\n');
    }
    same_as_checked_in("answers.txt", &file, "An MCP answer changed shape. That is allowed before 1.0; regenerate the list so the change shows in review, and say it in the CHANGELOG.");
    let _ = fs::remove_dir_all(&s);
}

// ---------------- N7: pinned verdicts ----------------

#[derive(serde::Deserialize, Clone)]
struct PinFile {
    space: String,
    now: String,
    checks: Vec<Pin>,
}

#[derive(serde::Deserialize, Clone)]
struct Pin {
    pin: String,
    action: String,
    inputs: Vec<String>,
    #[serde(flatten)]
    outcome: Outcome,
}

/// What a check answered: the verdict and the rules it ran, failed, could not evaluate and skipped.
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

fn run_pin(f: &PinFile, p: &Pin) -> Outcome {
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
    Outcome {
        verdict: j["verdict"].as_str().unwrap_or("?").to_string(),
        ran: ids(&|_| true),
        failed: ids(&|r| r["passed"] == false && r["error"].is_null()),
        unknown: ids(&|r| !r["error"].is_null()),
        skipped,
    }
}

/// A pin file written back with these outcomes (`LOREFILE_BLESS=1`), its header kept.
fn render_pins(path: &Path, f: &PinFile, outcomes: &[Outcome]) -> String {
    let text = fs::read_to_string(path).unwrap();
    let header: String = text.lines().take_while(|l| l.starts_with('#')).map(|l| format!("{}\n", l)).collect();
    let list = |v: &[String]| format!("[{}]", v.join(", "));
    let mut out = format!("{}space: {}\nnow: \"{}\"\nchecks:\n", header, f.space, f.now);
    for (p, o) in f.checks.iter().zip(outcomes) {
        out.push_str(&format!("  - pin: {}\n    action: {}\n    inputs:\n", p.pin, p.action));
        for i in &p.inputs {
            out.push_str(&format!("      - '{}'\n", i.replace('\'', "''")));
        }
        out.push_str(&format!("    verdict: {}\n    ran: {}\n    failed: {}\n    unknown: {}\n    skipped: {}\n", o.verdict, list(&o.ran), list(&o.failed), list(&o.unknown), list(&o.skipped)));
    }
    out
}

#[test]
fn n7_every_pinned_verdict_holds() {
    let bless = std::env::var("LOREFILE_BLESS").map(|v| v == "1").unwrap_or(false);
    let mut changed: Vec<String> = Vec::new();
    for (path, f) in pin_files() {
        let outcomes: Vec<Outcome> = f.checks.iter().map(|p| run_pin(&f, p)).collect();
        for (p, o) in f.checks.iter().zip(&outcomes) {
            if &p.outcome != o {
                changed.push(format!("  {}: pinned {:?}\n  {}  answers {:?}", p.pin, p.outcome, " ".repeat(p.pin.len()), o));
            }
        }
        if bless {
            fs::write(&path, render_pins(&path, &f, &outcomes)).unwrap();
        }
    }
    assert!(
        bless || changed.is_empty(),
        "\n\nA check answers differently from its pin:\n\n{}\n\nA fix that changes a verdict ships with its five things (specs/2026-12-02-format-freeze.md, step 2a):\nwrite the new answer into the pin (LOREFILE_BLESS=1), and add a [[change]] naming the pin to stability/verdict-changes.toml.\n",
        changed.join("\n")
    );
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
            if space == "packs/personal" {
                continue;
            }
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
/// announced changes and the CHANGELOG: a pin that moved with no line naming it, a line naming no
/// pin, and a line whose sentence the CHANGELOG doesn't carry under its version.
fn problems(old: &std::collections::BTreeMap<String, Outcome>, released: &str, now: &std::collections::BTreeMap<String, Outcome>, changes: &[Change], changelog: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (pin, was) in old {
        let Some(is) = now.get(pin) else { continue };
        if was != is && !changes.iter().any(|c| c.pins.contains(pin) && version_key(&c.since) > version_key(released)) {
            out.push(format!("{} answers {:?} where {} answered {:?}, and no [[change]] since {} names it", pin, is.verdict, released, was.verdict, released));
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for c in changes {
        if !ids.insert(c.id.clone()) {
            out.push(format!("two changes are called {}", c.id));
        }
        if c.direction != "stricter" && c.direction != "looser" {
            out.push(format!("{}: direction is stricter or looser, not `{}`", c.id, c.direction));
        }
        for p in &c.pins {
            if !now.contains_key(p) {
                out.push(format!("{} names pin {}, which no file in tests/fixtures/verdicts/ has", c.id, p));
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

fn pinned_now() -> std::collections::BTreeMap<String, Outcome> {
    pin_files().into_iter().flat_map(|(_, f)| f.checks.into_iter().map(|p| (p.pin, p.outcome))).collect()
}

/// The pins as the newest release tag has them, when git and the tags are here.
fn pinned_at_release() -> (String, std::collections::BTreeMap<String, Outcome>) {
    let tags = Command::new("git").arg("-C").arg(root()).args(["tag", "--list", "v*", "--sort=-v:refname"]).output();
    let Some(tag) = tags.ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).and_then(|t| t.lines().find(|l| l[1..].split('.').count() == 3 && l[1..].chars().all(|c| c.is_ascii_digit() || c == '.')).map(String::from)) else {
        return ("0.0.0".into(), Default::default());
    };
    let mut old = std::collections::BTreeMap::new();
    let listed = Command::new("git").arg("-C").arg(root()).args(["ls-tree", "--name-only", &tag, "tests/fixtures/verdicts/"]).output().unwrap();
    for file in String::from_utf8_lossy(&listed.stdout).lines().filter(|f| f.ends_with(".yaml")) {
        let shown = Command::new("git").arg("-C").arg(root()).args(["show", &format!("{}:{}", tag, file)]).output().unwrap();
        if let Ok(f) = serde_yaml::from_slice::<PinFile>(&shown.stdout) {
            old.extend(f.checks.into_iter().map(|p| (p.pin, p.outcome)));
        }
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
    now.get_mut("ecommerce/cancel_order/pass").unwrap().verdict = "fail".into();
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

// ---------------- N8: the promise in writing ----------------

#[test]
fn n8_version_says_the_file_format() {
    let out = ok(bin().arg("--version").output().unwrap(), "--version");
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let re = regex::Regex::new(r"^lorefile \d+\.\d+\.\d+ \(file format 4\)$").unwrap();
    assert!(re.is_match(&line), "{}", line);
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
