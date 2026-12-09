//! `uses/<base>/…` is the name a base's file is shown by, and a space may have a folder of that name: a copy
//! made by importing a space built on packs has one. What is private in it is as private as in any other
//! folder on every way out: Push and its look at older commits, Sync, W161, each export, and what an agent
//! or a person without the right can read. Every space here is made up, or a shipped pack.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use lorefile::{McpOptions, McpSession};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ORDER: &str = "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n";
const WOMBAT: &str = "terms:\n  - term: wombat money\n    means: Order\n    description: Paid in kind.\n    private: true\n";
const BASKET: &str = "terms:\n  - term: basket\n    means: Order\n    description: An unpaid order.\n";

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (f, t) in files {
        fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        fs::write(dir.join(f), t).unwrap();
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// The program on this space: whether it went well, and what it printed.
fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).arg("--dir").arg(dir).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let t = Tmp(std::env::temp_dir().join(format!("lorefile-own-uses-{}-{}", tag, std::process::id())));
        let _ = fs::remove_dir_all(&t.0);
        fs::create_dir_all(&t.0).unwrap();
        t
    }

    /// A shop whose private word lies in `folder`, beside a shared one.
    fn shop(&self, folder: &str) -> PathBuf {
        let dir = self.0.join(format!("{}-shop", folder));
        write(&dir, &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), (&format!("{}/till/words.yaml", folder), WOMBAT), ("glossary.yaml", BASKET), (".gitignore", "/private/\n/.lorefile/\n")]);
        dir
    }

    /// The same, committed, with an empty shared copy beside it; `None` without git.
    fn shared(&self, folder: &str) -> Option<(PathBuf, PathBuf)> {
        if !Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()) {
            return None;
        }
        let (dir, bare) = (self.shop(folder), self.0.join(format!("{}.git", folder)));
        git(&self.0, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Start"]);
        git(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        Some((dir, bare))
    }
}

/// Everything a shared copy holds, every version of it.
fn held(bare: &Path) -> String {
    git(bare, &["log", "--all", "-p"])
}

#[test]
fn push_and_sync_send_no_private_word_from_any_folder() {
    let t = Tmp::new("push");
    for way in ["push", "sync"] {
        for folder in ["uses", "words", "private"] {
            let sub = Tmp(t.0.join(format!("{}-{}", way, folder)));
            fs::create_dir_all(&sub.0).unwrap();
            let Some((dir, bare)) = sub.shared(folder) else { return };
            let (ok, said) = run(&dir, &[way]);
            assert!(!held(&bare).contains("wombat"), "{} from {}/ sent it: {}", way, folder, said);
            if folder == "private" {
                assert!(ok && held(&bare).contains("basket"), "{}: {}", way, said);
                continue;
            }
            assert!(!ok && said.contains("Push refused: 1 private definition") && said.contains(&format!("{}/till/words.yaml", folder)) && held(&bare).is_empty(), "{} from {}/: {}", way, folder, said);
            // Push is asked by the person whose word it is; Sync's answer names nothing private unasked
            assert_eq!(said.contains("wombat money"), way == "push", "{}", said);
            // validate says so beforehand (W161)
            let (_, v) = run(&dir, &["validate", "--include-private"]);
            assert!(v.contains("W161") && v.contains(&format!("{}/till/words.yaml", folder)), "{}/: {}", folder, v);
            // gone from the files and still in an older commit
            fs::remove_file(dir.join(folder).join("till/words.yaml")).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-q", "-m", "Tidy up"]);
            let (ok, said) = run(&dir, &[way]);
            assert!(!ok && said.contains("Push refused: 1 private definition") && held(&bare).is_empty(), "{} of an older commit from {}/: {}", way, folder, said);
        }
    }
}

#[test]
fn no_export_holds_a_private_word_from_any_folder() {
    let t = Tmp::new("exports");
    for folder in ["uses", "words", "private"] {
        let dir = t.shop(folder);
        let read = |p: &Path| String::from_utf8_lossy(&fs::read(p).unwrap()).to_string();
        let out = |n: &str| t.0.join(format!("{}-{}", folder, n));
        let (ok, said) = run(&dir, &["export", "--ossie", "--out", out("ossie.json").to_str().unwrap()]);
        assert!(ok && read(&out("ossie.json")).contains("basket") && !read(&out("ossie.json")).contains("wombat"), "{}: {}", folder, said);
        #[cfg(feature = "rdf")]
        {
            let (ok, said) = run(&dir, &["export", "--rdf", "--out", out("shop.ttl").to_str().unwrap()]);
            assert!(ok && read(&out("shop.ttl")).contains("basket") && !read(&out("shop.ttl")).contains("wombat"), "{}: {}", folder, said);
        }
        let (ok, said) = run(&dir, &["export", "--markdown", "--out", out("notes").to_str().unwrap()]);
        let notes = walk(&out("notes"));
        assert!(ok && notes.contains("basket") && !notes.contains("wombat"), "{}: {}", folder, said);
        // one file: the private folder stays behind, a shared file that holds it stops the export
        let (ok, said) = run(&dir, &["export", "--to", out("shop.tar").to_str().unwrap()]);
        assert_eq!(ok, folder == "private", "{}: {}", folder, said);
        assert!(if ok { !read(&out("shop.tar")).contains("wombat") } else { !out("shop.tar").exists() && said.contains(&format!("{}/till/words.yaml holds a private definition", folder)) }, "{}: {}", folder, said);
    }
}

/// Every file under a folder, its name and its text.
fn walk(dir: &Path) -> String {
    let mut out = String::new();
    for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        out += &e.to_string_lossy();
        out += &if e.is_dir() { walk(&e) } else { fs::read_to_string(&e).unwrap_or_default() };
    }
    out
}

#[test]
fn nobody_without_the_right_reads_a_private_word_from_any_folder() {
    let t = Tmp::new("read");
    for folder in ["uses", "words", "private"] {
        let dir = t.shop(folder);
        for may in [false, true] {
            let mut s = McpSession::open(&dir, &if may { McpOptions::new().allow_private() } else { McpOptions::new() }).unwrap();
            s.handle(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "till", "version": "1" } } }).to_string());
            let mut call = |tool: &str, args: Json| s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string()).unwrap();
            for (tool, args) in [("summary", json!({})), ("list", json!({ "kind": "word" })), ("describe", json!({ "name": "Order" })), ("search", json!({ "query": "order" }))] {
                let said = call(tool, args);
                assert!(!said.contains("wombat") && !said.contains("Paid in kind"), "{} from {}/: {}", tool, folder, said);
            }
            assert_eq!(call("list", json!({ "kind": "word", "include_private": true })).contains("wombat"), may, "{}/", folder);
        }
        for args in [&["summary"][..], &["search", "order"], &["describe", "Order"]] {
            let (_, said) = run(&dir, args);
            assert!(!said.contains("wombat"), "{:?} from {}/: {}", args, folder, said);
        }
    }
}

/// What two bases keep private, by their `private/` folder and by `private: true` on the `uses:` line, with
/// no word of it in the text.
fn bases(top: &Path) {
    write(&top.join("base"), &[("ontology.yaml", "name: base\nformat: 5\n"), ("types/order.yaml", ORDER), ("private/words.yaml", "terms:\n  - term: quokka club\n    means: Order\n    description: Who pays quietly.\n")]);
    write(&top.join("kept"), &[("ontology.yaml", "name: kept\nformat: 5\n"), ("types/cart.yaml", &ORDER.replace("Order", "Cart").replace("order_id", "cart_id")), ("logic/money.yaml", "metrics:\n  - metric: numbat_rate\n    description: The rainy day.\n    sql: select 1\n")]);
}

const BUILT: &str = "name: shop\nformat: 5\nuses:\n  - space: base\n  - { space: kept, private: true }\n";
const HUSH: &str = "uses/space-base/private/words.yaml";

/// In a space built on bases, a private word of its own where a base's private files are shown, marked so or
/// only hidden by where it lies, stops Push, Sync and the one-file export. Without it the space goes out:
/// what the bases keep is no file of its own.
#[test]
fn a_private_word_of_its_own_at_a_base_s_path_does_not_leave() {
    let t = Tmp::new("clash-own");
    for (n, (file, text)) in [(HUSH, WOMBAT.to_string()), (HUSH, WOMBAT.replace("    private: true\n", "")), ("uses/space-kept/words.yaml", WOMBAT.to_string()), ("uses/space-kept/words.yaml", WOMBAT.replace("    private: true\n", ""))].into_iter().enumerate() {
        let top = t.0.join(n.to_string());
        bases(&top);
        let (dir, bare) = (top.join("shop"), top.join("shared.git"));
        write(&dir, &[("ontology.yaml", BUILT), ("glossary.yaml", BASKET), (file, &text), (".gitignore", "/private/\n/.lorefile/\n")]);
        let (ok, said) = run(&dir, &["export", "--to", top.join("shop.tar").to_str().unwrap()]);
        assert!(!ok && said.contains(&format!("{} holds a private definition", file)) && !top.join("shop.tar").exists(), "{} {}: {}", n, file, said);
        if !Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()) {
            continue;
        }
        git(&top, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Start"]);
        git(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        for way in ["push", "sync"] {
            let (ok, said) = run(&dir, &[way]);
            assert!(!ok && said.contains("Push refused: ") && said.contains(file) && held(&bare).is_empty(), "{} {} {}: {}", n, way, file, said);
        }
        fs::remove_file(dir.join(file)).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "--amend", "-m", "Start"]);
        let (ok, said) = run(&dir, &["push"]);
        assert!(ok && !held(&bare).contains("wombat") && !held(&bare).contains("quokka"), "{}: {}", n, said);
    }
}

/// A copy made by importing a space built on packs: the packs' definitions lie in its own `uses/pack-…`
/// folders, and are shared, so it is pushed and exported as ever. One marked private stops both.
#[test]
fn an_imported_copy_goes_out_unless_something_in_it_is_private() {
    let t = Tmp::new("imported");
    let (made, dir, bare) = (t.0.join("ossie"), t.0.join("copy"), t.0.join("copy.git"));
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/agency-client-starter");
    let (ok, said) = run(&pack, &["export", "--ossie", "--out", made.to_str().unwrap()]);
    assert!(ok, "{}", said);
    let part = |n: &str| made.join(format!("agency-client-starter.{}.yaml", n)).to_string_lossy().to_string();
    let (ok, said) = run(&t.0, &["import", "--from-ossie", &part("semantic_model"), "--ontology", &part("ontology"), "--mapping", &part("mapping"), "--into", dir.to_str().unwrap()]);
    assert!(ok, "{}", said);
    let crm = fs::read_dir(dir.join("uses")).unwrap().map(|e| e.unwrap().path()).find(|p| p.ends_with("pack-crm")).expect("the packs' files lie in folders of the copy's own");
    let tar = |n: &str| t.0.join(n);
    let (ok, said) = run(&dir, &["export", "--to", tar("shared.tar").to_str().unwrap()]);
    assert!(ok, "{}", said);
    let with_git = Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success());
    if with_git {
        git(&t.0, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), "/.lorefile/\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Start"]);
        git(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        let (ok, said) = run(&dir, &["push"]);
        assert!(ok && held(&bare).contains("uses/pack-crm/"), "{}", said);
        assert!(!run(&dir, &["validate"]).1.contains("W161"));
    }
    write(&crm, &[("wombat.yaml", WOMBAT)]);
    let (ok, said) = run(&dir, &["export", "--to", tar("stopped.tar").to_str().unwrap()]);
    assert!(!ok && said.contains("uses/pack-crm/wombat.yaml holds a private definition") && !tar("stopped.tar").exists(), "{}", said);
    if with_git {
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "More"]);
        let (ok, said) = run(&dir, &["push"]);
        assert!(!ok && said.contains("uses/pack-crm/wombat.yaml") && !held(&bare).contains("wombat"), "{}", said);
    }
}
