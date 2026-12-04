//! Your space as notes (#41, experimental), end to end with the real binary: `export --markdown`
//! writes one note per entity, action, word and website with front matter and `[[links]]`, never
//! writes over a note a person wrote or edited and never deletes one; `import --from-markdown`
//! reads what a person edited back as one proposal, and nothing reaches the space until a person
//! accepts it. Private definitions stay out unless asked, both ways. Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn lorefile(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-md-it-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    fn join(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// Sam's space: three entities, one action, one word, one website and one guardrail.
fn sam(dir: &Path) {
    write(dir, "ontology.yaml", "name: sam-consulting\nversion: 0.1.0\nformat: 5\ndescription: Sam's consulting practice.\nareas:\n  - name: Delivery\n    description: The work itself.\n");
    write(
        dir,
        "types/project.yaml",
        "entity: Project\ndescription: A piece of work with a start and an end.\narea: Delivery\nproperties:\n  project_id: { type: string, key: true, description: \"Internal id, e.g. P-001\" }\n  status: { type: enum, values: [open, done] }\n  budget: { type: number, unit: USD, description: Agreed budget }\nrelationships:\n  for_client: { to: Client, cardinality: many-to-one, description: Who pays for it }\n  billed_to: { to: Account, cardinality: many-to-one }\n",
    );
    write(dir, "types/client.yaml", "entity: Client\ndescription: Someone Sam works for.\nproperties:\n  client_id: { type: string, key: true }\n  name: { type: string, description: What they are called }\n");
    write(dir, "types/account.yaml", "entity: Account\ndescription: Where invoices go.\nproperties:\n  account_id: { type: string, key: true }\n");
    write(dir, "actions/close_project.yaml", "action: close_project\ndescription: Mark a project done and send the final invoice.\ninputs:\n  project: Project\n  note: string?\n");
    write(dir, "constraints.yaml", "constraints:\n  - id: PER-001\n    name: Invoices go to active projects only\n    applies_to: Project\n    rule: status == 'open'\n    severity: block\n    rationale: A done project takes no invoice.\n");
    write(dir, "glossary.yaml", "terms:\n  - term: gig\n    means: Project\n    description: Sam's word for a small project.\n");
    write(dir, "sources/client_portal.yaml", "connection: client_portal\nkind: website\ndescription: The portal where clients approve timesheets.\nurl: https://portal.example.com\naccount: Sam at Acme\npages:\n  timesheets: /clients/*/timesheets\nnotes:\n  - Approvals close on Fridays.\n");
}

/// Sam's space with private definitions: the entity Retainer, the field Project.day_rate, the word
/// "vip" (under private/), and the action retain, which takes a Retainer.
fn sam_private(dir: &Path) {
    sam(dir);
    write(dir, "types/retainer.yaml", "entity: Retainer\ndescription: A monthly fee for being on call.\nprivate: true\nproperties:\n  retainer_id: { type: string, key: true }\n");
    let p = fs::read_to_string(dir.join("types/project.yaml")).unwrap().replace("  budget:", "  day_rate: { type: number, description: What Sam charges a day., private: true }\n  budget:");
    write(dir, "types/project.yaml", &p);
    write(dir, "private/glossary.yaml", "terms:\n  - term: vip\n    means: Client\n    description: A client who pays on time.\n");
    write(dir, "actions/retain.yaml", "action: retain\ndescription: Start a retainer.\ninputs:\n  retainer: Retainer\n");
}

fn export(space: &Path, out: &Path, extra: &[&str]) -> (bool, String, String) {
    let mut args = vec!["export", "--markdown", "--out", out.to_str().unwrap(), "--no-examples", "--dir", space.to_str().unwrap()];
    args.extend_from_slice(extra);
    lorefile(&args)
}

/// Every file under a folder (`.lorefile/` aside), by its path with `/`.
fn files(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, at: &Path, out: &mut BTreeMap<String, String>) {
        for e in fs::read_dir(at).unwrap().filter_map(|e| e.ok()) {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().unwrap().is_dir() {
                if name != ".lorefile" && name != ".git" {
                    walk(base, &p, out);
                }
            } else if !e.file_type().unwrap().is_symlink() {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, fs::read_to_string(&p).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out
}

/// The targets of every `[[link]]` in a text.
fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find("[[") {
        let Some(b) = rest[a + 2..].find("]]") else { break };
        let inner = &rest[a + 2..a + 2 + b];
        out.push(inner.split('|').next().unwrap().to_string());
        rest = &rest[a + 2 + b + 2..];
    }
    out
}

/// The front matter's keys, in order.
fn keys(text: &str) -> Vec<String> {
    let fm = text.strip_prefix("---\n").unwrap().split("\n---\n").next().unwrap();
    fm.lines().filter(|l| !l.starts_with(' ') && l.contains(':')).map(|l| l.split(':').next().unwrap().to_string()).collect()
}

fn base_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap().trim_end_matches(".md").to_string()
}

fn mtimes(dir: &Path) -> BTreeMap<String, std::time::SystemTime> {
    files(dir).keys().map(|k| (k.clone(), fs::metadata(dir.join(k)).unwrap().modified().unwrap())).collect()
}

// ===========================================================================
// Part 1: the export
// ===========================================================================

#[test]
fn export_writes_one_note_per_entity_action_word_and_site() {
    let s = Scratch::new("seven");
    let (space, out) = (s.join("sam-consulting"), s.join("vault"));
    sam(&space);
    let (ok, stdout, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert_eq!(stdout, "", "the export says what it did on stderr");
    assert!(err.contains("wrote 7 notes into"), "{}", err);
    let got = files(&out);
    let names: Vec<&str> = got.keys().map(|k| k.as_str()).collect();
    assert_eq!(names, vec!["actions/close_project (action).md", "entities/Account.md", "entities/Client.md", "entities/Project.md", "sam-consulting (lorefile).md", "sites/client_portal (site).md", "words/gig (word).md"]);
    let project = &got["entities/Project.md"];
    assert_eq!(keys(project), vec!["lorefile", "name", "space", "hash", "area", "base"], "{}", project);
    assert!(project.starts_with("---\nlorefile: entity\nname: Project\nspace: sam-consulting\nhash: "), "{}", project);
    assert!(project.contains("area: Delivery\nbase:\n  - description "), "{}", project);
    for line in ["# Project", "A piece of work with a start and an end.", "- **project_id** (string, key): Internal id, e.g. P-001", "- **status** (enum: open, done)", "- **budget** (number, USD): Agreed budget", "- **for_client** → [[Client]] (many-to-one): Who pays for it", "- **billed_to** → [[Account]] (many-to-one)", "- [[gig (word)|gig]]", "- PER-001 Invoices go to active projects only (block)", "- [[close_project (action)|close_project]]"] {
        assert!(project.lines().any(|l| l == line), "{:?} not in\n{}", line, project);
    }
    assert!(project.ends_with("close_project]]\n") && !project.ends_with("\n\n"), "one newline at the end");
    assert_eq!(keys(&got["words/gig (word).md"]), vec!["lorefile", "name", "space", "hash"]);
    assert!(got["words/gig (word).md"].contains("Means [[Project]]."));
    assert!(got["entities/Client.md"].contains("## Linked from\n\n- [[Project]] **for_client** (many-to-one)"), "{}", got["entities/Client.md"]);
    let action = &got["actions/close_project (action).md"];
    assert!(action.contains("- **project**: [[Project]]\n- **note**: string (optional)"), "{}", action);
    let site = &got["sites/client_portal (site).md"];
    assert!(site.contains("Address: https://portal.example.com\nSigned in as: Sam at Acme"), "{}", site);
    assert!(site.contains("- Approvals close on Fridays."), "{}", site);
    let index = &got["sam-consulting (lorefile).md"];
    assert!(index.contains("(notes format 1)"), "{}", index);
    assert!(index.contains("## Delivery\n\n- [[Project]]\n\n## No area\n\n- [[Account]]\n- [[Client]]"), "{}", index);
    // every link names a note of this export
    let bases: HashSet<String> = got.keys().map(|k| base_name(k)).collect();
    for (file, text) in &got {
        for l in links(text) {
            assert!(bases.contains(&l), "{}: [[{}]] names no note", file, l);
        }
    }
}

#[test]
fn export_twice_changes_nothing() {
    let s = Scratch::new("twice");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    assert!(export(&space, &out, &[]).0);
    let before = files(&out);
    let times = mtimes(&out);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("wrote 0 notes into") && err.contains("(7 unchanged)"), "{}", err);
    assert_eq!(files(&out), before);
    assert_eq!(mtimes(&out), times, "no file was written again");
    let (ok, stdout, _) = export(&space, &out, &["--json"]);
    assert!(ok);
    let j: Json = serde_json::from_str(&stdout).unwrap();
    assert_eq!(j["written"].as_array().unwrap().len(), 0);
    assert_eq!(j["unchanged"], 7);
    assert_eq!(j["notes_format"], 1);
}

#[test]
fn export_never_writes_over_a_hand_written_note() {
    let s = Scratch::new("mine");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    write(&out, "entities/Project.md", "# Project\n\nMy own thoughts about projects.\n");
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert_eq!(fs::read_to_string(out.join("entities/Project.md")).unwrap(), "# Project\n\nMy own thoughts about projects.\n");
    let p2 = fs::read_to_string(out.join("entities/Project 2.md")).unwrap();
    assert!(p2.contains("name: Project\n"), "{}", p2);
    assert!(fs::read_to_string(out.join("entities/Client.md")).unwrap().contains("[[Project 2|Project]]"));
}

#[test]
fn export_never_writes_over_a_note_a_person_edited() {
    let s = Scratch::new("edited");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    assert!(export(&space, &out, &[]).0);
    let note = out.join("entities/Project.md");
    let edited = fs::read_to_string(&note).unwrap().replace("A piece of work with a start and an end.", "A piece of work with a start and an end.\n\nMy aside, typed in the notes app.");
    fs::write(&note, &edited).unwrap();
    // the space changes too
    let p = fs::read_to_string(space.join("types/project.yaml")).unwrap().replace("Agreed budget", "The agreed budget");
    fs::write(space.join("types/project.yaml"), p).unwrap();
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert_eq!(fs::read_to_string(&note).unwrap(), edited, "byte for byte as the person left it");
    assert!(err.contains("kept 1 note you edited: entities/Project.md"), "{}", err);
    assert!(err.contains("lorefile import --from-markdown"), "{}", err);
}

#[test]
fn export_never_deletes() {
    let s = Scratch::new("delete");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    assert!(export(&space, &out, &[]).0);
    // Account goes: Project's link to it goes with it
    fs::remove_file(space.join("types/account.yaml")).unwrap();
    let p = fs::read_to_string(space.join("types/project.yaml")).unwrap().replace("  billed_to: { to: Account, cardinality: many-to-one }\n", "");
    fs::write(space.join("types/project.yaml"), p).unwrap();
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(out.join("entities/Account.md").is_file(), "never deleted");
    assert!(err.contains("1 note here is no longer in the export (removed, renamed or private now): entities/Account.md"), "{}", err);
    assert!(err.contains("Lorefile never deletes a note"), "{}", err);
}

#[test]
fn export_updates_a_note_the_person_moved_or_renamed() {
    let s = Scratch::new("moved");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    assert!(export(&space, &out, &[]).0);
    fs::create_dir_all(out.join("clients")).unwrap();
    fs::rename(out.join("entities/Project.md"), out.join("clients/Proj.md")).unwrap();
    let p = fs::read_to_string(space.join("types/project.yaml")).unwrap().replace("A piece of work with a start and an end.", "A piece of paid work with a start and an end.");
    fs::write(space.join("types/project.yaml"), p).unwrap();
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(fs::read_to_string(out.join("clients/Proj.md")).unwrap().contains("A piece of paid work"), "the moved note was updated where it is");
    assert!(!out.join("entities/Project.md").exists(), "no second note");
    assert!(fs::read_to_string(out.join("entities/Client.md")).unwrap().contains("[[Proj|Project]]"));
    assert!(fs::read_to_string(out.join("words/gig (word).md")).unwrap().contains("Means [[Proj|Project]]."));
}

#[test]
fn export_leaves_private_out_unless_asked() {
    let s = Scratch::new("private");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    let (ok, stdout, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    let got = files(&out);
    for (file, text) in &got {
        for name in ["Retainer", "day_rate", "vip"] {
            assert!(!file.contains(name) && !text.contains(name), "{} names {}:\n{}", file, name, text);
        }
    }
    for name in ["Retainer", "day_rate", "vip"] {
        assert!(!err.contains(name) && !stdout.contains(name), "stderr names {}: {}", name, err);
    }
    assert!(err.contains("note: Left out, private:"), "{}", err);
    assert!(err.contains("Write them with --include-private"), "{}", err);
    // asked: written, and marked
    let out2 = s.join("vault2");
    let (ok, _, err) = export(&space, &out2, &["--include-private"]);
    assert!(ok, "{}", err);
    let got = files(&out2);
    let retainer = &got["entities/Retainer.md"];
    assert!(retainer.contains("\nprivate: true\n"), "{}", retainer);
    assert!(got["entities/Project.md"].contains("- **day_rate** (number, private): What Sam charges a day."), "{}", got["entities/Project.md"]);
    assert!(got.contains_key("words/vip (word).md"));
    assert!(got.contains_key("actions/retain (action).md"));
    assert!(err.contains("these notes hold private definitions"), "{}", err);
}

#[test]
fn export_leaves_out_an_action_that_takes_a_private_entity() {
    let s = Scratch::new("leaning");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    // retain is not private itself: it is left out because it takes a Retainer, as Ossie does
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(!files(&out).keys().any(|k| k.starts_with("actions/retain")));
    assert!(files(&out).contains_key("actions/close_project (action).md"));
    assert!(err.contains("Left out with them, since each takes a private entity: action retain."), "{}", err);
}

#[test]
fn export_refuses_a_folder_inside_the_space() {
    let s = Scratch::new("inside");
    let space = s.join("sam");
    sam(&space);
    let before = files(&space);
    let (ok, _, err) = export(&space, &space.join("notes"), &[]);
    assert!(!ok);
    assert!(err.contains("write the notes outside the space's folder"), "{}", err);
    assert_eq!(files(&space), before, "nothing written");
    assert!(!space.join("notes").exists());
}

#[test]
fn export_needs_out() {
    let s = Scratch::new("needs");
    let space = s.join("sam");
    sam(&space);
    let (ok, _, err) = lorefile(&["export", "--markdown", "--no-examples", "--dir", space.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("--markdown writes many files: say where with --out <folder>"), "{}", err);
    // a file is no folder
    write(&s.0, "a-file.md", "x");
    let (ok, _, err) = export(&space, &s.join("a-file.md"), &[]);
    assert!(!ok);
    assert!(err.contains("is a file; --out takes a folder for the notes"), "{}", err);
}

#[test]
fn export_markdown_conflicts_with_ossie_and_rdf() {
    let s = Scratch::new("conflicts");
    let space = s.join("sam");
    sam(&space);
    for other in ["--ossie", "--rdf"] {
        let (ok, _, err) = lorefile(&["export", "--markdown", other, "--out", s.join("v").to_str().unwrap(), "--no-examples", "--dir", space.to_str().unwrap()]);
        assert!(!ok, "{}", other);
        assert!(err.contains("cannot be used with"), "{}: {}", other, err);
    }
    let (ok, _, err) = lorefile(&["export", "--no-examples", "--dir", space.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("--markdown (notes for a notes app)"), "{}", err);
}

#[cfg(unix)]
#[test]
fn export_does_not_follow_a_symbolic_link() {
    let s = Scratch::new("symlink");
    let (space, out, outside) = (s.join("sam"), s.join("vault"), s.join("outside"));
    sam(&space);
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, out.join("entities")).unwrap();
    std::os::unix::fs::symlink(outside.join("elsewhere.md"), out.join("gig (word).md")).unwrap();
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing written through the link");
    assert!(err.contains("skipped entities/Project.md: a symbolic link"), "{}", err);
    // the linked .md file's name is taken, and never written through
    assert!(out.join("words/gig 2 (word).md").is_file());
    assert!(!outside.join("elsewhere.md").exists());
}

#[test]
fn every_shipped_folder_exports_and_every_link_resolves() {
    let s = Scratch::new("shipped");
    for top in ["examples", "packs"] {
        for e in fs::read_dir(root().join(top)).unwrap() {
            let dir = e.unwrap().path();
            if !dir.join("ontology.yaml").is_file() {
                continue;
            }
            let out = s.join(&format!("{}-{}", top, dir.file_name().unwrap().to_string_lossy()));
            let (ok, _, err) = export(&dir, &out, &[]);
            assert!(ok, "{}: {}", dir.display(), err);
            let got = files(&out);
            assert!(got.len() > 1, "{}", dir.display());
            let bases: Vec<String> = got.keys().map(|k| base_name(k)).collect();
            let lower: HashSet<String> = bases.iter().map(|b| b.to_lowercase()).collect();
            assert_eq!(lower.len(), bases.len(), "{}: two base names equal without case", dir.display());
            let bases: HashSet<String> = bases.into_iter().collect();
            for (file, text) in &got {
                for l in links(text) {
                    assert!(bases.contains(&l), "{}: {}: [[{}]] names no note", dir.display(), file, l);
                }
            }
        }
    }
}
