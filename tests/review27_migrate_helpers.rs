//! What the PR #27 review tests of `lorefile migrate`, the approvals' words and the parser share
//! (`tests/review27_migrate*.rs`): a scratch folder, the CLI, git. It holds no test of its own.
#![allow(dead_code)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const ORDER4: &str = "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n";
pub const O: &str = r#"order={"order_id":"o1"}"#;

pub struct Dir(pub PathBuf);
impl Dir {
    pub fn new(tag: &str) -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-r27m-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Dir(d.canonicalize().unwrap())
    }
    pub fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    pub fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for e in walk(&self.0) {
                let _ = fs::set_permissions(&e, fs::Permissions::from_mode(0o644));
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(d).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

/// Every file's text under a folder, by path, leaving out `.git` and `.lorefile`.
pub fn snapshot(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = walk(dir)
        .into_iter()
        .map(|p| (p.strip_prefix(dir).unwrap().to_string_lossy().to_string(), fs::read_to_string(&p).unwrap_or_default()))
        .filter(|(r, _)| !r.starts_with(".git") && !r.starts_with(".lorefile"))
        .collect();
    out.sort();
    out
}

/// `lorefile <args>` in `dir`: (exit code, stdout, stderr).
pub fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

pub fn migrate(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let mut all = vec!["migrate"];
    all.extend_from_slice(args);
    run(dir, &all)
}

pub fn json(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

pub fn diagnostics(dir: &Path) -> Vec<Json> {
    json(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

pub fn coded(dir: &Path, code: &str) -> Vec<String> {
    diagnostics(dir).iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

pub fn errors(dir: &Path) -> Vec<String> {
    diagnostics(dir).iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@localhost"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A history of its own: every file committed on `main`.
pub fn history(d: &Dir) {
    git(&d.0, &["init", "-q", "-b", "main"]);
    git(&d.0, &["add", "-A"]);
    git(&d.0, &["commit", "-q", "-m", "start"]);
}

/// A small format 4 shop: comments, a sentence for an approver, a link written in another spelling.
pub fn shop4(d: &Dir) {
    d.write("ontology.yaml", "# The shop.\nname: shop\nformat: 4\ndomains:\n  - name: Orders\n    types: [Order, Line]\n");
    d.write("types/order.yaml", "# One order.\ntype: Order\ndescription: One order.\ndomain: Orders\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  total: { type: number, description: What it cost. }\nrelationships:\n  lines: { to: Line, cardinality: 1:N, description: Its lines. }\n");
    d.write("types/line.yaml", "type: Line\ndescription: One line.\ndomain: Orders\nproperties:\n  line_id: { type: string, key: true, description: The id. }\n");
    d.write("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\n# who says yes\nrequires_approval_from: Nobody under $50; Store manager up to $500; Owner above\n");
}

pub fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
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
