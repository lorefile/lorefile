//! The review of #27 (file format 5, released as 0.4.0), E7's second half: no shipped pack or example
//! action names an approver called `none` (29 read-out guards said `by: none`, so `describe` told
//! agents "ask first: none"); they say `by: nobody`, and `describe` says "run". No server, no port.

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

/// A command's exit code, its JSON answer (null when it printed none) and its text.
fn run(dir: &Path, args: &[&str]) -> (i32, Json, String) {
    let out = bin().env("LOREFILE_NOW", "2026-12-04T12:00:00Z").args(["--json"]).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), serde_json::from_slice(&out.stdout).unwrap_or(Json::Null), text)
}

// ---------------- E7: `by: nobody`, never `by: none` ----------------

/// Every action file of every shipped pack and example.
fn action_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for top in ["packs", "examples"] {
        for e in walkdir::WalkDir::new(root().join(top)).into_iter().filter_map(Result::ok) {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "yaml") && p.components().any(|c| c.as_os_str() == "actions") {
                out.push(p.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn e7_no_shipped_action_names_an_approver_called_none_and_describe_says_run() {
    let mut nobody: Vec<(PathBuf, String)> = Vec::new();
    for f in action_files() {
        let text = fs::read_to_string(&f).unwrap();
        for line in text.lines() {
            let Some(by) = line.trim().trim_start_matches("- ").strip_prefix("by:") else { continue };
            let by = by.trim().trim_matches(|c| c == '\'' || c == '"').to_lowercase();
            assert!(!["none", "no one", "n/a", "nobody."].contains(&by.as_str()), "{}: `by: {}` reads as a person's name; write `by: nobody`", f.display(), by);
        }
        if text.contains("approvals:\n  - by: nobody\n") && !text.contains("when:") {
            let name = text.lines().find_map(|l| l.strip_prefix("action: ")).unwrap().trim().to_string();
            nobody.push((f.parent().unwrap().parent().unwrap().to_path_buf(), name));
        }
    }
    // the 29 read-out guards that said `by: none`
    assert!(nobody.len() >= 29, "{:?}", nobody);
    for (space, action) in &nobody {
        let d = run(space, &["describe", action]).1;
        assert_eq!(d["agents"], "run: no one approves", "{} in {}: {}", action, space.display(), d);
    }
}
