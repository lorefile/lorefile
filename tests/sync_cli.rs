//! `lorefile sync` as a person uses it (#66): the program run in a shell, and each command it prints run
//! as it was printed. Two copies share a bare repository in a folder; every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds, in a shell
#![cfg(all(feature = "cli", unix))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const INVOICE: &str = "entity: Invoice\ndescription: A bill.\nproperties:\n  invoice_id: { type: string, key: true, description: The number. }\n";
const PROJECT: &str = "entity: Project\ndescription: Work.\nproperties:\n  project_id: { type: string, key: true, description: The code. }\n";

/// An entity with a link to Project: it can't be made again where Project is gone.
fn linked(name: &str) -> String {
    format!("entity: {0}\ndescription: One {0}.\nproperties:\n  id: {{ type: string, key: true, description: The number. }}\nrelationships:\n  project: {{ to: Project, cardinality: many-to-one, description: Its project. }}\n", name)
}

struct Copies(PathBuf);

impl Drop for Copies {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

impl Copies {
    /// Sam's copy and Kim's of one space; `None` without git, which sets them up.
    fn new(tag: &str) -> Option<Copies> {
        if !Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()) {
            return None;
        }
        let c = Copies(std::env::temp_dir().join(format!("lorefile-sync-cli-{}-{}", tag, std::process::id())));
        let _ = fs::remove_dir_all(&c.0);
        fs::create_dir_all(c.0.join("sam/types")).unwrap();
        git(&c.0, &["init", "-q", "--bare", "-b", "main", "shared.git"]);
        git(&c.0.join("sam"), &["init", "-q", "-b", "main"]);
        c.save("sam", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/invoice.yaml", INVOICE), ("types/project.yaml", PROJECT)], "Start");
        git(&c.0.join("sam"), &["remote", "add", "origin", c.0.join("shared.git").to_str().unwrap()]);
        git(&c.0.join("sam"), &["push", "-q", "origin", "main"]);
        git(&c.0, &["clone", "-q", "shared.git", "kim"]);
        Some(c)
    }

    /// A commit by hand in one copy: these files, an empty text taking one away. Kim's is pushed.
    fn save(&self, who: &str, files: &[(&str, &str)], message: &str) {
        let dir = self.0.join(who);
        for (rel, text) in files {
            if text.is_empty() { fs::remove_file(dir.join(rel)).unwrap() } else { fs::write(dir.join(rel), text).unwrap() }
        }
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", message]);
        if who == "kim" {
            git(&dir, &["push", "-q", "origin", "HEAD"]);
        }
    }

    /// A command run in a shell beside the copies, `lorefile` being the program under test: whether it
    /// worked, and what it printed.
    fn sh(&self, command: &str) -> (bool, String) {
        let bin = Path::new(env!("CARGO_BIN_EXE_lorefile")).parent().unwrap().to_path_buf();
        let path = std::env::join_paths([bin].into_iter().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
        let out = Command::new("sh").arg("-c").arg(command).current_dir(&self.0).env("PATH", path).output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn read(&self, who: &str, rel: &str) -> String {
        fs::read_to_string(self.0.join(who).join(rel)).unwrap_or_default()
    }
}

/// The command the program printed to answer with, as it was printed.
fn printed(said: &str) -> String {
    let at = said.find("To answer, run this").unwrap_or_else(|| panic!("no command: {}", said));
    said[at..].lines().nth(1).unwrap().trim().to_string()
}

fn conflicts(said: &str) -> Vec<&str> {
    said.lines().filter_map(|l| l.strip_prefix("Conflict: ")).collect()
}

/// A conflict, and a change that can't be made again, which is only found once the conflict is answered:
/// each printed command is the next step, and the second has both answers in it.
#[test]
fn a_conflict_and_then_a_refused_change_are_answered_in_two_steps() {
    let Some(c) = Copies::new("two-steps") else { return };
    c.save("sam", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Sam's bill."))], "Invoice, Sam");
    c.save("sam", &[("types/visit.yaml", &linked("Visit"))], "Add Visit");
    c.save("kim", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Kim's bill.")), ("types/project.yaml", "")], "Invoice, Kim; no Project");
    let (ok, first) = c.sh("lorefile sync --dir sam");
    assert!(!ok && conflicts(&first) == ["entity Invoice"], "{}", first);
    assert_eq!(printed(&first), "lorefile sync --dir \"sam\" --keep SIDE \"entity Invoice\"");
    let (ok, second) = c.sh(&printed(&first).replace("SIDE", "ours"));
    assert!(!ok && conflicts(&second).len() == 1 && conflicts(&second)[0].starts_with("change "), "{}", second);
    assert!(second.contains("it repeats your answers so far") && second.contains("A later change that builds on it may be asked about too."), "{}", second);
    let (ok, third) = c.sh(&printed(&second));
    assert!(ok && third.contains("Left out 1 of yours") && third.contains("Pushed"), "{}\n{}", printed(&second), third);
    assert!(c.read("sam", "types/invoice.yaml").contains("Sam's bill.") && c.read("sam", "types/visit.yaml").is_empty());
    assert_eq!(git(&c.0.join("sam"), &["rev-parse", "HEAD"]), git(&c.0.join("shared.git"), &["rev-parse", "main"]));
}

/// Two changes that can't be made again come up one after the other, and both can be left out.
#[test]
fn two_refused_changes_are_left_out_one_after_the_other() {
    let Some(c) = Copies::new("two-refused") else { return };
    c.save("sam", &[("types/visit.yaml", &linked("Visit"))], "Add Visit");
    c.save("sam", &[("types/site.yaml", &linked("Site"))], "Add Site");
    c.save("sam", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Sam's bill."))], "Invoice, Sam");
    c.save("kim", &[("types/project.yaml", "")], "No Project");
    let (ok, first) = c.sh("lorefile sync --dir sam");
    assert!(!ok && first.contains("Add Visit"), "{}", first);
    let (ok, second) = c.sh(&printed(&first));
    assert!(!ok && second.contains("Add Site") && conflicts(&second) != conflicts(&first), "{}", second);
    // a change that can't be made again can't be kept: it is asked about again, with the same command
    let (ok, kept) = c.sh(&printed(&first).replace("theirs", "ours"));
    assert!(!ok && kept.contains("Add Visit") && printed(&kept) == printed(&first), "{}", kept);
    let (ok, third) = c.sh(&printed(&second));
    assert!(ok && third.contains("Left out 2 of yours") && third.contains("Pushed"), "{}\n{}", printed(&second), third);
    assert!(c.read("sam", "types/invoice.yaml").contains("Sam's bill."));
}

/// When a copy moved on between two steps, no answer counts any more: it lists how things stand now, and
/// the command it prints starts again with none of them.
#[test]
fn answers_start_again_when_a_copy_moved_on() {
    let Some(c) = Copies::new("moved") else { return };
    c.save("sam", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Sam's bill."))], "Invoice, Sam");
    c.save("sam", &[("types/visit.yaml", &linked("Visit"))], "Add Visit");
    c.save("kim", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Kim's bill.")), ("types/project.yaml", "")], "Invoice, Kim; no Project");
    let first = c.sh("lorefile sync --dir sam").1;
    let second = c.sh(&printed(&first).replace("SIDE", "ours")).1;
    c.save("kim", &[("types/invoice.yaml", &INVOICE.replace("A bill.", "Kim's bill, said again."))], "Invoice, Kim again");
    let (ok, third) = c.sh(&printed(&second));
    assert!(!ok && third.contains("An answer counts for what you were shown") && third.contains("said again") && conflicts(&third) == ["entity Invoice"], "{}", third);
    assert_eq!(printed(&third), printed(&first));
    // an answer from before, for something not listed since, counts for nothing
    let (ok, old) = c.sh(&printed(&second));
    assert!(!ok && conflicts(&old) == ["entity Invoice"], "{}", old);
}
