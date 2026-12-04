//! Every pinned verdict in tests/fixtures/verdicts/ (STABILITY.md, rule 2), checked through the
//! library on the pin's fixed clock: the verdict and the rules it ran, failed, could not work out,
//! skipped and found waived equal the pin, so a verdict change can't reach the library without
//! passing the pins (specs/2026-12-03-library-crate.md, section 9). With the program built (the
//! `cli` feature), each whole answer, every field, is also `lorefile check --json`'s: a field the
//! library leaves out fails here. Its own test process, with one test: the clock is
//! `LOREFILE_NOW`, an environment variable.

use lorefile::{Inputs, Space};
use serde_json::{json, Value as Json};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// `name=value` as the CLI reads it: JSON when it starts with `{` or `[`, else text.
fn value(v: &str) -> Json {
    let v = v.trim();
    if v.starts_with('{') || v.starts_with('[') {
        serde_json::from_str(v).unwrap_or_else(|e| panic!("{}: {}", v, e))
    } else {
        json!(v)
    }
}

/// A pin's command-line inputs as the library's: `--kind a=B`, `--metric m=7`, `--caller=x`.
fn inputs(list: &[String]) -> Inputs {
    let mut out = Inputs::new();
    let mut it = list.iter();
    while let Some(arg) = it.next() {
        if let Some(c) = arg.strip_prefix("--caller=") {
            out = out.caller(c);
            continue;
        }
        let flag = match arg.as_str() {
            "--kind" | "--metric" | "--caller" => Some(arg.as_str()),
            _ => None,
        };
        let pair = match flag {
            Some(_) => it.next().unwrap_or_else(|| panic!("{} with nothing after it", arg)).clone(),
            None => arg.clone(),
        };
        if flag == Some("--caller") {
            out = out.caller(&pair);
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or_else(|| panic!("not name=value: {}", pair));
        out = match flag {
            Some("--kind") => out.kind(k.trim(), v.trim()),
            Some("--metric") => out.metric(k.trim(), value(v)),
            _ => out.set(k.trim(), value(v)),
        };
    }
    out
}

/// The answer moved only towards unknown: the same rules ran, skipped and were waived; every rule
/// the pin calls unknown still is; a rule that is unknown now failed or held in the pin; and the
/// verdict is the pin's or unknown, never a pass or a fail it wasn't.
fn only_more_unknown(got: &Json, want: &Json) -> bool {
    let set = |j: &Json, k: &str| j[k].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>();
    let (gu, wu, gf, wf) = (set(got, "unknown"), set(want, "unknown"), set(got, "failed"), set(want, "failed"));
    ["ran", "skipped", "waived"].iter().all(|k| got[k] == want[k])
        && wu.is_subset(&gu)
        && gf.is_subset(&wf)
        && wf.difference(&gf).all(|id| gu.contains(id))
        && (got["verdict"] == want["verdict"] || got["verdict"] == "unknown")
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

#[test]
fn every_pinned_verdict_holds_through_the_library() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("tests/fixtures/verdicts")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "yaml")).collect();
    files.sort();
    let mut checked = 0;
    #[allow(unused_mut)]
    let mut whole = 0;
    let mut needs_duckdb = 0;
    let mut wrong = Vec::new();
    for path in files {
        let f: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::env::set_var("LOREFILE_NOW", f["now"].as_str().unwrap());
        let space = Space::load(root().join(f["space"].as_str().unwrap())).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
        for p in f["checks"].as_sequence().unwrap() {
            let pin = p["pin"].as_str().unwrap();
            let list: Vec<String> = p["inputs"].as_sequence().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
            let check = space.check(p["action"].as_str().unwrap(), &inputs(&list)).unwrap_or_else(|e| panic!("{}: {}", pin, e));
            let ids = |keep: &dyn Fn(&lorefile::RuleResult) -> bool| sorted(check.results.iter().filter(|r| keep(r)).map(|r| r.id.clone()).collect());
            let got = json!({
                "verdict": serde_json::to_value(check.verdict).unwrap(),
                "ran": ids(&|_| true),
                "failed": ids(&|r| !r.passed && r.error.is_none()),
                "unknown": ids(&|r| r.error.is_some()),
                "skipped": sorted(check.skipped.iter().map(|s| s.id.clone()).collect()),
                "waived": ids(&|r| r.waived.is_some()),
            });
            let list_of = |k: &str| sorted(p[k].as_sequence().map(|s| s.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default());
            let want = json!({ "verdict": p["verdict"].as_str().unwrap(), "ran": list_of("ran"), "failed": list_of("failed"), "unknown": list_of("unknown"), "skipped": list_of("skipped"), "waived": list_of("waived") });
            if got != want {
                // built without DuckDB (`--no-default-features`), a rule that needs it answers unknown
                // (STABILITY.md rule 11: the verdict of a `lorefile` built with the same features), and
                // only that: never a pass or a fail it didn't have
                let without_duckdb = !cfg!(feature = "duckdb") && only_more_unknown(&got, &want) && check.results.iter().filter(|r| !want["unknown"].as_array().unwrap().contains(&json!(r.id))).all(|r| r.error.as_deref().is_none_or(|e| e.contains("without DuckDB") || e.contains("without the `duckdb` feature")));
                if without_duckdb {
                    needs_duckdb += 1;
                } else {
                    wrong.push(format!("{}: pinned {}\n  the library answers {}", pin, want, got));
                }
            }
            // and the whole answer, every field, is what `lorefile check --json` says (with the program)
            #[cfg(feature = "cli")]
            {
                let out = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile"))
                    .arg("check")
                    .arg(p["action"].as_str().unwrap())
                    .args(&list)
                    .args(["--json", "--dir"])
                    .arg(root().join(f["space"].as_str().unwrap()))
                    .env("LOREFILE_NOW", f["now"].as_str().unwrap())
                    .output()
                    .unwrap();
                let cli: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {} in {}", pin, e, String::from_utf8_lossy(&out.stdout)));
                let lib = serde_json::to_value(&check).unwrap();
                if lib != cli {
                    wrong.push(format!("{}: the library's answer is not `lorefile check --json`'s\n  library {}\n  cli     {}", pin, lib, cli));
                }
                whole += 1;
            }
            checked += 1;
        }
    }
    std::env::remove_var("LOREFILE_NOW");
    assert!(checked > 90, "only {} pins", checked);
    assert!(whole == checked || cfg!(not(feature = "cli")), "{} of {} compared whole", whole, checked);
    assert!(needs_duckdb == 0 || cfg!(not(feature = "duckdb")));
    if needs_duckdb > 0 {
        eprintln!("{} of {} pins answered unknown for a rule that needs DuckDB, as a build without it does", needs_duckdb, checked);
    }
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}
