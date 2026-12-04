//! The review of #27 (file format 5, released as 0.4.0), E7's second half: no shipped pack or example
//! action names an approver called `none` (29 read-out guards said `by: none`, so `describe` told
//! agents "ask first: none"); they say `by: nobody`, and `describe` says "run". No server, no port.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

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

/// R3 (re-check of #27): a format 4 space that uses a pack answers the 29 read-out guards as 0.3.6
/// did, `none` (the word 0.3.x's packs wrote), where a format 5 space answers that no one approves
/// (empty). `describe` tells agents "run" in both.
#[test]
fn r3_a_format_4_space_on_a_pack_answers_none_as_0_3_6_did() {
    let top = std::env::temp_dir().join(format!("lorefile-r3-{}", std::process::id()));
    let _ = fs::remove_dir_all(&top);
    for (name, format) in [("f4", 4), ("f5", 5)] {
        let d = top.join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("ontology.yaml"), format!("name: sheets{}\nformat: {}\nuses:\n  - {{ pack: google-sheets }}\n", format, format)).unwrap();
    }
    let (_, four, t4) = run(&top.join("f4"), &["describe", "sheets_read_tab"]);
    assert_eq!(four["requires_approval_from"], "none", "{}", t4);
    assert_eq!(four["agents"], "run: no one approves", "{}", t4);
    let (_, five, t5) = run(&top.join("f5"), &["describe", "sheets_read_tab"]);
    assert_eq!(five["requires_approval_from"], "", "{}", t5);
    assert_eq!(five["agents"], "run: no one approves", "{}", t5);
    // the space's own `Nobody` in format 4 is still said as written (E7)
    let d = top.join("own4");
    fs::create_dir_all(d.join("types")).unwrap();
    fs::create_dir_all(d.join("actions")).unwrap();
    fs::write(d.join("ontology.yaml"), "name: shop\nformat: 4\n").unwrap();
    fs::write(d.join("types/order.yaml"), "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n").unwrap();
    fs::write(d.join("actions/refund.yaml"), "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\nrequires_approval_from: Nobody\n").unwrap();
    let (_, own, t) = run(&d, &["describe", "refund_order"]);
    assert_eq!(own["requires_approval_from"], "Nobody", "{}", t);
    let _ = fs::remove_dir_all(&top);
}
