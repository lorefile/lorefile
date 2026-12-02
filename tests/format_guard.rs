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
    // Turtle says the number too
    assert_eq!(turtle_format(&space, &work), 4);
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
