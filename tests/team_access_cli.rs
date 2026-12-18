//! Access per space on the command line (specs/2026-12-18-access-per-space-in-workspace.md, Part 9 and 11), with
//! the real binary: `lorefile team add --space`, `team access`, `team list`, and `workspace make`. Every name is
//! made up: the agency acme, with Sam, Priya and Kit.
#![cfg(unix)]
#![cfg(feature = "cli")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-team-access-cli-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    for s in ["acme-base", "acme-dev", "client-globex"] {
        fs::create_dir_all(top.join(s)).unwrap();
        fs::write(top.join(s).join("ontology.yaml"), format!("name: {}\nformat: 5\ndescription: One of acme's spaces.\n", s)).unwrap();
    }
    Folder(top)
}

fn lorefile(dir: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", dir.to_str().unwrap()]).args(args).output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn team_add_and_team_access_say_who_opens_what_and_refuse_what_isnt_there() {
    let f = folder("team");
    let (ok, out) = lorefile(&f.0, &["team", "add", "Sam", "--space", "acme-dev=editor"]);
    assert!(ok && out.contains("Sam opens acme-dev (Editor)."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "add", "Kit"]);
    assert!(ok && out.contains("Kit opens every space, Editor, as everybody did before"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "add", "Priya", "--space", "acme-base=reader", "--space", "client-globex=suggester"]);
    assert!(ok, "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "access", "Priya", "--space", "acme-dev=reader"]);
    assert!(ok && out.contains("Gave Priya acme-dev as Reader.") && out.contains("Priya opens acme-base (Reader), acme-dev (Reader), client-globex (Suggester)."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "access", "Priya", "--remove-space", "acme-dev"]);
    assert!(ok && out.contains("Took acme-dev away from Priya (was Reader)."), "{}", out);
    // every space for Kit: --remove-space is refused until Kit has a list
    let (ok, out) = lorefile(&f.0, &["team", "access", "Kit", "--remove-space", "acme-dev"]);
    assert!(!ok && out.contains("Kit opens every space"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "access", "Kit", "--every-space", "reader"]);
    assert!(ok && out.contains("Kit opens every space, Reader."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "list"]);
    assert!(ok && out.contains("acme-base (reader), client-globex (suggester)") && out.contains("every space (reader)") && out.contains("acme-dev (editor)"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["--json", "team", "list"]);
    let j: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("{}", out));
    assert!(ok && j["people"][0]["access"] == serde_json::json!({ "spaces": { "acme-dev": { "role": "editor" } } }), "{}", out);
    // a space the folder doesn't hold, a role that isn't one, the global -s before `team add`
    let (ok, out) = lorefile(&f.0, &["team", "add", "Zoe", "--space", "nope=reader"]);
    assert!(!ok && out.contains("no space named 'nope'"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["team", "add", "Zoe", "--space", "acme-dev=boss"]);
    assert!(!ok && out.contains("`boss` is no role"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["-s", "acme-dev", "team", "add", "Zoe", "--space", "acme-dev=reader"]);
    assert!(!ok && out.contains("-s/--space before `team add`"), "{}", out);
    assert!(!lorefile(&f.0, &["team", "list"]).1.contains("Zoe"));
    // each change is a line in the log, by the command line
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 6, "{}", log);
    assert!(log.lines().all(|l| l.contains("\"by\":\"the command line\"")), "{}", log);
    // several flags at once are checked together and written once: one refused leaves Priya as she was
    let before = lorefile(&f.0, &["--json", "team", "list"]).1;
    let (ok, out) = lorefile(&f.0, &["team", "access", "Priya", "--space", "acme-dev=editor", "--space", "nope=reader"]);
    assert!(!ok && out.contains("no space named 'nope'"), "{}", out);
    assert_eq!(lorefile(&f.0, &["--json", "team", "list"]).1, before, "nothing of it written");
    let (ok, out) = lorefile(&f.0, &["team", "access", "Priya", "--space", "acme-dev=editor", "--remove-space", "client-globex"]);
    assert!(ok && out.contains("Priya opens acme-base (Reader), acme-dev (Editor)."), "{}", out);
    assert_eq!(fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap().lines().count(), 7, "one line for both");
}

#[test]
fn workspace_make_moves_a_one_space_folder_and_leaves_it_as_it_was() {
    let f = folder("ws");
    let one = f.0.join("acme-dev");
    let (ok, out) = lorefile(&one, &["team", "add", "Sam"]);
    assert!(ok, "{}", out);
    let (ok, out) = lorefile(&one, &["token", "add", "nightly", "--level", "read"]);
    assert!(ok, "{}", out);
    let to = f.0.join("acme-co");
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["workspace", "make"]).arg(&to).arg("--from").arg(&one).output().unwrap();
    let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success() && out.contains("with acme-dev as its first space") && out.contains("lorefile serve --dir"), "{}", out);
    assert!(to.join("acme-dev/ontology.yaml").exists() && to.join(".lorefile/team.json").exists() && to.join(".lorefile/tokens.json").exists());
    assert!(!to.join("acme-dev/.lorefile/team.json").exists(), "the sign-in files belong to the workspace now");
    assert!(one.join(".lorefile/team.json").exists(), "the old folder is left as it was");
    assert!(lorefile(&to, &["team", "list"]).1.contains("Sam"));
    assert!(lorefile(&to, &["token", "list"]).1.contains("nightly"));
    // a folder of spaces is a workspace already; a folder that is there and not empty is refused
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["workspace", "make"]).arg(f.0.join("again")).arg("--from").arg(&f.0).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("is not one space"));
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["workspace", "make"]).arg(&to).arg("--from").arg(&one).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("not empty"));
}

#[test]
fn space_list_rename_archive_and_restore_on_the_command_line() {
    let f = folder("space");
    fs::write(f.0.join("acme-dev/ontology.yaml"), "name: Acme developers\nformat: 5\ndescription: One of acme's spaces.\nuses:\n  - { space: acme-base }\n").unwrap();
    let (ok, out) = lorefile(&f.0, &["space", "rename", "client-globex", "Globex (EU)"]);
    assert!(ok && out.contains("Queued the rename of client-globex as p-") && out.contains("a person accepts it on the page"), "{}", out);
    assert!(fs::read_to_string(f.0.join("client-globex/ontology.yaml")).unwrap().starts_with("name: client-globex"), "nothing written past a person");
    let (ok, out) = lorefile(&f.0, &["space", "archive", "acme-base"]);
    assert!(!ok && out.contains("acme-base can't be archived: acme-dev builds on it."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["space", "archive", "client-globex", "--by", "Dana"]);
    assert!(ok && out.contains("Archived client-globex."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["space", "list"]);
    assert!(ok && out.contains("archived") && out.contains("by Dana") && out.contains("built on by acme-dev"), "{}", out);
    // by its manifest's name, as every list shows a space
    assert!(out.contains("Acme developers"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["space", "delete", "client-globex", "--confirm", "acme-dev"]);
    assert!(!ok && out.contains("type client-globex's name"), "{}", out);
    let (ok, out) = lorefile(&f.0, &["space", "restore", "client-globex"]);
    assert!(ok && out.contains("Restored client-globex."), "{}", out);
    let (ok, out) = lorefile(&f.0, &["space", "delete", "client-globex", "--confirm", "client-globex"]);
    assert!(!ok && out.contains("is not archived"), "{}", out);
    assert!(lorefile(&f.0, &["space", "archive", "client-globex"]).0);
    let (ok, out) = lorefile(&f.0, &["space", "delete", "client-globex", "--confirm", "client-globex"]);
    assert!(ok && out.contains("Deleted client-globex for good."), "{}", out);
    assert!(!f.0.join("client-globex").exists());
    let (ok, out) = lorefile(&f.0, &["--json", "space"]);
    assert!(ok && !out.contains("\"archived\": {"), "{}", out);
}
