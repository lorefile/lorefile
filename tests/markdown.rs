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

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().filter_map(|e| e.ok()) {
        let name = e.file_name();
        if name == ".lorefile" || name == ".git" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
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

/// The front matter's top-level keys, in order.
fn keys(text: &str) -> Vec<String> {
    let fm = text.strip_prefix("---\n").unwrap().split("\n---\n").next().unwrap();
    fm.lines().filter(|l| !l.starts_with(' ') && l.contains(':')).map(|l| l.split(':').next().unwrap().to_string()).collect()
}

/// The keys of Lorefile's own `lorefile:` map, in order.
fn our_keys(text: &str) -> Vec<String> {
    let fm = text.strip_prefix("---\n").unwrap().split("\n---\n").next().unwrap();
    let block = fm.split("\n").skip_while(|l| *l != "lorefile:").skip(1).take_while(|l| l.starts_with(' '));
    block.filter(|l| l.starts_with("  ") && !l.starts_with("   ") && l.contains(':')).map(|l| l.trim().split(':').next().unwrap().to_string()).collect()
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
    assert_eq!(keys(project), vec!["lorefile"], "{}", project);
    assert_eq!(our_keys(project), vec!["kind", "name", "space", "hash", "area", "base"], "{}", project);
    assert!(project.starts_with("---\nlorefile:\n  kind: entity\n  name: Project\n  space: sam-consulting\n  hash: "), "{}", project);
    assert!(project.contains("  area: Delivery\n  base:\n    - description "), "{}", project);
    for line in ["# Project", "A piece of work with a start and an end.", "- **project_id** (string, key): Internal id, e.g. P-001", "- **status** (enum: open, done)", "- **budget** (number, USD): Agreed budget", "- **for_client** → [[Client]] (many-to-one): Who pays for it", "- **billed_to** → [[Account]] (many-to-one)", "- [[gig (word)|gig]]", "- PER-001 Invoices go to active projects only (block)", "- [[close_project (action)|close_project]]"] {
        assert!(project.lines().any(|l| l == line), "{:?} not in\n{}", line, project);
    }
    assert!(project.ends_with("close_project]]\n") && !project.ends_with("\n\n"), "one newline at the end");
    assert_eq!(our_keys(&got["words/gig (word).md"]), vec!["kind", "name", "space", "hash"]);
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
    assert!(p2.contains("  name: Project\n"), "{}", p2);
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
    assert!(retainer.contains("\n  private: true\n"), "{}", retainer);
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

// ===========================================================================
// Part 2: the import
// ===========================================================================

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// The space's own history, as `lorefile serve` starts it: `main`, everything committed.
fn history(dir: &Path) {
    write(dir, ".gitignore", ".lorefile/\nprivate/\n");
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "start"]);
}

fn import(space: &Path, notes: &Path, extra: &[&str]) -> (bool, String, String) {
    let mut args = vec!["import", "--from-markdown", notes.to_str().unwrap(), "--into", space.to_str().unwrap()];
    args.extend_from_slice(extra);
    lorefile(&args)
}

/// Every proposal the space holds.
fn proposals(space: &Path) -> Vec<Json> {
    let dir = space.join(".lorefile/proposals");
    let mut out: Vec<Json> = fs::read_dir(&dir).map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()).collect()).unwrap_or_default();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out
}

fn pending(space: &Path) -> Vec<Json> {
    proposals(space).into_iter().filter(|p| p["status"] == "pending").collect()
}

/// A proposal's files, by path.
fn proposed(p: &Json) -> BTreeMap<String, String> {
    p["files"].as_array().unwrap().iter().map(|f| (f["file"].as_str().unwrap().to_string(), f["content"].as_str().unwrap().to_string())).collect()
}

/// What Accept writes: the proposal's files into the space, and the proposal marked accepted.
fn accept(space: &Path, p: &Json) {
    for (f, text) in proposed(p) {
        write(space, &f, &text);
    }
    let path = space.join(format!(".lorefile/proposals/{}.json", p["id"].as_str().unwrap()));
    let mut j: Json = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    j["status"] = Json::from("accepted");
    fs::write(&path, serde_json::to_string_pretty(&j).unwrap()).unwrap();
}

fn edit(path: &Path, from: &str, to: &str) {
    let t = fs::read_to_string(path).unwrap();
    assert!(t.contains(from), "{:?} not in {}:\n{}", from, path.display(), t);
    fs::write(path, t.replacen(from, to, 1)).unwrap();
}

/// Sam's space and its notes, exported once.
fn sam_and_notes(s: &Scratch, extra: &[&str]) -> (PathBuf, PathBuf) {
    let (space, out) = (s.join("sam-consulting"), s.join("vault"));
    sam(&space);
    let (ok, _, err) = export(&space, &out, extra);
    assert!(ok, "{}", err);
    (space, out)
}

#[test]
fn an_edited_description_and_a_new_word_come_back_as_one_proposal() {
    let s = Scratch::new("issue");
    let (space, out) = (s.join("sam-consulting"), s.join("vault"));
    sam(&space);
    let git_on = has_git();
    if git_on {
        history(&space);
    }
    let head = if git_on { git(&space, &["rev-parse", "HEAD"]) } else { String::new() };
    assert!(export(&space, &out, &[]).0);
    let before = files(&space);
    let note = out.join("entities/Project.md");
    edit(&note, "A piece of work with a start and an end.", "A piece of paid work, with a start and an end.");
    edit(&note, "- [[gig (word)|gig]]", "- [[gig (word)|gig]]\n- job");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("read 7 notes in"), "{}", err);
    assert!(err.contains("(6 unchanged, 1 edited)"), "{}", err);
    assert!(err.contains("  ~ described Project"), "{}", err);
    assert!(err.contains("  + added the word \"job\" for Project"), "{}", err);
    assert!(err.contains("Queued as one proposal,"), "{}", err);
    assert_eq!(files(&space), before, "nothing in the space changed");
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "one proposal");
    let p = &ps[0];
    assert_eq!(p["kind"], "import");
    assert_eq!(p["summary"], "Import from notes: 1 description · 1 word");
    assert!(p["reason"].as_str().unwrap().starts_with("Imported from notes ("), "{}", p["reason"]);
    let f = proposed(p);
    assert_eq!(f.keys().map(|k| k.as_str()).collect::<Vec<_>>(), vec!["glossary.yaml", "types/project.yaml"]);
    assert!(f["types/project.yaml"].contains("A piece of paid work, with a start and an end."));
    assert!(f["glossary.yaml"].contains("term: job"));
    if git_on {
        let id = p["id"].as_str().unwrap();
        assert_eq!(p["branch"], format!("imports/{}", id));
        assert_eq!(git(&space, &["rev-parse", "HEAD"]), head, "main did not move");
        assert_eq!(git(&space, &["status", "--porcelain"]), "", "nothing written into the folder");
    }
}

#[test]
fn import_never_writes_the_space() {
    // every import below runs on a copy of the space and compares its files before and after;
    // this one makes the import as busy as it gets: edits of every kind, private ones too
    let s = Scratch::new("never");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    let before = files(&space);
    edit(&out.join("entities/Project.md"), "Agreed budget", "The budget we agreed");
    edit(&out.join("entities/Retainer.md"), "A monthly fee for being on call.", "A monthly fee.");
    edit(&out.join("entities/Client.md"), "## Links\n\n_None yet._", "## Links\n\n- **paid_by** → [[Account]]");
    for extra in [&[][..], &["--include-private"][..], &["--json"][..], &["--report"][..]] {
        let (ok, _, err) = import(&space, &out, extra);
        assert!(ok, "{:?}: {}", extra, err);
        assert_eq!(files(&space), before, "{:?}", extra);
    }
}

#[test]
fn unedited_notes_propose_nothing() {
    let s = Scratch::new("unedited");
    let (space, out) = sam_and_notes(&s, &[]);
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("read 7 notes in") && err.contains("(7 unchanged)"), "{}", err);
    assert!(err.contains("Nothing to propose: the space already has everything these notes say."), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_field_and_a_link_description_come_back() {
    let s = Scratch::new("field-link");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    edit(&note, "- **status** (enum: open, done)", "- **status** (enum: open, done): Open until the last invoice is paid");
    edit(&note, "(many-to-one): Who pays for it", "(many-to-one): The client who pays for it");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("~ described Project.status"), "{}", err);
    assert!(err.contains("~ described the link Project for_client"), "{}", err);
    let p = &pending(&space)[0];
    assert_eq!(p["summary"], "Import from notes: 2 descriptions");
    let y = &proposed(p)["types/project.yaml"];
    assert!(y.contains("Open until the last invoice is paid") && y.contains("The client who pays for it"), "{}", y);
}

#[test]
fn a_new_link_comes_back_many_to_one_unless_it_says() {
    let s = Scratch::new("new-link");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("entities/Client.md"), "## Links\n\n_None yet._", "## Links\n\n- **pays_into** → [[Account]]\n- **runs** -> [[Project]] (one-to-many): The projects they run");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("+ linked Client pays_into Account"), "{}", err);
    assert!(err.contains("+ linked Client runs Project"), "{}", err);
    let y = &proposed(&pending(&space)[0])["types/client.yaml"];
    let v: serde_yaml::Value = serde_yaml::from_str(y).unwrap();
    assert_eq!(v["relationships"]["pays_into"]["cardinality"].as_str(), Some("many-to-one"));
    assert_eq!(v["relationships"]["runs"]["cardinality"].as_str(), Some("one-to-many"));
    assert_eq!(v["relationships"]["runs"]["description"].as_str(), Some("The projects they run"));
}

#[test]
fn an_old_note_never_undoes_a_newer_edit() {
    let s = Scratch::new("old");
    let (space, out) = sam_and_notes(&s, &[]);
    // the description changes in the space after the note was written
    edit(&space.join("types/project.yaml"), "A piece of work with a start and an end.", "Work for a client, with a start and an end.");
    // the person edits only a field in the old note
    edit(&out.join("entities/Project.md"), ": Agreed budget", ": The budget agreed at the start");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("described Project.budget"), "{}", err);
    assert!(!err.contains("~ described Project\n"), "{}", err);
    let y = &proposed(&pending(&space)[0])["types/project.yaml"];
    assert!(y.contains("Work for a client, with a start and an end."), "the newer description stays: {}", y);
    assert!(!y.contains("A piece of work with a start and an end."), "{}", y);
}

#[test]
fn both_changed_is_skipped_with_a_sentence() {
    let s = Scratch::new("both");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&space.join("types/project.yaml"), "A piece of work with a start and an end.", "Work for a client.");
    edit(&out.join("entities/Project.md"), "A piece of work with a start and an end.", "Paid work.");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("not read: entities/Project.md: the description changed in the note and in the space since the note was written; not read. Run export again, then make the edit again"), "{}", err);
    assert!(proposals(&space).is_empty(), "nothing proposed");
}

#[test]
fn a_second_edit_after_accept_needs_no_export() {
    let s = Scratch::new("second");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    edit(&note, "A piece of work with a start and an end.", "Paid work with a start and an end.");
    assert!(import(&space, &out, &[]).0);
    accept(&space, &pending(&space)[0]);
    edit(&note, ": Agreed budget", ": The agreed budget");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "{}", err);
    assert_eq!(ps[0]["summary"], "Import from notes: 1 description");
    assert!(err.contains("described Project.budget") && !err.contains("~ described Project\n"), "{}", err);
}

#[test]
fn export_refreshes_a_note_once_its_edits_are_in_the_space() {
    let s = Scratch::new("refresh");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    edit(&note, "A piece of work with a start and an end.", "Paid work with a start and an end.");
    let old = fs::read_to_string(&note).unwrap();
    // before it is accepted, the note is kept
    let (_, _, err) = export(&space, &out, &[]);
    assert!(err.contains("kept 1 note you edited"), "{}", err);
    assert!(import(&space, &out, &[]).0);
    accept(&space, &pending(&space)[0]);
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(!err.contains("kept"), "{}", err);
    let new = fs::read_to_string(&note).unwrap();
    assert!(new.contains("Paid work with a start and an end."));
    let hash = |t: &str| t.lines().find(|l| l.starts_with("  hash: ")).unwrap().to_string();
    let base = |t: &str| t.lines().find(|l| l.starts_with("    - description ")).unwrap().to_string();
    assert_ne!(hash(&new), hash(&old));
    assert_ne!(base(&new), base(&old));
    // and the next import has nothing to say
    let (_, _, err) = import(&space, &out, &[]);
    assert!(err.contains("Nothing to propose"), "{}", err);
}

#[test]
fn what_import_ignores() {
    let s = Scratch::new("ignores");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    edit(&note, "- **status** (enum: open, done)\n", "");
    edit(&note, "- **budget**", "- **hours** (number): Hours worked\n- **budget**");
    edit(&note, "→ [[Account]] (many-to-one)", "→ [[Client]] (many-to-one)");
    edit(&note, "# Project", "# Projects");
    edit(&note, "- PER-001 Invoices go to active projects only (block)", "- PER-001 Invoices go to any project");
    edit(&note, "## Actions", "My own paragraph about projects.\n\n## Actions");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("not read: entities/Project.md: other edits in this note were not read (import reads descriptions, new words and new links)"), "{}", err);
    assert_eq!(err.matches("entities/Project.md").count(), 1, "one line for the note: {}", err);
    assert!(err.contains("Nothing to propose"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn read_only_notes_are_not_read() {
    let s = Scratch::new("read-only");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("actions/close_project (action).md"), "Mark a project done", "Mark a project finished");
    edit(&out.join("words/gig (word).md"), "Sam's word for a small project.", "A small job.");
    edit(&out.join("sites/client_portal (site).md"), "Approvals close on Fridays.", "Approvals close on Thursdays.");
    edit(&out.join("sam-consulting (lorefile).md"), "## Delivery", "My index.\n\n## Delivery");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    for (file, kind) in [("actions/close_project (action).md", "action"), ("words/gig (word).md", "word"), ("sites/client_portal (site).md", "site"), ("sam-consulting (lorefile).md", "index")] {
        assert!(err.contains(&format!("not read: {}: {} notes are read-only in this release; its edits were not read", file, kind)), "{}: {}", file, err);
    }
    assert!(proposals(&space).is_empty());
}

#[test]
fn front_matter_is_never_an_instruction() {
    let s = Scratch::new("front");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    // keys of the person's own beside Lorefile's map, and Lorefile's own `area:` changed
    edit(&note, "  area: Delivery\n", "  area: Other\n");
    edit(&note, "\n---\n\n# Project", "\narea: Mine\nprivate: false\nowner: me\n---\n\n# Project");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("(7 unchanged)"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_hand_written_note_is_never_read() {
    let s = Scratch::new("hand");
    let (space, out) = sam_and_notes(&s, &[]);
    write(&out, "mine.md", "# Project\n\nA piece of my own work.\n");
    write(&out, "broken.md", "---\nlorefile: [entity\nname: Project\n---\n\n# Project\n\nChanged!\n");
    write(&out, "nokey.md", "---\nname: Project\nspace: sam-consulting\n---\n\n# Project\n\nChanged!\n");
    // `lorefile:` must be Lorefile's map: a flat `lorefile: entity` is a key of the person's
    write(&out, "flat.md", "---\nlorefile: entity\nname: Project\nspace: sam-consulting\nhash: abc\n---\n\n# Project\n\nChanged!\n");
    let (ok, stdout, err) = import(&space, &out, &["--json"]);
    assert!(ok, "{}", err);
    let j: Json = serde_json::from_str(&stdout).unwrap();
    assert_eq!(j["hand_written"], 4);
    assert_eq!(j["read"], 7);
    assert_eq!(j["changes"].as_array().unwrap().len(), 0);
    assert!(j["landed"]["queued"].is_null());
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_note_for_a_name_the_space_lacks_adds_nothing() {
    let s = Scratch::new("ghost");
    let (space, out) = sam_and_notes(&s, &[]);
    write(&out, "entities/Ghost.md", "---\nlorefile:\n  kind: entity\n  name: Ghost\n  space: sam-consulting\n  hash: abc\n---\n\n# Ghost\n\nA thing that is not there.\n");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("not read: entities/Ghost.md: no entity named Ghost in this view of the space. Notes never add one"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_note_from_another_space_is_skipped() {
    let s = Scratch::new("other");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("entities/Project.md"), "space: sam-consulting", "space: other");
    edit(&out.join("entities/Project.md"), "A piece of work", "A thing");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("not read: entities/Project.md: written from the space other, not this one"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_secret_in_a_description_is_never_kept() {
    let s = Scratch::new("secret");
    let (space, out) = sam_and_notes(&s, &[]);
    let token = "ghp_0123456789abcdefghijABCDEFGHIJ012345";
    edit(&out.join("entities/Project.md"), "A piece of work with a start and an end.", &format!("A piece of work. The key is {}", token));
    edit(&out.join("entities/Project.md"), ": Agreed budget", ": The agreed budget");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("entities/Project.md: the description looks like it holds a secret, which Lorefile never keeps"), "{}", err);
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "the other change still comes back");
    assert!(!serde_json::to_string(&ps[0]).unwrap().contains(token), "the token is in no proposal");
}

#[test]
fn importing_twice_queues_once() {
    let s = Scratch::new("twice-import");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("entities/Project.md"), "A piece of work", "A piece of paid work");
    assert!(import(&space, &out, &[]).0);
    let id = pending(&space)[0]["id"].as_str().unwrap().to_string();
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains(&format!("Already waiting as {}, exactly as these notes say: nothing new was queued.", id)), "{}", err);
    assert_eq!(proposals(&space).len(), 1);
}

#[test]
fn over_100_changes_is_refused_whole() {
    let s = Scratch::new("many");
    let (space, out) = sam_and_notes(&s, &[]);
    let words: String = (0..101).map(|i| format!("- word{}\n", i)).collect();
    edit(&out.join("entities/Project.md"), "- [[gig (word)|gig]]\n", &format!("- [[gig (word)|gig]]\n{}", words));
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(!ok);
    assert!(err.contains("these notes carry 101 changes; one import takes at most 100. Import one sub-folder at a time. Nothing was queued"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn import_needs_a_space_that_exists() {
    let s = Scratch::new("needs-space");
    let (_space, out) = sam_and_notes(&s, &[]);
    let empty = s.join("empty");
    fs::create_dir_all(&empty).unwrap();
    for into in [empty.clone(), s.join("missing")] {
        let (ok, _, err) = import(&into, &out, &[]);
        assert!(!ok);
        assert!(err.contains("is not a space (no ontology.yaml). Notes change a space that exists; they never make one"), "{}", err);
    }
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    assert!(!s.join("missing").exists());
    let (ok, _, err) = import(&s.join("sam-consulting"), &s.join("nowhere"), &[]);
    assert!(!ok);
    assert!(err.contains("is not a folder of notes"), "{}", err);
    // --into is needed
    let (ok, _, err) = lorefile(&["import", "--from-markdown", out.to_str().unwrap()]);
    assert!(!ok);
    assert!(err.contains("--into <folder> says which space the notes belong to"), "{}", err);
}

#[test]
fn an_import_that_would_not_compile_queues_nothing() {
    let s = Scratch::new("compile");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    // Retainer kept under private/: a link to it from a shared file would make that file lean on
    // private/, which the space refuses (E041)
    let text = fs::read_to_string(space.join("types/retainer.yaml")).unwrap().replace("private: true\n", "");
    fs::remove_file(space.join("types/retainer.yaml")).unwrap();
    fs::remove_file(space.join("actions/retain.yaml")).unwrap();
    write(&space, "private/types/retainer.yaml", &text);
    assert!(export(&space, &out, &["--include-private"]).0);
    let before = files(&space);
    edit(&out.join("entities/Client.md"), "## Links\n\n_None yet._", "## Links\n\n- **retained_by** → [[Retainer]]");
    let (ok, _, err) = import(&space, &out, &["--include-private"]);
    assert!(!ok, "{}", err);
    assert!(err.contains("does not compile, so nothing was queued"), "{}", err);
    assert!(proposals(&space).is_empty());
    assert_eq!(files(&space), before);
}

// ---------------------------------------------------------------------------
// Part 2: private definitions (each a negative case)
// ---------------------------------------------------------------------------

#[test]
fn a_public_import_never_changes_a_private_entity() {
    let s = Scratch::new("pub-entity");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    let before = files(&space);
    edit(&out.join("entities/Retainer.md"), "A monthly fee for being on call.", "A monthly fee.");
    let (ok, stdout, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(proposals(&space).is_empty(), "no proposal");
    assert_eq!(files(&space), before);
    assert!(!stdout.contains("Retainer") && !err.contains("monthly"), "{}", err);
}

#[test]
fn a_private_note_reads_like_a_name_that_does_not_exist() {
    let s = Scratch::new("pub-same");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    edit(&out.join("entities/Retainer.md"), "A monthly fee for being on call.", "A monthly fee.");
    let ghost = fs::read_to_string(out.join("entities/Retainer.md")).unwrap().replace("Retainer", "Ghost");
    write(&out, "entities/Ghost.md", &ghost);
    let (ok, stdout, _) = import(&space, &out, &["--json"]);
    assert!(ok);
    let j: Json = serde_json::from_str(&stdout).unwrap();
    let why = |file: &str| j["not_read"].as_array().unwrap().iter().find(|x| x["file"] == file).map(|x| x["why"].as_str().unwrap().to_string()).unwrap_or_else(|| panic!("{}: {}", file, j));
    assert_eq!(why("entities/Retainer.md").replace("Retainer", "X"), why("entities/Ghost.md").replace("Ghost", "X"));
    assert_eq!(why("entities/Ghost.md"), "no entity named Ghost in this view of the space. Notes never add one");
}

#[test]
fn a_public_import_never_changes_a_private_field() {
    let s = Scratch::new("pub-field");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    edit(&out.join("entities/Project.md"), ": What Sam charges a day.", ": What Sam charges for a day.");
    let (ok, stdout, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(proposals(&space).is_empty());
    assert!(err.contains("not read: entities/Project.md: other edits in this note were not read"), "{}", err);
    assert!(!err.contains("day_rate") && !stdout.contains("day_rate"), "{}", err);
}

#[test]
fn a_public_import_never_links_to_or_names_a_private_definition() {
    let s = Scratch::new("pub-link");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &[]).0);
    let note = out.join("entities/Client.md");
    edit(&note, "## Links\n\n_None yet._", "## Links\n\n- **retained_by** → [[Retainer]]");
    edit(&note, "## Also called\n\n_None yet._", "## Also called\n\n- vip");
    let (ok, stdout, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(proposals(&space).is_empty(), "{}", err);
    assert!(err.contains("entities/Client.md: the new link retained_by points at [[Retainer]], which is no entity in this view of the space"), "{}", err);
    assert!(err.contains("entities/Client.md: the new word vip was not read: it names something this view of the space does not have"), "{}", err);
    // only what the caller typed: no private name they did not write
    for name in ["day_rate", "A client who pays on time", "monthly fee", "retain "] {
        assert!(!err.contains(name) && !stdout.contains(name), "{}: {}", name, err);
    }
}

#[test]
fn front_matter_private_false_never_unhides() {
    let s = Scratch::new("pub-front");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    edit(&out.join("entities/Retainer.md"), "private: true", "private: false");
    let (ok, _, err) = import(&space, &out, &["--include-private"]);
    assert!(ok, "{}", err);
    assert!(err.contains("Nothing to propose"), "{}", err);
    assert!(proposals(&space).is_empty());
}

#[test]
fn nothing_under_private_slash_is_ever_proposed() {
    let s = Scratch::new("pub-slash");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    let text = fs::read_to_string(space.join("types/retainer.yaml")).unwrap().replace("private: true\n", "");
    fs::remove_file(space.join("types/retainer.yaml")).unwrap();
    write(&space, "private/types/retainer.yaml", &text);
    assert!(export(&space, &out, &["--include-private"]).0);
    edit(&out.join("entities/Retainer.md"), "A monthly fee for being on call.", "A monthly fee.");
    let (ok, _, err) = import(&space, &out, &["--include-private", "--report"]);
    assert!(ok, "{}", err);
    assert!(err.contains("not read: entities/Retainer.md: Retainer is kept under private/, which never enters a proposal. Edit it on the page or in its YAML"), "{}", err);
    for p in proposals(&space) {
        assert!(!proposed(&p).keys().any(|f| f.starts_with("private/")), "{}", p);
    }
    assert!(proposals(&space).is_empty());
}

#[test]
fn a_private_definition_in_a_shared_file_can_be_edited_with_the_flag() {
    let s = Scratch::new("pub-shared");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    assert!(export(&space, &out, &["--include-private"]).0);
    edit(&out.join("entities/Retainer.md"), "A monthly fee for being on call.", "A monthly fee for being on call, paid ahead.");
    let (ok, _, err) = import(&space, &out, &["--include-private"]);
    assert!(ok, "{}", err);
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "{}", err);
    let y = &proposed(&ps[0])["types/retainer.yaml"];
    assert!(y.contains("paid ahead") && y.contains("private: true"), "{}", y);
}

#[test]
fn a_public_import_s_errors_never_name_a_private_definition() {
    let s = Scratch::new("pub-errors");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam_private(&space);
    // a private link on Project: the public view has no such link
    edit(&space.join("types/project.yaml"), "  billed_to:", "  kept_on: { to: Retainer, cardinality: many-to-one, description: The retainer it is billed to. }\n  billed_to:");
    assert!(export(&space, &out, &[]).0);
    let note = out.join("entities/Project.md");
    // a new link named like the private one, a word that fails to plan, and one named like a private word
    edit(&note, "- **billed_to** → [[Account]] (many-to-one)", "- **billed_to** → [[Account]] (many-to-one)\n- **kept_on** → [[Client]]");
    edit(&note, "- [[gig (word)|gig]]", "- [[gig (word)|gig]]\n- a<b\n- VIP");
    let (ok, stdout, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    assert!(proposals(&space).is_empty(), "{}", err);
    assert!(err.contains("entities/Project.md: the new link kept_on was not read: it names something this view of the space does not have"), "{}", err);
    assert!(err.contains("entities/Project.md: the new word VIP was not read: it names something this view of the space does not have"), "{}", err);
    assert!(err.contains("entities/Project.md: the new word a<b was not read:"), "{}", err);
    let said = format!("{}{}", stdout, err);
    for name in ["Retainer", "retainer it is billed", "day_rate", "pays on time", "vip"] {
        assert!(!said.contains(name), "{}: {}", name, said);
    }
}

// ===========================================================================
// Fixes from the 0.4.2 reviews (reviews-0.4.2/fix-list.md, lane D)
// ===========================================================================

/// Item 1 (ont B1): a heading of the person's own ends the section above it, and nothing under it
/// is read: not at the end of a note, not above "## Fields", not in the middle.
#[test]
fn a_heading_of_the_persons_own_is_never_read() {
    let s = Scratch::new("own-heading");
    let (space, out) = sam_and_notes(&s, &[]);
    // at the end, after "Also called" (Client has no rules and no actions)
    let client = out.join("entities/Client.md");
    assert!(fs::read_to_string(&client).unwrap().trim_end().ends_with("_None yet._"), "Also called is Client's last section");
    let mut text = fs::read_to_string(&client).unwrap();
    text.push_str("\n## My notes\n\n- ask Dana about the autumn range\n- see also the supplier call on Friday\n");
    fs::write(&client, &text).unwrap();
    // above "## Fields", after the description
    edit(&out.join("entities/Account.md"), "Where invoices go.\n", "Where invoices go.\n\n## To do\n\nCheck these with the warehouse team before the audit.\n");
    // in the middle, between two sections, with a field-shaped line under it
    edit(&out.join("entities/Project.md"), "\n## Links", "\n### Mine\n\n- **hours** (number): not a field\n- **for_client** → [[Account]] (one-to-one): not a link\n\n## Links");
    let (ok, stdout, err) = import(&space, &out, &["--report", "--json"]);
    assert!(ok, "{}", err);
    let j: Json = serde_json::from_str(&stdout).unwrap();
    assert_eq!(j["changes"].as_array().unwrap().len(), 0, "{}", j);
    assert!(proposals(&space).is_empty());
    for (file, _) in [("entities/Client.md", 0), ("entities/Account.md", 0), ("entities/Project.md", 0)] {
        let why = j["not_read"].as_array().unwrap().iter().filter(|x| x["file"] == file).map(|x| x["why"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(why, vec!["other edits in this note were not read (import reads descriptions, new words and new links)".to_string()], "{}: {}", file, j);
    }
    for words in ["ask Dana", "supplier call", "warehouse team", "not a field", "not a link"] {
        assert!(!stdout.contains(words), "{}: {}", words, stdout);
    }
    // and export keeps each of them, as written
    let before = fs::read_to_string(&client).unwrap();
    let (_, _, err) = export(&space, &out, &[]);
    assert!(err.contains("kept 3 notes you edited"), "{}", err);
    assert_eq!(fs::read_to_string(&client).unwrap(), before);
}

/// Item 1 (ont B1): the description is the text between the title and the first heading, so an
/// edited description beside a heading of the person's own comes back without it.
#[test]
fn the_description_stops_at_the_first_heading() {
    let s = Scratch::new("desc-heading");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("entities/Account.md"), "Where invoices go.\n", "Where every invoice goes.\n\nThe second paragraph is part of it too.\n\n## To do\n\nCheck these with the warehouse team.\n");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "{}", err);
    let y = &proposed(&ps[0])["types/account.yaml"];
    let v: serde_yaml::Value = serde_yaml::from_str(y).unwrap();
    assert_eq!(v["description"].as_str(), Some("Where every invoice goes.\n\nThe second paragraph is part of it too."), "{}", y);
    assert!(!y.contains("To do") && !y.contains("warehouse"), "{}", y);
}

/// The re-check (R1): a heading of the person's own needn't start with `#`. An underlined heading
/// (`===` or `---` under it), a rule line, and inside a known section any line that isn't one of
/// its bullets (`**My notes**`, `My notes:`) end the section, so the bullets under them are never
/// proposed as words or links.
#[test]
fn a_persons_own_section_ends_a_known_one_whatever_its_shape() {
    let shapes = [
        ("underlined-equals", "\nMy notes\n========\n\n"),
        ("underlined-dashes", "\nMy notes\n--------\n\n"),
        ("rule", "\n---\n\n"),
        ("rule-stars", "\n* * *\n\n"),
        ("bold-label", "\n**My notes**\n\n"),
        ("plain-label", "\nMy notes:\n"),
    ];
    for (tag, head) in shapes {
        let s = Scratch::new(&format!("own-shape-{}", tag));
        let (space, out) = sam_and_notes(&s, &[]);
        // Client's last section is "Also called": a person's bullets after it must stay theirs
        let client = out.join("entities/Client.md");
        let mut text = fs::read_to_string(&client).unwrap();
        assert!(text.trim_end().ends_with("_None yet._"), "Also called is Client's last section");
        text.push_str(head);
        text.push_str("- ask Dana about the autumn range\n- see also the supplier call on Friday\n");
        fs::write(&client, &text).unwrap();
        // and between two sections of Project, with link-shaped bullets under it
        edit(&out.join("entities/Project.md"), "\n## Links", &format!("{}- **for_client** → [[Account]] (one-to-one): not a link\n\n## Links", head));
        let (ok, stdout, err) = import(&space, &out, &["--report", "--json"]);
        assert!(ok, "{}: {}", tag, err);
        let j: Json = serde_json::from_str(&stdout).unwrap();
        assert_eq!(j["changes"].as_array().unwrap().len(), 0, "{}: {}", tag, j);
        assert!(proposals(&space).is_empty(), "{}", tag);
        for words in ["ask Dana", "supplier call", "not a link"] {
            assert!(!stdout.contains(words), "{}: {}: {}", tag, words, stdout);
        }
    }
}

/// The re-check (R1): the description ends at an underlined heading or a rule line too, and a
/// description line that looks like one is written escaped, so it comes back as written.
#[test]
fn the_description_stops_at_an_underline_or_a_rule_and_a_dash_line_survives() {
    let s = Scratch::new("desc-underline");
    let (space, out) = sam_and_notes(&s, &[]);
    edit(&out.join("entities/Account.md"), "Where invoices go.\n", "Where every invoice goes.\n\nTo do\n-----\n\nCheck these with the warehouse team.\n");
    edit(&out.join("entities/Client.md"), "\n## Fields", "\n\n***\n\nMy own aside.\n\n## Fields");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    let ps = pending(&space);
    assert_eq!(ps.len(), 1, "{}", err);
    let y = &proposed(&ps[0])["types/account.yaml"];
    let v: serde_yaml::Value = serde_yaml::from_str(y).unwrap();
    assert_eq!(v["description"].as_str(), Some("Where every invoice goes."), "{}", y);
    assert!(!y.contains("To do") && !y.contains("warehouse"), "{}", y);
    assert!(!proposed(&ps[0]).values().any(|f| f.contains("My own aside")), "{:?}", proposed(&ps[0]));
    // a description that holds a line of dashes: export escapes it, and import reads it back whole
    let s2 = Scratch::new("desc-dashes");
    let (space2, out2) = sam_and_notes(&s2, &[]);
    let yaml = space2.join("types/account.yaml");
    let before = fs::read_to_string(&yaml).unwrap();
    fs::write(&yaml, before.replace("description: Where invoices go.", "description: \"Where invoices go.\\n---\\nAnd ===, too.\"")).unwrap();
    let (ok, _, err) = export(&space2, &out2, &[]);
    assert!(ok, "{}", err);
    let note = fs::read_to_string(out2.join("entities/Account.md")).unwrap();
    assert!(note.contains("\\---"), "{}", note);
    let (ok, stdout, err) = import(&space2, &out2, &["--report", "--json"]);
    assert!(ok, "{}", err);
    let j: Json = serde_json::from_str(&stdout).unwrap();
    assert_eq!(j["changes"].as_array().unwrap().len(), 0, "an unedited note proposes nothing: {}", j);
}

/// #58: the library accepts a notes import whole, as the page's "Accept all" does: on a folder with
/// its own history, one merge commit on `main` from `imports/<id>`, the branch closed, one record;
/// without one, the files written, no commit, and what Take it back needs kept.
#[test]
fn the_library_accepts_a_notes_import_whole() {
    for with_history in [true, false] {
        if with_history && !has_git() {
            continue;
        }
        let s = Scratch::new(if with_history { "lib-import-git" } else { "lib-import" });
        let (space, out) = (s.join("sam-consulting"), s.join("vault"));
        sam(&space);
        if with_history {
            history(&space);
        }
        assert!(export(&space, &out, &[]).0);
        let note = out.join("entities/Project.md");
        edit(&note, "A piece of work with a start and an end.", "A piece of paid work, with a start and an end.");
        edit(&note, "- [[gig (word)|gig]]", "- [[gig (word)|gig]]\n- job");
        let (ok, _, err) = import(&space, &out, &["--by", "Sam"]);
        assert!(ok, "{}", err);
        let first_parent = |space: &Path| git(space, &["rev-list", "--count", "--first-parent", "main"]).parse::<usize>().unwrap_or(0);
        let before = if with_history { first_parent(&space) } else { 0 };
        let lib = lorefile::Space::load(&space).unwrap();
        let waiting = lib.proposals().unwrap();
        assert_eq!(waiting.len(), 1);
        let w = &waiting[0];
        assert!(w.acceptable && w.blocked.is_none(), "an import is accepted here now: {:?}", w.blocked);
        assert_eq!(w.via, "Sam via CLI");
        assert_eq!(w.definitions, Some(2), "{:?}", w.definitions);
        let areas: Vec<(String, usize)> = w.areas.clone().unwrap().into_iter().map(|a| (a.name, a.definitions)).collect();
        assert_eq!(areas, vec![("Delivery".to_string(), 2)]);
        let wanted = proposed(&pending(&space)[0]);
        let done = lib.accept(w, &lorefile::Decider::person("Sam").app("assistant")).unwrap();
        assert_eq!(done.by, "Sam via library (assistant)");
        let mut written = done.files.clone();
        written.sort();
        assert_eq!(written, ["glossary.yaml", "types/project.yaml"]);
        for (f, text) in &wanted {
            assert_eq!(&fs::read_to_string(space.join(f)).unwrap(), text, "{} is what the import proposed", f);
        }
        let record = &proposals(&space)[0];
        assert_eq!((record["status"].as_str(), record["accepted_by"].as_str()), (Some("accepted"), Some("Sam via library (assistant)")), "{}", record);
        let activity = fs::read_to_string(space.join(".lorefile/activity.jsonl")).unwrap();
        assert_eq!(activity.lines().filter(|l| l.contains("Sam accepted")).count(), 1, "one activity line: {}", activity);
        if with_history {
            let id = w.id.as_str();
            assert_eq!(first_parent(&space), before + 1, "one commit on main");
            assert_eq!(git(&space, &["log", "-1", "--format=%P", "main"]).split_whitespace().count(), 2, "a merge commit");
            assert_eq!(done.commit.as_deref(), Some(git(&space, &["rev-parse", "--short", "main"]).as_str()));
            assert_eq!(git(&space, &["branch", "--list", &format!("imports/{}", id)]), "", "the import's branch is closed");
            assert_eq!(git(&space, &["status", "--porcelain"]), "", "the working tree is clean");
            assert_eq!(git(&space, &["log", "-1", "--format=%cn", "main"]), "Sam via library (assistant)");
        } else {
            assert_eq!(done.commit, None);
            assert!(record["snapshot"].is_object(), "the record keeps what Take it back needs: {}", record);
        }
        // nothing waits, the notes now match the space (the export keeps no note as edited), and the
        // next import has nothing to say, as after the page's Accept
        assert!(lib.proposals().unwrap().is_empty());
        let (ok, _, err) = export(&space, &out, &[]);
        assert!(ok, "{}", err);
        assert!(!err.contains("kept"), "the edited note matches the space now: {}", err);
        assert!(fs::read_to_string(&note).unwrap().contains("A piece of paid work, with a start and an end."));
        let (_, _, err) = import(&space, &out, &[]);
        assert!(err.contains("Nothing to propose"), "{}", err);
    }
}

/// Item 2 (ont S1, eng S5): keys a person or a notes app adds to a note's front matter survive an
/// export that writes the note again, and an import ignores them; Lorefile's own keys sit under
/// one `lorefile:` map, so a person's `area:` or `private:` never collides with them.
#[test]
fn keys_a_person_added_survive_an_export_and_import_ignores_them() {
    let s = Scratch::new("kept-keys");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    let theirs = "tags: [logistics, review-q1]\naliases:\n  - Job\n# my comment\narea: Mine\nprivate: false\n";
    edit(&note, "\n---\n\n# Project", &format!("\n{}---\n\n# Project", theirs));
    // nothing proposed for them
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("(7 unchanged)") && err.contains("Nothing to propose"), "{}", err);
    // the space changes, so export writes the note again, with their keys as they were
    edit(&space.join("types/project.yaml"), "A piece of work with a start and an end.", "A piece of paid work with a start and an end.");
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    assert!(err.contains("wrote 1 note into"), "{}", err);
    let after = fs::read_to_string(&note).unwrap();
    assert!(after.contains("A piece of paid work"), "{}", after);
    assert!(after.contains(&format!("\n{}---\n", theirs)), "their keys, byte for byte:\n{}", after);
    assert_eq!(keys(&after), vec!["lorefile", "tags", "aliases", "area", "private"], "{}", after);
    assert!(after.contains("\n  area: Delivery\n"), "Lorefile's own area, in its map: {}", after);
    // and again: nothing to write
    let (_, _, err) = export(&space, &out, &[]);
    assert!(err.contains("wrote 0 notes") && err.contains("(7 unchanged)"), "{}", err);
}

/// Item 3 (ont S2): a note's "Rules" lists what `lorefile rules` lists for the same name, entity or
/// action, for every one in the e-commerce example.
#[test]
fn a_notes_rules_are_what_lorefile_rules_lists() {
    let s = Scratch::new("rules");
    let shop = s.join("shop");
    copy_dir(&root().join("examples/ecommerce"), &shop);
    let out = s.join("vault");
    let (ok, _, err) = export(&shop, &out, &[]);
    assert!(ok, "{}", err);
    let ids_in = |text: &str| -> std::collections::BTreeSet<String> {
        let Some(at) = text.find("\n## Rules\n") else { return Default::default() };
        let rest = &text[at + 10..];
        let section = &rest[..rest.find("\n## ").unwrap_or(rest.len())];
        section.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.split_whitespace().next().unwrap().to_string()).collect()
    };
    let mut checked = 0;
    for (file, text) in files(&out) {
        let kind = if file.starts_with("entities/") { "entity" } else if file.starts_with("actions/") { "action" } else { continue };
        let name = text.lines().find_map(|l| l.strip_prefix("  name: ")).unwrap().to_string();
        let (ok, stdout, err) = lorefile(&["rules", &name, "--json", "--no-examples", "--dir", shop.to_str().unwrap()]);
        assert!(ok, "{}", err);
        let cli: Vec<Json> = serde_json::from_str(&stdout).unwrap();
        let want: std::collections::BTreeSet<String> = cli.iter().map(|c| c["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids_in(&text), want, "{} {}:\n{}", kind, name, text);
        checked += 1;
    }
    assert!(checked >= 17, "every entity and action of the example: {}", checked);
    let order = fs::read_to_string(out.join("entities/Order.md")).unwrap();
    assert!(order.contains("(block, on the link discounted_by)"), "where a rule sits is said:\n{}", order);
    assert!(order.contains("_And ") && order.contains(" on the actions that take it: "), "{}", order);
    // the reader skips the count line, so the unedited notes propose nothing
    let (ok, _, err) = import(&shop, &out, &[]);
    assert!(ok && err.contains("Nothing to propose: the space already has everything these notes say."), "{}", err);
}

/// Item 4 (sec S5): a name with a line break and `---` in it is escaped in the front matter, so its
/// note reads back as its own and a second export writes nothing more.
#[test]
fn a_name_with_a_line_break_keeps_its_one_note() {
    let s = Scratch::new("newline");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    let g = fs::read_to_string(space.join("glossary.yaml")).unwrap() + "  - term: \"split\\n---\\nlorefile: entity\"\n    means: Project\n";
    fs::write(space.join("glossary.yaml"), g).unwrap();
    let (ok, _, err) = export(&space, &out, &[]);
    assert!(ok, "{}", err);
    let notes: Vec<String> = files(&out).into_keys().filter(|k| k.starts_with("words/split")).collect();
    assert_eq!(notes.len(), 1, "{:?}", notes);
    let text = fs::read_to_string(out.join(&notes[0])).unwrap();
    assert!(text.contains("  name: \"split\\n---\\nlorefile: entity\"\n"), "{}", text);
    assert_eq!(text.matches("\n---\n").count(), 1, "the front matter closes once:\n{}", text);
    for _ in 0..2 {
        let (ok, _, err) = export(&space, &out, &[]);
        assert!(ok, "{}", err);
        assert!(err.contains("wrote 0 notes"), "{}", err);
    }
    assert_eq!(files(&out).into_keys().filter(|k| k.starts_with("words/split")).count(), 1);
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok && err.contains("Nothing to propose"), "{}", err);
}

/// Item 5 (sec S6): the proposal, and the commit on its branch, name the notes folder by its own
/// name, never by its full path.
#[test]
fn the_proposal_names_the_notes_folder_and_not_its_path() {
    let s = Scratch::new("folder-name");
    let (space, out) = (s.join("sam"), s.join("vault"));
    sam(&space);
    let git_on = has_git();
    if git_on {
        history(&space);
    }
    assert!(export(&space, &out, &[]).0);
    edit(&out.join("entities/Project.md"), "A piece of work", "A piece of paid work");
    let (ok, _, err) = import(&space, &out, &[]);
    assert!(ok, "{}", err);
    let p = &pending(&space)[0];
    let reason = p["reason"].as_str().unwrap();
    assert!(reason.starts_with("Imported from notes (vault): described Project"), "{}", reason);
    let parent = s.0.to_string_lossy().to_string();
    let canon = s.0.canonicalize().unwrap().to_string_lossy().to_string();
    let record = fs::read_to_string(space.join(format!(".lorefile/proposals/{}.json", p["id"].as_str().unwrap()))).unwrap();
    assert!(!record.contains(&parent) && !record.contains(&canon), "{}", record);
    if git_on {
        let log = git(&space, &["log", "--all", "--format=%B"]);
        assert!(log.contains("Imported from notes (vault)"), "{}", log);
        assert!(!log.contains(&parent) && !log.contains(&canon), "{}", log);
    }
}

/// Item 6 (sec S7): punctuation stuck to a token never hides it from the secret check.
#[test]
fn punctuation_next_to_a_token_never_hides_it() {
    let s = Scratch::new("punct");
    let (space, out) = sam_and_notes(&s, &[]);
    // made at run time, so no token-shaped text sits in the repository
    let stripe = format!("sk_{}_{}", "live", "FAKE0123456789abcdefWXYZ");
    let github = format!("ghp_{}", "FAKE0123456789abcdefghijABCDEFGHIJ01");
    let note = out.join("entities/Project.md");
    edit(&note, "A piece of work with a start and an end.", &format!("Use ({}) here.", stripe));
    edit(&note, ": Agreed budget", &format!(": Use \"{}\", here.", github));
    edit(&note, "(many-to-one): Who pays for it", &format!("(many-to-one): key:{}", stripe));
    let (ok, stdout, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    for what in ["the description", "the description of budget", "the description of the link for_client"] {
        assert!(err.contains(&format!("entities/Project.md: {} looks like it holds a secret, which Lorefile never keeps", what)), "{}: {}", what, err);
    }
    assert!(proposals(&space).is_empty());
    for t in [&stripe, &github] {
        assert!(!stdout.contains(t.as_str()) && !err.contains(t.as_str()));
    }
}

/// Item 7 (eng S6): an emptied description says import never removes one, never an op's words.
#[test]
fn an_emptied_description_says_import_never_removes_one() {
    let s = Scratch::new("emptied");
    let (space, out) = sam_and_notes(&s, &[]);
    let note = out.join("entities/Project.md");
    edit(&note, "\nA piece of work with a start and an end.\n", "\n");
    edit(&note, " (number, USD): Agreed budget", " (number, USD)");
    edit(&note, "(many-to-one): Who pays for it", "(many-to-one)");
    let (ok, _, err) = import(&space, &out, &["--report"]);
    assert!(ok, "{}", err);
    for what in ["the description", "the description of budget", "the description of the link for_client"] {
        assert!(err.contains(&format!("entities/Project.md: {} was not read: import never removes a description. Change it on the page or in its YAML", what)), "{}: {}", what, err);
    }
    assert!(!err.contains("needs `text`") && !err.contains("set_type_description"), "{}", err);
    assert!(proposals(&space).is_empty());
}
