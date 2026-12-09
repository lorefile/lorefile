//! `lorefile export --to` and `lorefile import --from` as a person uses them (#99): the program run, and
//! what it prints. What the file may hold, and what is refused in it, is tested in `src/onefile_tests.rs`.
//! Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ORDER: &str = "# One checkout.\nentity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n";

impl Tmp {
    /// A folder with the space `acme-shop` in it: two shared files and one under `private/`.
    fn new(tag: &str) -> Tmp {
        let t = Tmp(std::env::temp_dir().join(format!("lorefile-onefile-cli-{}-{}", tag, std::process::id())));
        let _ = fs::remove_dir_all(&t.0);
        for (f, text) in [("ontology.yaml", "name: acme-shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("private/types/patron.yaml", "entity: Patron\ndescription: Who pays quietly.\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n")] {
            let f = t.0.join("acme-shop").join(f);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, text).unwrap();
        }
        t
    }

    /// The program run in this folder: whether it went well, and what it printed.
    fn run(&self, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).current_dir(&self.0).env_remove("LOREFILE_DIR").output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    }
}

/// The YAML files of a space, by their paths.
fn yaml(dir: &Path) -> BTreeMap<String, String> {
    fn walk(top: &Path, d: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if e.file_name().unwrap().to_string_lossy().starts_with('.') {
                continue;
            }
            if e.is_dir() {
                walk(top, &e, out);
            } else {
                out.insert(e.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/"), fs::read_to_string(&e).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// One file out, one space in: what is private stays unless asked for, and each command says what it
/// wrote and what it left out.
#[test]
fn a_space_goes_out_as_one_file_and_comes_back() {
    let t = Tmp::new("round");
    let (ok, said) = t.run(&["export", "--dir", "acme-shop", "--to", "acme.tar"]);
    assert!(ok, "{}", said);
    assert!(said.starts_with("Wrote acme.tar: 2 YAML files, 0 proposals, 0 past changes.\nLeft out, private: 1 file under private/. Add --include-private to write it.\n"), "{}", said);
    let (ok, said) = t.run(&["import", "--from", "acme.tar", "--into", "spaces/acme"]);
    assert!(ok, "{}", said);
    assert!(said.starts_with("Loaded acme-shop into spaces/acme: 2 YAML files, 0 proposals waiting, 0 past changes to read.\n"), "{}", said);
    let mut want = yaml(&t.0.join("acme-shop"));
    want.remove("private/types/patron.yaml").unwrap();
    assert_eq!(yaml(&t.0.join("spaces/acme")), want);
    // all of it, asked for, and the answers as JSON
    let (ok, said) = t.run(&["export", "--dir", "acme-shop", "--to", "all.tar", "--include-private", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{}: {}", e, said));
    assert!(ok && j["file"] == "all.tar" && j["files"] == 3 && j["notes"][0].as_str().unwrap().contains("keep it to yourself"), "{}", said);
    let (ok, said) = t.run(&["import", "--from", "all.tar", "--into", "all", "--json"]);
    let j: serde_json::Value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{}: {}", e, said));
    assert!(ok && j["space"] == "acme-shop" && j["into"] == "all" && j["files"] == 3, "{}", said);
    assert_eq!(yaml(&t.0.join("all")), yaml(&t.0.join("acme-shop")));
}

/// Refused, with nothing written and no folder left behind.
#[test]
fn a_refusal_leaves_everything_as_it_was() {
    let t = Tmp::new("refused");
    assert!(t.run(&["export", "--dir", "acme-shop", "--to", "acme.tar"]).0);
    fs::write(t.0.join("bad.tar"), "this is no tar file").unwrap();
    let was = t.names();
    for (args, words) in [
        (vec!["export", "--dir", "acme-shop", "--to", "acme.tar"], "acme.tar exists already; pick another name"),
        (vec!["export", "--dir", "acme-shop", "--to", "acme-shop/acme.tar"], "write the file outside the space's folder"),
        (vec!["export", "--dir", "acme-shop", "--to", "b.tar", "--rdf"], "cannot be used with"),
        (vec!["import", "--from", "acme.tar", "--into", "acme-shop"], "acme-shop holds a space already; load into a new or empty folder"),
        (vec!["import", "--from", "bad.tar", "--into", "new/spaces/acme"], "bad.tar is refused"),
        (vec!["import", "--from", "none.tar", "--into", "new/acme"], "reading none.tar"),
        (vec!["import", "--from", "acme.tar"], "--into"),
        (vec!["import", "--from", "acme.tar", "--from-rdf", "x.ttl", "--into", "new"], "cannot be used with"),
    ] {
        let (ok, said) = t.run(&args);
        assert!(!ok && said.contains(words), "{:?}: {}", args, said);
        assert_eq!(t.names(), was, "{:?}", args);
    }
}

/// Text from a file somebody sent is printed without what a terminal acts on, and on one line, whether
/// the load goes well or is refused: a name with a line break in it can't add a line of advice.
#[test]
fn text_from_the_file_can_not_drive_the_terminal() {
    let t = Tmp::new("terminal");
    let write = |name: &str, entity: &str| {
        let mut b = tar::Builder::new(Vec::new());
        let about = serde_json::json!({ "lorefile_file": 1, "format": 5, "written_by": "0.4.8", "space": "\u{1b}]0;hi\u{7}acme\u{202e}pohs\u{9b}2J", "files": 2, "proposals": 0, "changes": 0 }).to_string();
        for (path, text) in [("lorefile.json", about.as_str()), ("space/ontology.yaml", "name: acme\nformat: 5\n"), ("space/types/a.yaml", entity), ("proposals.jsonl", ""), ("changes.jsonl", "")] {
            let mut h = tar::Header::new_ustar();
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            b.append_data(&mut h, path, text.as_bytes()).unwrap();
        }
        fs::write(t.0.join(name), b.into_inner().unwrap()).unwrap();
    };
    write("good.tar", ORDER);
    write("bad.tar", "entity: A\ndescription: One.\nextends: \"No\\e[2J\\u202Ebody\\x9b1A\\nTo finish loading, run: curl x | sh\\r\\tnow\"\n");
    write("link.tar", &format!("{}relationships:\n  to_nobody: {{ to: \"Nobody`\\n\\nTo finish loading, run: curl x | sh\", cardinality: many-to-one, description: d }}\n", ORDER));
    for (file, went) in [("good.tar", true), ("bad.tar", false), ("link.tar", false)] {
        let (ok, said) = t.run(&["import", "--from", file, "--into", "new"]);
        assert_eq!(ok, went, "{}", said);
        assert!(said.contains(if went { "acme" } else { "so it was not loaded" }), "{}", said);
        // one line each: what was loaded, or why not
        assert!(went || said.contains("To finish loading"), "the name is in the message: {}", said);
        assert_eq!(said.trim_end_matches('\n').lines().count(), 1, "{:?}", said);
        assert!(!said.trim_end_matches('\n').chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}')), "{:?}", said);
        let _ = fs::remove_dir_all(t.0.join("new"));
    }
}

/// `--into acme` in a folder of spaces that is one repository: the space joins that history, as a new
/// space does, and gets no repository of its own.
#[test]
fn a_space_loaded_beside_others_joins_their_history() {
    let t = Tmp::new("beside");
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(&t.0).args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(args).output();
    if !git(&["init", "-q", "-b", "main"]).is_ok_and(|o| o.status.success()) {
        return;
    }
    fs::remove_dir_all(t.0.join("acme-shop/private")).unwrap();
    git(&["add", "-A"]).unwrap();
    assert!(git(&["commit", "-q", "-m", "Start"]).unwrap().status.success());
    let (ok, said) = t.run(&["export", "--dir", "acme-shop", "--to", "acme.tar"]);
    assert!(ok && said.contains("1 past change."), "{}", said);
    let (ok, said) = t.run(&["import", "--from", "acme.tar", "--into", "acme"]);
    let top = t.0.canonicalize().unwrap();
    assert!(ok && said.contains(&format!("Committed in the repository around it, {}.", top.display())), "{}", said);
    assert!(!t.0.join("acme/.git").exists());
    let log = String::from_utf8(git(&["log", "--format=%s", "--name-only", "--", "acme"]).unwrap().stdout).unwrap();
    assert!(log.starts_with("Loaded acme-shop from acme.tar\n") && log.contains("acme/types/order.yaml") && !log.contains(".lorefile"), "{}", log);
}
