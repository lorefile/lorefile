//! `checked_with:` and W156, wired (format freeze spec F4; format 5 spec, build step 11).
//! `lorefile validate --seen` and the page's "Seen" button write the running version into
//! `ontology.yaml`; `lorefile migrate` writes it too, so a moved space gives no W156 for the changes
//! it was shown in the dry run; and it never changes a verdict. Which changes W156 names, by
//! version, is tested on the table itself in `src/changes.rs`. Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const RUNNING: &str = env!("CARGO_PKG_VERSION");

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        let dir = scratch(tag);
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

fn scratch(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-seen-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// A command's exit, and everything it printed.
fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

const ORDER5: &str = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n";

#[test]
fn validate_seen_writes_checked_with_after_format_and_keeps_every_other_line() {
    let manifest = "# the shop's space\nname: shop\nformat: 5\ndescription: A shop.  # kept\n";
    let sp = Space::new("cli", &[("ontology.yaml", manifest), ("types/order.yaml", ORDER5)]);
    let (ok, said) = run(&sp.0, &["validate", "--seen"]);
    assert!(ok, "{}", said);
    assert!(said.contains(&format!("checked_with: {} written to ontology.yaml", RUNNING)), "{}", said);
    assert_eq!(sp.read("ontology.yaml"), format!("# the shop's space\nname: shop\nformat: 5\nchecked_with: {}\ndescription: A shop.  # kept\n", RUNNING));
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W156").is_empty(), "{:?}", ds);
    // said again: nothing to write
    let (ok, said) = run(&sp.0, &["validate", "--seen"]);
    assert!(ok && said.contains("was already set"), "{}", said);
    // an older version written by hand is moved up to this one, its comment kept
    fs::write(sp.0.join("ontology.yaml"), "name: shop\nformat: 5\nchecked_with: 0.4.0-rc.1  # by Priya\n").unwrap();
    assert!(run(&sp.0, &["validate", "--seen"]).0);
    assert_eq!(sp.read("ontology.yaml"), format!("name: shop\nformat: 5\nchecked_with: {}  # by Priya\n", RUNNING));
}

#[test]
fn validate_seen_refuses_an_older_space_and_a_folder_of_spaces() {
    let manifest = "name: shop\nformat: 4\n";
    let sp = Space::new("older", &[("ontology.yaml", manifest), ("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n")]);
    let (ok, said) = run(&sp.0, &["validate", "--seen"]);
    assert!(!ok && said.contains("lorefile migrate"), "W157's words: {}", said);
    assert_eq!(sp.read("ontology.yaml"), manifest, "nothing written");

    let folder = Space::new("folder", &[("a/ontology.yaml", "name: a\nformat: 5\n"), ("a/types/order.yaml", ORDER5), ("b/ontology.yaml", "name: b\nformat: 5\n"), ("b/types/order.yaml", ORDER5)]);
    let (ok, said) = run(&folder.0, &["validate", "--seen"]);
    assert!(!ok && said.contains("--seen says it for one space"), "{}", said);
    assert_eq!(folder.read("a/ontology.yaml"), "name: a\nformat: 5\n");
}

#[test]
fn a_migrated_space_says_checked_with_and_gives_no_w156_for_what_its_dry_run_named() {
    // the two changes of E4: a function limited to callers behind `does:`, and a composite key
    // written with a backslash
    let sp = Space::new(
        "migrate",
        &[
            ("ontology.yaml", "name: shop\nformat: 4\n"),
            ("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n"),
            ("types/shift.yaml", "type: Shift\ndescription: A shift.\nproperties:\n  day: { type: string, key: true }\n  code: { type: string, key: true }\ninstances:\n  - { day: \"2026-11-01\", code: 'N\\Y' }\n"),
            ("actions/send.yaml", "action: send_report\ndescription: Send the report.\ninputs: { order: Order }\ndoes: send_report_email\n"),
            ("logic/fns.yaml", "functions:\n  - function: send_report_email\n    description: Mails it.\n    inputs: { order: Order }\n    runs: { kind: manual }\n    may_be_called_by: [reporting-agent]\n"),
        ],
    );
    let (ok, dry) = run(&sp.0, &["migrate", "--dry-run"]);
    assert!(ok, "{}", dry);
    assert!(dry.contains("Checks that may answer differently"), "{}", dry);
    assert!(dry.contains("stricter  send_report does send_report_email, which is limited to [reporting-agent]. Its check will now want `caller`."), "{}", dry);
    assert!(dry.contains("a key may read differently  Shift's composite key"), "{}", dry);
    let (ok, said) = run(&sp.0, &["migrate"]);
    assert!(ok, "{}", said);
    let manifest = sp.read("ontology.yaml");
    assert!(manifest.contains("format: 5\n") && manifest.contains(&format!("checked_with: {}\n", RUNNING)), "{}", manifest);
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "W156").is_empty(), "the person who moved it was shown both: {:?}", ds);
}

/// Every directory a pinned space can reach (`uses:` a pack), copied with its layout kept.
fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        let p = e.path();
        let to = dst.join(e.file_name());
        if p.is_dir() {
            if e.file_name() != ".lorefile" {
                copy_tree(&p, &to);
            }
        } else {
            fs::copy(&p, &to).unwrap();
        }
    }
}

#[test]
fn checked_with_set_or_not_every_pinned_verdict_is_the_same() {
    let copy = scratch("pins");
    for d in ["examples", "packs", "tests/fixtures/verdicts", "tests/fixtures/format4-everything"] {
        copy_tree(&root().join(d), &copy.join(d));
    }
    let mut checked = 0;
    for e in fs::read_dir(root().join("tests/fixtures/verdicts")).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("yaml") {
            continue;
        }
        let f: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        let space = f["space"].as_str().unwrap();
        let now = f["now"].as_str().unwrap();
        let manifest = copy.join(space).join("ontology.yaml");
        let text = fs::read_to_string(&manifest).unwrap();
        // a format 4 space has no such key: it is moved by migrate, which sets it
        if !text.lines().any(|l| l.trim() == "format: 5") {
            continue;
        }
        if !text.contains("checked_with:") {
            fs::write(&manifest, text.replacen("format: 5\n", "format: 5\nchecked_with: 9.9.9\n", 1)).unwrap();
        }
        for c in f["checks"].as_sequence().unwrap() {
            let inputs: Vec<String> = c["inputs"].as_sequence().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect();
            let answer = |dir: &Path| -> Json {
                let out = bin().env("LOREFILE_NOW", now).args(["--json", "check", c["action"].as_str().unwrap()]).args(&inputs).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
                let mut j: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}: {}", c["pin"].as_str().unwrap(), String::from_utf8_lossy(&out.stderr)));
                j.as_object_mut().unwrap().remove("inputs");
                j
            };
            let (before, after) = (answer(&root().join(space)), answer(&copy.join(space)));
            assert_eq!(before["verdict"], after["verdict"], "{}", c["pin"].as_str().unwrap());
            assert_eq!(before["results"], after["results"], "{}", c["pin"].as_str().unwrap());
            checked += 1;
        }
    }
    let _ = fs::remove_dir_all(&copy);
    assert!(checked > 20, "only {} pinned checks were run", checked);
}

#[test]
fn the_pages_seen_button_writes_checked_with() {
    let sp = Space::new("page", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER5)]);
    let port = 7742;
    let mut srv = bin().args(["serve", "--dir", sp.0.to_str().unwrap(), "--port", &port.to_string(), "--allow-edit", "--no-examples", "--no-auth", "--no-history"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let body = json!({ "by": "Priya" }).to_string();
    let origin = format!("http://127.0.0.1:{}", port);
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(s, "POST /api/seen HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nOrigin: {}\r\nContent-Length: {}\r\n\r\n{}", port, origin, body.len(), body).unwrap();
    let mut got = String::new();
    let _ = s.read_to_string(&mut got);
    let _ = srv.kill();
    let _ = srv.wait();
    assert!(got.starts_with("HTTP/1.1 200"), "{}", got);
    assert!(got.contains(&format!("saw every announced check change up to Lorefile {}", RUNNING)), "{}", got);
    assert_eq!(sp.read("ontology.yaml"), format!("name: shop\nformat: 5\nchecked_with: {}\n", RUNNING));
}
