//! Every pinned verdict in tests/fixtures/verdicts/ (STABILITY.md, rule 2), checked through a
//! space kept in a store (#72): each whole answer, every field, is the one the same space read from
//! its folder gives, on the pin's fixed clock. Its own test process, with one test: the clock is
//! `LOREFILE_NOW`, an environment variable.

use lorefile::{Inputs, MemoryStore, Space};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::Arc;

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
        let flag = matches!(arg.as_str(), "--kind" | "--metric" | "--caller").then_some(arg.as_str());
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

#[test]
fn every_pinned_verdict_is_the_folders_through_a_store() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("tests/fixtures/verdicts")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "yaml")).collect();
    files.sort();
    let (mut checked, mut wrong) = (0, Vec::new());
    for path in files {
        let f: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::env::set_var("LOREFILE_NOW", f["now"].as_str().unwrap());
        let dir = root().join(f["space"].as_str().unwrap());
        let folder = Space::load(&dir).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
        // a space that uses a space folder beside it (`uses: {space: ..}`) can't be kept in a store
        let Ok(store) = MemoryStore::from_folder(&dir).map(Arc::new) else { continue };
        let kept = Space::open(store).unwrap();
        if kept.validate().errors().any(|d| d.message.contains("a space in a store uses packs only")) {
            continue;
        }
        for p in f["checks"].as_sequence().unwrap() {
            let pin = p["pin"].as_str().unwrap();
            let list: Vec<String> = p["inputs"].as_sequence().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
            let action = p["action"].as_str().unwrap();
            let want = folder.check(action, &inputs(&list)).map(|c| serde_json::to_value(c).unwrap()).map_err(|e| e.to_string());
            let got = kept.check(action, &inputs(&list)).map(|c| serde_json::to_value(c).unwrap()).map_err(|e| e.to_string());
            if got != want {
                wrong.push(format!("{}: the folder answers {:?}\n  the store answers {:?}", pin, want, got));
            }
            checked += 1;
        }
    }
    std::env::remove_var("LOREFILE_NOW");
    assert!(checked > 80, "only {} pins", checked);
    assert!(wrong.is_empty(), "{} of {} pins differ through a store:\n{}", wrong.len(), checked, wrong.join("\n"));
}
