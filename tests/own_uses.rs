//! A folder of a space's own may be called `uses/`, the name a base's files are shown by
//! (`uses/pack-personal/…`). What is private in it is as private as in any other folder, on every way
//! out: Push and its look at older commits, Sync, each export, and what an agent or a person without the
//! right can read. And its definitions are the space's own to edit. Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use lorefile::{Change, Decider, McpOptions, McpSession, Note, Space};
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

/// The same space twice, built on a base, with files of its own in a folder called `uses/` and in one
/// called `usher/` (definitions are listed by path, and both come after the base's): an override, an extension with a field and a row, a kept-back word, a metric. Every
/// answer is the same but for the folder's name, before and after a grade is given and a row is added.
#[test]
fn it_answers_as_a_folder_of_any_other_name() {
    let t = Tmp::new("same");
    let cart = ORDER.replace("Order", "Cart").replace("order_id", "cart_id");
    let order = |row: &str| format!("entity: Order\nextend: true\nproperties:\n  note: {{ type: string, description: What the till says. }}\ninstances:\n  - {{ order_id: o-1, note: hi }}\n{}", row);
    let spaces: Vec<(&str, PathBuf)> = ["uses", "usher"].into_iter().map(|folder| {
        let dir = t.0.join(folder).join("shop");
        fs::create_dir_all(&dir).unwrap();
        // each beside a base of its own, so both are called the same
        for (f, text) in [("ontology.yaml", "name: base\nformat: 5\n"), ("types/order.yaml", ORDER), ("types/cart.yaml", &cart)] {
            write(&t.0.join(folder).join("base"), &[(f, text)]);
        }
        write(&dir, &[
            ("ontology.yaml", "name: shop\nformat: 5\npreview: [extend@1]\nuses:\n  - space: base\n"),
            (&format!("{}/till/cart.yaml", folder), &cart.replace("One checkout.", "One visit.")),
            (&format!("{}/till/order.yaml", folder), &order("")),
            (&format!("{}/till/words.yaml", folder), WOMBAT),
            (&format!("{}/till/money.yaml", folder), "metrics:\n  - metric: carts\n    description: How many carts.\n    sql: select count(*) from carts\n"),
        ]);
        (folder, dir)
    }).collect();
    let asks: Vec<Vec<&str>> = vec![
        vec!["validate", "--json", "--include-private"], vec!["summary"], vec!["summary", "--include-private"], vec!["trust", "list", "--json"], vec!["migrate", "--to", "4", "--dry-run"],
        vec!["describe", "Order", "--json"], vec!["describe", "Cart", "--json"], vec!["describe", "Cart"], vec!["describe", "carts", "--json"], vec!["describe", "wombat money", "--json", "--include-private"], vec!["export", "--ossie", "--json"],
    ];
    let mut graded = Vec::new();
    for step in ["as written", "graded", "one more row"] {
        let mut said: Vec<Vec<String>> = Vec::new();
        for (folder, dir) in &spaces {
            match step {
                "graded" => {
                    for name in ["Order", "Cart"] {
                        let (ok, said) = run(dir, &["trust", "accept", name, "--kind", "entity", "--by", "Sam"]);
                        assert!(ok, "{}", said);
                    }
                }
                "one more row" => write(dir, &[(&format!("{}/till/order.yaml", folder), &order("  - { order_id: o-2, note: bye }\n"))]),
                _ => {}
            }
            let plain = |s: String| s.replace(dir.to_str().unwrap(), "SHOP").replace(&t.0.join(folder).to_string_lossy().to_string(), "TOP").replace(&format!("{}/till/", folder), "FOLDER/till/");
            said.push(asks.iter().map(|a| plain(run(dir, a).1)).collect());
        }
        for (i, a) in asks.iter().enumerate() {
            assert_eq!(said[0][i], said[1][i], "{:?}, {}", a, step);
        }
        assert!(said[0][0].contains("\"errors\": 0") || said[0][0].contains("\"ok\": true"), "{}", said[0][0]);
        assert!(said[0][4].contains("private: true") && said[0][4].contains("FOLDER/till/words.yaml"), "what format 4 can't hold: {}", said[0][4]);
        graded.push(said[0][3].clone());
    }
    // a row an extension adds is data: the grade given to the base's entity holds
    assert_eq!(graded[1], graded[2], "a row more");
    assert_ne!(graded[0], graded[1], "a grade was given");
}

/// A definition in a folder of the space's own called `uses/` is the space's: it is edited where it is,
/// and nothing says it comes from a base. Built on a real base too, whose own files stay the base's.
#[test]
fn its_definitions_are_the_space_s_own() {
    let t = Tmp::new("edit");
    let cart = ORDER.replace("Order", "Cart").replace("order_id", "cart_id");
    write(&t.0.join("base"), &[("ontology.yaml", "name: base\nformat: 5\n"), ("types/order.yaml", ORDER), ("glossary.yaml", WOMBAT)]);
    for (name, uses, first) in [("alone", "", ORDER), ("built", "uses:\n  - space: base\n", "")] {
        let dir = t.0.join(name);
        write(&dir, &[("ontology.yaml", &format!("name: shop\nformat: 5\n{}", uses)), ("uses/space-till/types/cart.yaml", &cart)]);
        if !first.is_empty() {
            write(&dir, &[("types/order.yaml", first)]);
        }
        let s = Space::load(&dir).unwrap();
        assert!(s.validate().ok(), "{}: {:?}", name, s.validate().diagnostics());
        s.propose(&Change::ops([json!({ "op": "set_type_description", "type": "Cart", "text": "One visit to the shop." })]), &Note::new("r")).unwrap();
        let w = s.proposals().unwrap().remove(0);
        assert!(s.accept(&w, &Decider::person("Sam")).unwrap().written);
        assert!(fs::read_to_string(dir.join("uses/space-till/types/cart.yaml")).unwrap().contains("One visit to the shop."), "{}: edited where it is", name);
        let from = |entity: &str| serde_json::from_str::<Json>(&run(&dir, &["describe", entity, "--json"]).1).unwrap()["comes_from"].clone();
        assert_eq!(from("Cart"), if uses.is_empty() { Json::Null } else { json!("this space") }, "{}", name);
        assert_eq!(from("Order"), if uses.is_empty() { Json::Null } else { json!("space base") }, "{}", name);
    }
    // the base's private word is no file of the space built on it: Push has nothing to refuse
    if Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let (dir, bare) = (t.0.join("built"), t.0.join("built.git"));
        git(&t.0, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), "/.lorefile/\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Start"]);
        git(&dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        let (ok, said) = run(&dir, &["push"]);
        assert!(ok && held(&bare).contains("One visit") && !held(&bare).contains("wombat"), "{}", said);
    }
}
