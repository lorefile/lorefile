//! Previews on the real binary (format freeze spec F2; format 5 spec, build step 6). This copy ships
//! one, `extend@1` (#71): a space that turns on one it lacks is refused in one sentence (E036), an
//! import that names one is refused, `lorefile preview` lists what it has, and `extend:` without the
//! preview is E037. The gate, W153 and W154 also run on the test-only previews in `src/preview.rs`.
//! Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-previews-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    let out = bin().args(["--json", "validate", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap();
    j["diagnostics"].as_array().cloned().unwrap_or_default()
}

const ORDER: (&str, &str) = ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");

#[test]
fn a_space_that_turns_on_a_preview_this_copy_lacks_gets_e036_and_nothing_else() {
    let sp = Space::new(
        "e036",
        &[
            ("ontology.yaml", "name: shop\nformat: 5\npreview: [questions]\n"),
            ORDER,
            // the preview's key, which this copy can't read: folded into E036's sentence
            ("actions/refund.yaml", "action: refund_order\ndescription: Give the money back.\ninputs: { order: Order }\nquestions: [How much?]\n"),
        ],
    );
    let ds = diags(&sp.0);
    let errors: Vec<String> = ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap(), d["message"].as_str().unwrap())).collect();
    assert_eq!(errors.len(), 1, "{:?}", errors);
    assert!(errors[0].starts_with("E036 This space turns on preview `questions`, which Lorefile"), "{:?}", errors);
    assert!(errors[0].contains("or take `questions` out of `preview:` in ontology.yaml."), "{:?}", errors);
    // an entry that isn't a preview's name
    let sp = Space::new("bad", &[("ontology.yaml", "name: shop\nformat: 5\npreview: [Approvals@two]\n"), ORDER]);
    let e: Vec<Json> = diags(&sp.0).into_iter().filter(|d| d["code"] == "E036").collect();
    assert_eq!(e.len(), 1, "{:?}", e);
}

#[test]
fn preview_list_names_extend_and_an_unknown_one_is_refused() {
    let sp = Space::new("cli", &[("ontology.yaml", "name: shop\nformat: 5\n"), ORDER]);
    let (ok, said) = run(&sp.0, &["preview"]);
    assert!(ok && said.contains("extend@1") && said.contains("This space turns on: nothing"), "{}", said);
    assert!(!said.contains("test-"), "{}", said);
    let (ok, said) = run(&sp.0, &["preview", "on", "approvals"]);
    assert!(!ok && said.contains("has no preview `approvals`"), "{}", said);
    assert_eq!(sp.read("ontology.yaml"), "name: shop\nformat: 5\n", "nothing written");
    let (ok, said) = run(&sp.0, &["preview", "off", "approvals"]);
    assert!(!ok && said.contains("is not on in this space"), "{}", said);
    // --version names the previews this copy has
    let out = bin().arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("previews: extend@1"), "{}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn extend_without_the_preview_is_e037_and_with_it_is_read() {
    let base = ("base/ontology.yaml", "name: base\nformat: 5\n");
    let base_order = ("base/types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    let rows = ("shop/types/rows.yaml", "entity: Order\nextend: true\ninstances:\n  - { order_id: A-1 }\n");
    let sp = Space::new("extend", &[base, base_order, ("shop/ontology.yaml", "name: shop\nformat: 5\nuses:\n  - { space: base }\n"), rows]);
    let errors: Vec<String> = diags(&sp.0.join("shop")).iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap(), d["message"].as_str().unwrap())).collect();
    assert_eq!(errors, vec!["E037 `extend:` on entity Order is a preview. Turn it on with `lorefile preview on extend`, or take the key out.".to_string()], "{:?}", errors);
    let (ok, said) = run(&sp.0.join("shop"), &["preview", "on", "extend"]);
    assert!(ok, "{}", said);
    assert!(sp.read("shop/ontology.yaml").contains("preview: [extend@1]"), "{}", sp.read("shop/ontology.yaml"));
    let ds = diags(&sp.0.join("shop"));
    let codes: Vec<&str> = ds.iter().map(|d| d["code"].as_str().unwrap()).collect();
    assert_eq!(codes, vec!["W153"], "{:?}", ds);
}

#[test]
fn an_import_that_names_a_preview_this_copy_lacks_is_refused() {
    let sp = Space::new("export", &[("ontology.yaml", "name: shop\nformat: 5\n"), ORDER]);
    let out_dir = sp.0.join("exp");
    let out = bin().args(["export", "--ossie", "--no-examples", "--dir"]).arg(&sp.0).arg("--out").arg(&out_dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let found: Vec<PathBuf> = fs::read_dir(&out_dir).unwrap().map(|e| e.unwrap().path()).collect();
    let pick = |suffix: &str| found.iter().find(|p| p.to_string_lossy().ends_with(suffix)).cloned().unwrap();
    // the space's own part, with a preview this copy doesn't have
    let model = pick(".semantic_model.yaml");
    let mut doc: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(&model).unwrap()).unwrap();
    let ext = doc["nonportable_extensions"].as_sequence_mut().unwrap().iter_mut().find(|e| e["vendor_name"].as_str() == Some("lorefile")).unwrap();
    assert!(ext["data"]["manifest"].get("preview").is_none(), "no preview, no key");
    ext["data"]["manifest"]["preview"] = serde_yaml::from_str("[questions@1]").unwrap();
    fs::write(&model, serde_yaml::to_string(&doc).unwrap()).unwrap();
    let into = sp.0.join("imported");
    let out = bin().arg("import").arg("--from-ossie").arg(&model).arg("--ontology").arg(pick(".ontology.yaml")).arg("--mapping").arg(pick(".mapping.yaml")).arg("--into").arg(&into).arg("--no-examples").output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(!out.status.success() && said.contains("preview `questions@1`") && said.contains("Nothing was imported."), "{}", said);
    assert!(!into.join("ontology.yaml").exists(), "nothing written");
}
