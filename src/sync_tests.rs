//! Sync (#66): two copies sharing one bare repository in a folder (no outside host), each test
//! run under the history this build has, and under both backends where it has both.

use super::*;
use crate::{Change, Decider, Space};
use serde_json::json;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-sync-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    edit::canon(&d)
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap_or_default()
}

const INVOICE: &str = "entity: Invoice\ndescription: A bill sent to a client.\nproperties:\n  invoice_id: { type: string, key: true, description: The invoice number. }\n  amount: { type: decimal, description: What the client owes. }\n";
const PROJECT: &str = "entity: Project\ndescription: Work done for one client.\nproperties:\n  project_id: { type: string, key: true, description: The project code. }\n";

/// A bare repository at `far`, its HEAD on main.
fn bare(far: &Path) {
    #[cfg(feature = "git-builtin")]
    git2::Repository::init_bare(far).unwrap().set_head("refs/heads/main").unwrap();
    #[cfg(not(feature = "git-builtin"))]
    {
        std::fs::create_dir_all(far).unwrap();
        let ok = std::process::Command::new("git").arg("-C").arg(far).args(["init", "-q", "--bare", "-b", "main"]).status().unwrap();
        assert!(ok.success());
    }
}

/// A copy of `far` at `to`, as `git clone` makes one.
fn clone(far: &Path, to: &Path) {
    #[cfg(feature = "git-builtin")]
    git2::Repository::clone(&far.to_string_lossy(), to).unwrap();
    #[cfg(not(feature = "git-builtin"))]
    {
        let ok = std::process::Command::new("git").args(["clone", "-q"]).arg(far).arg(to).status().unwrap();
        assert!(ok.success());
    }
}

/// Sam's laptop (`a`) and home server (`b`), one space shared through a bare repository: the
/// laptop started it and pushed, the server cloned it. `None` with no history on this machine.
struct Pair {
    root: PathBuf,
    far: PathBuf,
    a: PathBuf,
    b: PathBuf,
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn pair(tag: &str) -> Option<Pair> {
    if history::available() != Some(true) {
        return None;
    }
    let root = scratch(tag);
    let far = root.join("far.git");
    bare(&far);
    let a = root.join("a");
    write(&a, "ontology.yaml", "name: shop\nformat: 5\n");
    write(&a, "types/invoice.yaml", INVOICE);
    write(&a, "types/project.yaml", PROJECT);
    write(&a, "sources/billing.yaml", "connection: billing\nkind: api\ndescription: The billing tool.\n");
    assert_eq!(edit::init_space(&a, &a, "person via CLI"), "on");
    edit::git_set_remote(&a, &a, &far.to_string_lossy()).unwrap();
    edit::git_push_with(&a, edit::NetAsk::default()).unwrap();
    let b = root.join("b");
    clone(&far, &b);
    let (a, b) = (edit::canon(&a), edit::canon(&b));
    Some(Pair { root, far, a, b })
}

/// An agent proposes `op` on the copy at `dir`: it waits on its own branch, as one over MCP does.
fn proposed(dir: &Path, op: Json) -> String {
    let space = Space::load(dir).unwrap();
    let id = space.propose(&Change::ops([op]), &crate::Note::new("the client said so").from_agent("shop-assistant")).unwrap().id;
    let mut p = proposals::get(dir, &id).unwrap();
    assert!(proposals::open_branch(dir, dir, &mut p).is_some());
    id
}

/// An agent proposes `op` on the copy at `dir` and `person` accepts it there, which merges its
/// branch: the proposal's id.
fn accepted(dir: &Path, op: Json, person: &str) -> String {
    accept(dir, &proposed(dir, op), person)
}

/// `person` accepts the proposal that waits on the copy at `dir`.
fn accept(dir: &Path, id: &str, person: &str) -> String {
    let space = Space::load(dir).unwrap();
    let w = space.proposals().unwrap().into_iter().find(|w| w.id == id).expect("the proposal waits");
    let done = space.accept(&w, &Decider::person(person)).unwrap();
    assert!(done.written && done.commit.is_some(), "{:?}", done);
    done.id
}

fn push(dir: &Path) {
    edit::git_push_with(dir, edit::NetAsk::default()).unwrap();
}

fn sync(dir: &Path) -> Done {
    run(dir, dir, &Ask::default()).unwrap()
}

fn sync_keeping(dir: &Path, keep: &[(&str, Keep)]) -> Result<Done, String> {
    let keep: Vec<(String, Keep)> = keep.iter().map(|(i, k)| (i.to_string(), *k)).collect();
    run(dir, dir, &Ask { keep: &keep, seen: Some(&seen(dir, dir)), ..Default::default() })
}

/// What a person who looks now is shown: the two copies' commits.
fn seen(dir: &Path, spaces_root: &Path) -> String {
    run(dir, spaces_root, &Ask { status: true, ..Default::default() }).map(|d| d.seen).unwrap_or_default().unwrap_or_else(|| {
        let h = history::current();
        let repo = edit::own_repo(dir, spaces_root).unwrap();
        format!("{}..{}", h.tip(&repo, "refs/remotes/origin/main").unwrap().unwrap_or_default(), head(&repo))
    })
}

/// The computer goes off when the next sync on this thread gets there.
fn off_at(moment: &'static str) {
    AT.with(|a| *a.borrow_mut() = Some((moment, Box::new(|| true))));
}

fn head(dir: &Path) -> String {
    history::current().resolve(dir, "HEAD", How::Plain).unwrap()
}

fn log(dir: &Path, n: usize) -> Vec<Entry> {
    history::current().log(dir, &LogAsk { rev: "HEAD", limit: Some(n), ..Default::default() }, How::Plain).unwrap()
}

fn backups(dir: &Path) -> Vec<history::RefRow> {
    history::current().refs(dir, &[BACKUP_REFS.to_string()]).unwrap()
}

fn describe(entity: &str, text: &str) -> Json {
    json!({ "op": "set_type_description", "type": entity, "text": text })
}

/// The backends this build can run history under, each once.
fn backends() -> Vec<history::Backend> {
    let mut out = vec![history::Backend::Shell];
    #[cfg(feature = "git-builtin")]
    out.push(history::Backend::Builtin);
    // the git program only where there is one
    out.retain(|b| *b != history::Backend::Shell || history::shell::git_present() == Some(true));
    out
}

/// The spec's first test: the laptop accepts one proposal, the server another on a different item;
/// sync on the laptop replays its own on top of the server's and pushes, sync on the server then
/// fast-forwards. Both trees end equal, history is one line with the authors kept, each replayed
/// commit names the commit it came from, and the old state is kept.
#[test]
fn two_copies_that_both_accepted_a_proposal_line_up_by_replay() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("replay-{:?}", backend)) else { return };
        let id = accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "What Sam calls a monthly project." }), "Sam");
        let old = head(&p.a);
        let old_entry = log(&p.a, 1).remove(0);
        assert!(old_entry.parents.len() == 2 && old_entry.body.contains(&format!("Merged proposals/{}", id)), "Accept merged the proposal's branch: {:?}", old_entry);
        accepted(&p.b, describe("Invoice", "A bill sent to a client after each milestone."), "Kim");
        push(&p.b);
        // what a sync would do, said before anything is written
        let st = run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
        assert_eq!((st.to_send, st.to_get, st.conflicts.len()), (1, 1, 0), "{:?}", st);
        assert_eq!(head(&p.a), old, "--status writes nothing");
        let done = sync(&p.a);
        assert!(done.pushed && done.written, "{:?}", done);
        assert_eq!(done.replayed.len(), 1, "{:?}", done);
        assert_eq!(done.got.len(), 1, "{:?}", done);
        assert!(done.said.starts_with("Got 1 change from") && done.said.contains("Replayed 1 of yours") && done.said.contains("Pushed"), "{}", done.said);
        // the laptop has both: the server's description and its own word, on one line of history
        assert!(read(&p.a, "types/invoice.yaml").contains("after each milestone"), "{}", read(&p.a, "types/invoice.yaml"));
        assert!(read(&p.a, "glossary.yaml").contains("retainer"));
        let top = log(&p.a, 1).remove(0);
        assert_eq!(top.parents.len(), 1, "a replay is a plain commit, never a merge");
        assert_eq!(top.author, old_entry.author, "the original author is kept");
        assert_eq!(top.at, old_entry.at, "and the original date");
        assert_eq!(top.subject, old_entry.subject);
        assert!(top.body.contains(&format!("{}: {}", TRAILER, old)), "{}", top.body);
        assert!(!top.body.contains("Merged proposals/"), "{}", top.body);
        assert_eq!(backups(&p.a).len(), 1, "the state before is kept");
        assert_eq!(backups(&p.a)[0].id, old);
        // the record names the commit that holds it now
        let rec = proposals::get(&p.a, &id).unwrap();
        assert!(rec.commit.as_deref().is_some_and(|c| top.id.starts_with(c)), "{:?} vs {}", rec.commit, top.id);
        // the folder is clean: everything written is committed
        assert!(history::current().status(&p.a, &p.a).unwrap_or_default().is_empty());
        // the server fast-forwards to the same files
        let back = sync(&p.b);
        assert!(back.said.starts_with("Got 1 change"), "{}", back.said);
        assert_eq!(head(&p.a), head(&p.b));
        for f in ["glossary.yaml", "types/invoice.yaml", "types/project.yaml", "trust.yaml"] {
            assert_eq!(read(&p.a, f), read(&p.b, f), "{}", f);
        }
        // nothing under .lorefile/ ever reached the shared copy
        let far_files = history::current().tree_blobs(&p.far, "main", std::time::Instant::now() + std::time::Duration::from_secs(60)).unwrap_or_default();
        assert!(!far_files.is_empty() && !far_files.iter().any(|(_, f)| f.contains(".lorefile")), "{:?}", far_files);
        // and again: nothing to do
        assert!(sync(&p.a).said.starts_with("Nothing to sync"));
    }
}

/// Both copies described Invoice differently: `--status` names the conflict and writes nothing; a
/// sync with no answer stops, keeps the conflict in `.lorefile/sync/`, and writes nothing; Keep
/// theirs leaves this copy's change out (its record says so) and pushes.
#[test]
fn the_same_item_changed_on_both_copies_waits_for_a_person_and_keep_theirs_leaves_ours_out() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("theirs-{:?}", backend)) else { return };
        let id = accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let old = head(&p.a);
        let st = run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
        assert_eq!(st.conflicts.len(), 1, "{:?}", st);
        let c = &st.conflicts[0];
        assert_eq!(c.item, "entity Invoice");
        assert!(c.ours.says.contains("once per project") && c.theirs.says.contains("milestone") && !c.both, "{:?}", c);
        assert!(c.ours.by.contains("Sam") && c.theirs.by.contains("Kim"), "{:?}", c);
        assert!(st.said.contains("1 to send, 1 to get, 1 conflict"), "{}", st.said);
        // no answer: nothing written, the conflict kept for the page and the person
        let stop = sync(&p.a);
        assert_eq!(stop.conflicts.len(), 1);
        assert!(!stop.written && !stop.pushed && stop.said.contains("Nothing was written"), "{:?}", stop);
        assert_eq!(head(&p.a), old);
        assert!(backups(&p.a).is_empty());
        let kept: Vec<_> = std::fs::read_dir(p.a.join(".lorefile/sync")).unwrap().collect();
        assert_eq!(kept.len(), 1);
        assert!(conflict_text(c, Shell::Unix).contains("--keep ours | --keep theirs") && !conflict_text(c, Shell::Unix).contains("both"));
        // Keep both is for a decided fact only
        assert!(sync_keeping(&p.a, &[("entity Invoice", Keep::Both)]).unwrap_err().contains("decided fact"));
        let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap();
        assert!(done.pushed && done.left_out.len() == 1 && done.replayed.is_empty(), "{:?}", done);
        assert!(read(&p.a, "types/invoice.yaml").contains("after each milestone"));
        let rec = proposals::get(&p.a, &id).unwrap();
        assert_eq!((rec.commit.as_deref(), rec.replaced_by.as_deref()), (None, Some("sync")));
        assert_eq!(head(&p.a), history::current().resolve(&p.far, "main", How::Plain).unwrap());
    }
}

/// Keep ours: this copy's description wins, replayed over the other copy's, whose change stays in
/// history; the other copy then fast-forwards to it.
#[test]
fn keep_ours_replays_this_copys_change_over_the_other_copys() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("ours-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let theirs_tip = head(&p.b);
        let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Ours)]).unwrap();
        assert!(done.pushed && done.replayed.len() == 1, "{:?}", done);
        assert!(read(&p.a, "types/invoice.yaml").contains("once per project per month"));
        assert!(history::current().is_ancestor(&p.a, &theirs_tip, "HEAD").unwrap(), "the other copy's change stays in history");
        sync(&p.b);
        assert_eq!(read(&p.a, "types/invoice.yaml"), read(&p.b, "types/invoice.yaml"));
    }
}

/// Decision 2: Keep both on a decided fact both copies gave the same id: two entries in the one
/// list, each `status: conflict`, each with its own words and naming both sides' sources.
#[test]
fn keep_both_on_a_decided_fact_keeps_two_decisions_marked_conflict() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("both-{:?}", backend)) else { return };
        let decide = |by: &str, statement: &str, kind: &str, r: &str| json!({ "op": "add_decision", "kind": "entity", "name": "Invoice", "decided": { "id": "D-1", "by": by, "at": "2026-12-01", "statement": statement, "source": { "kind": kind, "ref": r } } });
        accepted(&p.a, decide("Sam", "A bill is sent once per project per month.", "meeting", "m-1"), "Sam");
        accepted(&p.b, decide("Kim", "A bill is sent after each milestone.", "call", "c-1"), "Kim");
        push(&p.b);
        let st = run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
        assert_eq!(st.conflicts.len(), 1, "{:?}", st.conflicts);
        let c = &st.conflicts[0];
        assert_eq!(c.item, "decided entity Invoice D-1");
        assert!(c.both && conflict_text(c, Shell::Unix).contains("--keep both"), "{:?}", c);
        let done = sync_keeping(&p.a, &[("decided entity Invoice D-1", Keep::Both)]).unwrap();
        assert!(done.pushed, "{:?}", done);
        let (ont, report) = edit::check_many(&p.a, &Overrides::new()).unwrap();
        assert!(!report.diags.iter().any(|d| d.level == crate::validate::Level::Error), "{:?}", report.diags);
        let rows: Vec<_> = crate::decisions::all(&ont).into_iter().filter(|r| r.id.as_deref() == Some("D-1")).collect();
        assert_eq!(rows.len(), 2, "{:?}", rows);
        assert!(rows.iter().all(|r| r.status == "conflict" && r.sources.len() == 2), "{:?}", rows);
        assert!(rows.iter().any(|r| r.by == "Sam" && r.statement.contains("once per project") && r.sources[0].kind == "meeting"));
        assert!(rows.iter().any(|r| r.by == "Kim" && r.statement.contains("milestone") && r.sources[0].kind == "call"));
        // W139 says only what is true of it: one id on two decisions, never a conflict naming one side
        let w139: Vec<&str> = report.diags.iter().filter(|d| d.code == "W139").map(|d| d.message.as_str()).collect();
        assert!(w139.iter().all(|m| m.contains("used by two decisions")), "{:?}", w139);
        // the other copy fast-forwards to the same two
        sync(&p.b);
        assert_eq!(read(&p.a, "types/invoice.yaml"), read(&p.b, "types/invoice.yaml"));
    }
}

/// Decision 4: a change with no ops (a text editor's edit, and a file that is not YAML) is carried
/// as it was when the other copy didn't touch the same item, with its own author.
#[test]
fn a_text_editors_change_is_carried_when_it_touches_nothing_the_other_copy_changed() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("carry-{:?}", backend)) else { return };
        write(&p.a, "types/project.yaml", &PROJECT.replace("Work done for one client.", "Work done for one client, billed monthly."));
        write(&p.a, "README.md", "Sam's shop.\n");
        edit::commit_files(&p.a, &["types/project.yaml".into(), "README.md".into()], "Words for Project, and a README", "Sam via editor").unwrap().unwrap();
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.pushed && done.carried.len() == 1 && done.replayed.is_empty() && done.conflicts.is_empty(), "{:?}", done);
        assert!(read(&p.a, "types/project.yaml").contains("billed monthly"));
        assert!(read(&p.a, "types/invoice.yaml").contains("after each milestone"));
        assert_eq!(read(&p.a, "README.md"), "Sam's shop.\n");
        let top = log(&p.a, 1).remove(0);
        assert_eq!(top.author, "Sam via editor");
        assert!(top.body.contains(TRAILER), "{}", top.body);
        assert!(history::current().status(&p.a, &p.a).unwrap_or_default().is_empty());
    }
}

/// The same edit by hand on an item the other copy changed is a conflict for a person; Keep ours
/// lays this copy's text on.
#[test]
fn a_text_editors_change_to_an_item_the_other_copy_changed_is_a_conflict() {
    let Some(p) = pair("carry-clash") else { return };
    write(&p.a, "types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill, sent by hand."));
    edit::commit_files(&p.a, &["types/invoice.yaml".into()], "Words for Invoice", "Sam via editor").unwrap().unwrap();
    accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
    push(&p.b);
    let stop = sync(&p.a);
    assert_eq!(stop.conflicts.iter().map(|c| c.item.as_str()).collect::<Vec<_>>(), ["entity Invoice"], "{:?}", stop);
    let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Ours)]).unwrap();
    assert!(done.pushed && done.carried.len() == 1, "{:?}", done);
    assert!(read(&p.a, "types/invoice.yaml").contains("A bill, sent by hand."));
}

/// A replay the space can't take (the other copy removed the entity this copy's link points to) is
/// refused by the gate: sync stops with the sentence, and the folder, the branch and the records are
/// as they were; the state before stays kept.
#[test]
fn a_replay_the_gate_refuses_puts_everything_back() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("refused-{:?}", backend)) else { return };
        let id = accepted(&p.a, json!({ "op": "add_relationship", "type": "Invoice", "name": "project", "to": "Project", "cardinality": "many-to-one", "description": "The project it bills." }), "Sam");
        let old = head(&p.a);
        let before: Vec<String> = ["types/invoice.yaml", "types/project.yaml", "trust.yaml"].iter().map(|f| read(&p.a, f)).collect();
        std::fs::remove_file(p.b.join("types/project.yaml")).unwrap();
        edit::commit_files(&p.b, &["types/project.yaml".into()], "Drop Project", "Kim via editor").unwrap().unwrap();
        push(&p.b);
        let stop = run(&p.a, &p.a, &Ask::default()).unwrap();
        assert!(stop.said.contains("could not be made again") && stop.said.contains("Nothing changed here") && !stop.written && !stop.pushed, "{:?}", stop);
        assert_eq!(head(&p.a), old);
        let after: Vec<String> = ["types/invoice.yaml", "types/project.yaml", "trust.yaml"].iter().map(|f| read(&p.a, f)).collect();
        assert_eq!(before, after);
        assert!(history::current().status(&p.a, &p.a).unwrap_or_default().is_empty(), "{:?}", history::current().status(&p.a, &p.a));
        assert_eq!(backups(&p.a).len(), 1, "the state before stays kept");
        assert!(proposals::get(&p.a, &id).unwrap().commit.is_some_and(|c| old.starts_with(&c)));
        assert_ne!(history::current().resolve(&p.far, "main", How::Plain).unwrap(), old, "nothing was pushed");
        // and there is a way on: leave that change out
        let c = &stop.conflicts[0];
        assert!(c.item == format!("change {}", &old[..10]) && !c.can_keep_ours && !conflict_text(c, Shell::Unix).contains("--keep ours"), "{:?}", c);
        let done = sync_keeping(&p.a, &[(&c.item, Keep::Theirs)]).unwrap();
        assert!(done.pushed && done.left_out.len() == 1, "{:?}", done);
        assert_eq!(proposals::get(&p.a, &id).unwrap().replaced_by.as_deref(), Some("sync"));
    }
}

/// The branch moved between the look and the write (a save landed): the branch is never moved
/// over it, and nothing is written.
#[test]
fn a_branch_that_moved_during_sync_is_never_moved_over() {
    let Some(p) = pair("moved") else { return };
    accepted(&p.a, describe("Project", "Work for one client."), "Sam");
    accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
    push(&p.b);
    run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
    let h = history::current();
    let (was, theirs) = (head(&p.a), h.tip(&p.a, "refs/remotes/origin/main").unwrap().unwrap());
    let spaces = spaces_in(&p.a, &p.a).unwrap();
    let d = classify(&p.a, &spaces, &was, &theirs).unwrap();
    // a save lands
    write(&p.a, "README.md", "landed meanwhile\n");
    edit::commit_files(&p.a, &["README.md".into()], "A save", "Sam via page").unwrap().unwrap();
    let moved = head(&p.a);
    let err = rebase(&p.a, &p.a, &spaces, "far", d, &Ask::default(), Done::default()).unwrap_err();
    assert!(err.contains("changed while sync was looking"), "{}", err);
    assert_eq!(head(&p.a), moved);
    assert!(backups(&p.a).is_empty());
}

/// Sync moves only what is in history: a file changed and not committed stops it first.
#[test]
fn uncommitted_changes_stop_a_sync_before_it_asks_anything() {
    let Some(p) = pair("dirty") else { return };
    write(&p.a, "types/project.yaml", &PROJECT.replace("one client", "two clients"));
    let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
    assert!(err.contains("not in history yet") && err.contains("types/project.yaml"), "{}", err);
}

/// One side ahead: sync is Push or Pull; `--forget` drops the backups.
#[test]
fn one_side_ahead_is_a_push_or_a_pull_and_forget_drops_the_backups() {
    let Some(p) = pair("ahead") else { return };
    accepted(&p.a, describe("Invoice", "A bill."), "Sam");
    let sent = sync(&p.a);
    assert!(sent.pushed && sent.said.starts_with("Sent 1 change"), "{:?}", sent);
    let got = sync(&p.b);
    assert!(got.written && got.said.starts_with("Got 1 change"), "{:?}", got);
    assert_eq!(read(&p.b, "types/invoice.yaml"), read(&p.a, "types/invoice.yaml"));
    // a backup over 30 days old goes by itself; a newer one stays until --forget
    let h = history::current();
    h.update_ref(&p.a, &format!("{}/20200101-000000-abc", BACKUP_REFS), &head(&p.a), None, "test").unwrap();
    let fresh = format!("{}/{}-def", BACKUP_REFS, chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    h.update_ref(&p.a, &fresh, &head(&p.a), None, "test").unwrap();
    forget_old(&p.a);
    assert_eq!(backups(&p.a).iter().map(|r| r.name.clone()).collect::<Vec<_>>(), [fresh]);
    assert_eq!(forget(&p.a, &p.a).unwrap(), "Dropped 1 sync backup.");
    assert!(backups(&p.a).is_empty());
    assert_eq!(forget(&p.a, &p.a).unwrap(), "No sync backups to drop.");
}

/// A path from the other copy sync never writes, and words a person types for a side.
#[test]
fn paths_sync_never_writes_and_the_words_for_a_side() {
    for bad in [
        "", "/etc/passwd", "../x", "a/../b", "a//b", "C:/x", "..\\x", ".git/hooks/post-checkout", "x/.GIT/config", ".git./x", ".git /x", "GIT~1/config", ".lorefile/proposals/p.json", "shop/.lorefile/x", ".LOREFILE/tokens.json",
        ".Lorefile/x", ".lorefile./x", ".lorefile::$INDEX_ALLOCATION/x", "shop\\.lorefile\\x", "LOREFI~1/auth.toml", "lorefi~2/x", "LOREF~10/x", "LO1A2B~1/x", ".lore\u{200c}file/x", ".g\u{feff}it/config", ".lorefile",
    ] {
        assert!(history::is_own_path(bad), "{:?}", bad);
    }
    for good in ["types/invoice.yaml", "README.md", "shop/types/x.yaml", ".gitignore", ".gitattributes", "lorefile/x.yaml", "types/.lorefile.yaml", "docs/a:b.md", "notes~1.md", "longer~1/x", "types/lorem~ipsum.yaml", ".github/x.yml"] {
        assert!(!history::is_own_path(good), "{:?}", good);
    }
    assert_eq!(Keep::parse("Ours"), Ok(Keep::Ours));
    assert_eq!(Keep::parse("server"), Ok(Keep::Theirs));
    assert_eq!(Keep::parse("both"), Ok(Keep::Both));
    assert!(Keep::parse("mine-ish").is_err());
    // a debug print of what a sync is told never shows the token
    assert!(!format!("{:?}", Ask { token: Some("tok-sync-1"), ..Default::default() }).contains("tok-sync-1"));
}

/// Never a force push (#66): sync pushes through Push alone, and neither backend's push forces.
#[test]
fn sync_never_force_pushes() {
    let here = include_str!("sync.rs");
    assert!(!here.contains("--force") && !here.contains("force_push"));
    let shell = include_str!("history/shell.rs");
    let push = &shell[shell.find("    fn push(&self").unwrap()..];
    let push = &push[..push.find("\n    fn ").unwrap_or(push.len())];
    assert!(!push.contains("--force") && !push.contains("\"+"), "{}", push);
    #[cfg(feature = "git-builtin")]
    {
        let builtin = include_str!("history/builtin.rs");
        let push = &builtin[builtin.find("    fn push(&self").unwrap()..];
        let push = &push[..push.find("\n    fn ").unwrap_or(push.len())];
        assert!(push.contains("format!(\"refs/heads/{0}:refs/heads/{0}\"") && !push.contains("\"+refs"), "{}", push);
    }
}

/// The library's `Space::sync` (#66), on the same two copies: a conflict named with nothing
/// written, then an answer, then the copies line up.
#[cfg(feature = "git-builtin")]
#[test]
fn the_librarys_sync_names_a_conflict_then_takes_an_answer() {
    let Some(p) = pair("library") else { return };
    accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
    accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
    push(&p.b);
    let space = Space::load(&p.a).unwrap();
    let st = space.sync(&crate::SyncOptions::new().status()).unwrap();
    assert_eq!((st.to_send, st.to_get, st.conflicts.len(), st.written), (1, 1, 1, false), "{:?}", st);
    assert_eq!(st.conflicts[0].item, "entity Invoice");
    assert!(!st.conflicts[0].can_keep_both);
    let stopped = space.sync(&crate::SyncOptions::new()).unwrap();
    assert!(!stopped.written && stopped.conflicts.len() == 1, "{:?}", stopped);
    let done = space.sync(&crate::SyncOptions::new().keep(&stopped.conflicts[0], crate::SyncKeep::Ours)).unwrap();
    assert!(done.written && done.pushed && done.replayed.len() == 1 && done.backup.is_some(), "{:?}", done);
    assert!(read(&p.a, "types/invoice.yaml").contains("once per project"));
    // the activity line, as Push and Pull write theirs
    let lines = std::fs::read_to_string(p.a.join(".lorefile/activity.jsonl")).unwrap_or_default();
    assert!(lines.contains("got 1, replayed 1, pushed"), "{}", lines);
    assert!(!lines.contains("Synced") || !lines.lines().filter(|l| l.contains("Synced")).any(|l| l.contains("Invoice")), "counts only: {}", lines);
    // a debug print never shows the token
    assert!(!format!("{:?}", crate::SyncOptions::new().token("tok-lib-1")).contains("tok-lib-1"));
}

/// Watch out 6: a folder of spaces shares one repository; sync runs per repository and names each
/// space in what it asks (`shop: entity Invoice`), carrying another space's change alongside.
#[test]
fn a_folder_of_spaces_syncs_as_one_repository_and_names_each_space() {
    if history::available() != Some(true) {
        return;
    }
    let root = scratch("folder");
    let far = root.join("far.git");
    bare(&far);
    let a = root.join("a");
    write(&a, "README.md", "Sam's spaces.\n");
    history::current().init(&a, &history::Ident::new("Sam", "sam@localhost"), "Start").unwrap();
    for (space, file, text) in [("shop", "types/invoice.yaml", INVOICE), ("brand", "types/project.yaml", PROJECT)] {
        write(&a.join(space), "ontology.yaml", &format!("name: {}\nformat: 5\n", space));
        write(&a.join(space), file, text);
        assert_eq!(edit::init_space(&a.join(space), &a, "person via CLI"), "on");
    }
    let (a, shop_a) = (edit::canon(&a), edit::canon(&a.join("shop")));
    edit::git_set_remote(&shop_a, &a, &far.to_string_lossy()).unwrap();
    edit::git_push_with(&shop_a, edit::NetAsk::default()).unwrap();
    let b = root.join("b");
    clone(&far, &b);
    let shop_b = edit::canon(&b.join("shop"));
    write(&shop_b, "types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill, the server's words."));
    edit::commit_files(&shop_b, &["types/invoice.yaml".into()], "Invoice, the server's words", "Kim via editor").unwrap().unwrap();
    edit::git_push_with(&shop_b, edit::NetAsk::default()).unwrap();
    write(&shop_a, "types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill, the laptop's words."));
    edit::commit_files(&shop_a, &["types/invoice.yaml".into()], "Invoice, the laptop's words", "Sam via editor").unwrap().unwrap();
    let brand_a = edit::canon(&a.join("brand"));
    write(&brand_a, "types/project.yaml", &PROJECT.replace("Work done for one client.", "Work for one brand."));
    edit::commit_files(&brand_a, &["types/project.yaml".into()], "Project, in brand words", "Sam via editor").unwrap().unwrap();
    draft_save(&shop_a, &a, "Sam", "glossary.yaml", "terms:\n  - term: bill\n    means: Invoice\n");
    let st = run(&shop_a, &a, &Ask { status: true, ..Default::default() }).unwrap();
    assert_eq!(st.conflicts.iter().map(|c| c.item.as_str()).collect::<Vec<_>>(), ["shop: entity Invoice"], "{:?}", st);
    let keep = vec![("shop: entity Invoice".to_string(), Keep::Theirs)];
    let done = run(&shop_a, &a, &Ask { keep: &keep, seen: Some(&seen(&shop_a, &a)), ..Default::default() }).unwrap();
    assert!(done.pushed && done.left_out.len() == 1 && done.carried.len() == 1, "{:?}", done);
    assert!(read(&shop_a, "types/invoice.yaml").contains("the server's words"));
    assert!(read(&brand_a, "types/project.yaml").contains("one brand"));
    assert_eq!(done.drafts, ["drafts/shop/sam"]);
    assert_eq!(draft_files(&shop_a, &a, "Sam"), ["glossary.yaml"]);
    let _ = std::fs::remove_dir_all(&root);
}

/// One sync right after another, in the same second: each keeps its own state before, and the
/// second, with a conflict answered, lines up as the first did.
#[test]
fn two_syncs_in_one_second_each_keep_their_own_state() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("twice-{:?}", backend)) else { return };
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        accepted(&p.b, json!({ "op": "add_property", "type": "Invoice", "property": "due_date", "datatype": "date", "description": "When the client must pay." }), "Kim");
        push(&p.b);
        assert!(sync(&p.a).pushed);
        sync(&p.b);
        accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap();
        assert!(done.pushed && done.left_out.len() == 1, "{:?}", done);
        assert_eq!(backups(&p.a).len(), 2);
        assert!(read(&p.a, "glossary.yaml").contains("retainer") && read(&p.a, "types/invoice.yaml").contains("due_date"));
    }
}

/// A commit made by hand in a copy: these files as given, by `who`.
fn by_hand(dir: &Path, files: &[(&str, &str)], message: &str, who: &str) {
    for (rel, text) in files {
        write(dir, rel, text);
    }
    let rels: Vec<String> = files.iter().map(|(r, _)| r.to_string()).collect();
    edit::commit_files(dir, &rels, message, who).unwrap().unwrap();
}

/// The other copy shares a file where this one keeps rows of its own, out of history: sync refuses,
/// and those rows are neither written over nor removed.
#[test]
fn a_persons_own_rows_survive_a_refused_sync() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("rows-{:?}", backend)) else { return };
        accepted(&p.a, describe("Project", "Work for one client."), "Sam");
        write(&p.a, "data/customers.csv", "id\nSam's own rows\n");
        assert!(changed_here(&p.a).unwrap().is_empty(), "data/ is ignored");
        // the server's copy ignores nothing under data/, and shares a file of that name
        by_hand(&p.b, &[(".gitignore", "")], "Share the rows", "Kim via editor");
        by_hand(&p.b, &[("data/customers.csv", "id\nshared rows\n")], "The customers", "Kim via editor");
        push(&p.b);
        let old = head(&p.a);
        let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
        assert!(err.contains("data/customers.csv") && err.contains("Nothing changed here"), "{}", err);
        assert_eq!(read(&p.a, "data/customers.csv"), "id\nSam's own rows\n");
        assert_eq!(head(&p.a), old);
        assert!(changed_here(&p.a).unwrap().is_empty());
        assert!(history::current().refs(&p.a, &[WORKING_REFS.to_string()]).unwrap().is_empty());
        // once the file is out of the way, the same sync goes through
        std::fs::rename(p.a.join("data/customers.csv"), p.root.join("mine.csv")).unwrap();
        assert!(sync(&p.a).pushed);
        assert_eq!(read(&p.a, "data/customers.csv"), "id\nshared rows\n");
    }
}

/// Keep ours decides the item both changed and nothing else: the field the other copy added to the
/// same file stays.
#[test]
fn keep_ours_on_a_hand_edit_keeps_what_the_other_copy_changed_beside_it() {
    let Some(p) = pair("beside") else { return };
    by_hand(&p.a, &[("types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill, in Sam's words."))], "Words for Invoice", "Sam via editor");
    by_hand(&p.b, &[("types/invoice.yaml", &format!("{}  due_date: {{ type: date, description: When it must be paid. }}\n", INVOICE.replace("A bill sent to a client.", "A bill, in Kim's words.")))], "Invoice has a due date", "Kim via editor");
    push(&p.b);
    let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Ours)]).unwrap();
    assert!(done.pushed && done.carried.len() == 1, "{:?}", done);
    let text = read(&p.a, "types/invoice.yaml");
    assert!(text.contains("in Sam's words") && text.contains("due_date"), "{}", text);
}

/// Words added on both copies: different ones line up with no question, though both files are new
/// and both lists grew; the same one is a conflict, and Keep ours works though the word is there
/// already, beside the other copy's other word.
#[test]
fn words_added_on_both_copies_line_up_and_the_same_word_is_asked() {
    let word = |t: &str, d: &str| json!({ "op": "add_term", "term": t, "means": "Project", "description": d });
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("words-{:?}", backend)) else { return };
        by_hand(&p.a, &[("glossary.yaml", "terms:\n  - term: gig\n    means: Project\n")], "Gig", "Sam via editor");
        by_hand(&p.b, &[("glossary.yaml", "terms:\n  - term: job\n    means: Project\n")], "Job", "Kim via editor");
        push(&p.b);
        assert!(sync(&p.a).pushed);
        sync(&p.b);
        let both = read(&p.a, "glossary.yaml");
        assert!(both.contains("gig") && both.contains("job") && both == read(&p.b, "glossary.yaml"), "{}", both);
        accepted(&p.a, word("retainer", "A project billed monthly."), "Sam");
        accepted(&p.b, word("retainer", "A project paid ahead."), "Kim");
        accepted(&p.b, word("sprint", "Two weeks of a project."), "Kim");
        push(&p.b);
        let st = run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
        assert_eq!(st.conflicts.iter().map(|c| c.item.as_str()).collect::<Vec<_>>(), ["word retainer"], "{:?}", st);
        let done = sync_keeping(&p.a, &[("word retainer", Keep::Ours)]).unwrap();
        assert!(done.pushed && done.replayed.len() == 1, "{:?}", done);
        let text = read(&p.a, "glossary.yaml");
        assert!(text.contains("billed monthly") && !text.contains("paid ahead") && text.contains("sprint"), "{}", text);
    }
}

/// A change the review screen has no words for is still an item: both copies changed Project in
/// settings `review::compare` doesn't list.
#[test]
fn a_change_the_review_screen_does_not_list_is_still_asked_about() {
    let Some(p) = pair("unlisted") else { return };
    by_hand(&p.a, &[("types/project.yaml", &format!("{}tags: [billing]\n", PROJECT))], "Tag Project", "Sam via editor");
    by_hand(&p.b, &[("types/project.yaml", &format!("{}extra: {{ team: studio }}\n", PROJECT))], "Project's team", "Kim via editor");
    push(&p.b);
    let st = run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
    assert_eq!(st.conflicts.iter().map(|c| c.item.as_str()).collect::<Vec<_>>(), ["entity Project"], "{:?}", st);
    assert!(st.conflicts[0].ours.says.contains("billing") && st.conflicts[0].theirs.says.contains("studio"), "{:?}", st.conflicts);
}

/// Watch out 4: a fact the other copy already has is not asked about and not written twice.
#[test]
fn the_same_fact_decided_on_both_copies_is_written_once() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("known-{:?}", backend)) else { return };
        let decide = |by: &str| json!({ "op": "add_decision", "kind": "entity", "name": "Invoice", "decided": { "by": by, "at": "2026-12-01", "statement": "A bill is sent after each milestone.", "source": { "kind": "call", "ref": "c-1" } } });
        accepted(&p.a, decide("Sam"), "Sam");
        accepted(&p.b, decide("Kim"), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.conflicts.is_empty() && done.already_there.len() == 1 && done.replayed.is_empty(), "{:?}", done);
        assert_eq!(read(&p.a, "types/invoice.yaml").matches("after each milestone").count(), 1);
        assert_eq!(head(&p.a), head(&p.b));
    }
}

/// The computer stopped after the branch moved and before this copy's changes were made again: the
/// next sync puts the state before back first, so none of them is lost. Anything saved since is
/// never taken back: then sync says where the state before is, and touches nothing.
#[test]
fn a_sync_the_computer_stopped_part_way_is_put_back_by_the_next_one() {
    for (backend, saved_since) in backends().into_iter().flat_map(|b| [(b, false), (b, true)]) {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("stopped-{:?}-{}", backend, saved_since)) else { return };
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
        let h = history::current();
        let (from, onto) = (head(&p.a), h.tip(&p.a, "refs/remotes/origin/main").unwrap().unwrap());
        for (name, at) in [("onto", &onto), ("from", &from)] {
            h.update_ref(&p.a, &format!("{}/{}", WORKING_REFS, name), at, None, "test").unwrap();
        }
        let laid = lay(&p.a, &spaces_in(&p.a, &p.a).unwrap(), &from, &onto, Lay::Bring, &BTreeSet::new()).unwrap();
        h.update_ref(&p.a, "HEAD", &onto, Some(&from), "test").unwrap();
        h.reset_paths(&p.a, &laid);
        assert!(!read(&p.a, "glossary.yaml").contains("retainer"), "as the computer left it");
        if saved_since {
            by_hand(&p.a, &[("README.md", "saved since\n")], "A save", "Sam via page");
            let now = head(&p.a);
            let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
            assert!(err.contains("stopped part way") && err.contains(&from[..12]), "{}", err);
            assert_eq!((head(&p.a), read(&p.a, "README.md")), (now, "saved since\n".to_string()));
            continue;
        }
        let done = sync(&p.a);
        assert!(done.pushed && done.replayed.len() == 1, "{:?}", done);
        assert!(read(&p.a, "glossary.yaml").contains("retainer") && read(&p.a, "types/invoice.yaml").contains("milestone"));
        assert!(h.refs(&p.a, &[WORKING_REFS.to_string()]).unwrap().is_empty());
    }
}

/// A save by someone else that landed while sync worked is never taken back with sync's own.
#[test]
fn putting_back_never_takes_somebody_elses_save() {
    let Some(p) = pair("elses") else { return };
    let tip = head(&p.a);
    by_hand(&p.a, &[("README.md", "landed\n")], "A save", "Kim via page");
    let now = head(&p.a);
    let err = restore(&p.a, &spaces_in(&p.a, &p.a).unwrap(), &tip, &tip, &BTreeSet::new()).unwrap_err();
    assert!(err.contains("it is kept"), "{}", err);
    assert_eq!((head(&p.a), read(&p.a, "README.md")), (now, "landed\n".to_string()));
}

/// Private definitions stay out of the answer unless asked for, and out of the activity line always.
#[test]
fn a_private_name_is_in_no_answer_unless_asked_for() {
    let Some(p) = pair("private") else { return };
    by_hand(&p.a, &[("types/people.yaml", "entity: Therapist\ndescription: Who Sam sees on Thursdays.\nprivate: true\nproperties:\n  therapist_id: { type: string, key: true, description: The number. }\n")], "Add Therapist", "Sam via editor");
    accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
    push(&p.b);
    let done = sync(&p.a);
    assert!(done.carried.len() == 1 && !done.pushed, "Push keeps a private definition here: {:?}", done);
    assert!(!format!("{:?}", done).contains("Therapist"), "{:?}", done);
    assert!(done.line.contains("carried 1") && done.line.contains("not pushed"), "{}", done.line);
    // the person's own page shows it
    by_hand(&p.b, &[("README.md", "x\n")], "Readme", "Kim via editor");
    push(&p.b);
    let shown = run(&p.a, &p.a, &Ask { include_private: true, ..Default::default() }).unwrap();
    assert!(shown.said.contains("Therapist") && !shown.line.contains("Therapist"), "{:?}", shown);
}

/// A merge keeps what only one side changed, entry by entry, and clashes or takes this copy's side
/// only for what both did.
#[test]
fn a_merge_lines_lists_up_by_name() {
    let base = "terms:\n  - term: a\n    means: X\ntags: [one, two]\n";
    let now = "terms:\n  - term: a\n    means: Y\n  - term: b\n    means: X\ntags: [one, two, three]\n";
    let mine = "terms:\n  - term: a\n    means: X\n  - term: c\n    means: X\ntags: [two]\n";
    let v: Yaml = serde_yaml::from_str(&merge_text("glossary.yaml", now, base, mine, false).unwrap()).unwrap();
    let want: Yaml = serde_yaml::from_str("terms:\n  - { term: a, means: Y }\n  - { term: b, means: X }\n  - { term: c, means: X }\ntags: [two, three]\n").unwrap();
    assert_eq!(v, want);
    let clash = mine.replace("means: X\n  - term: c", "means: Z\n  - term: c");
    assert!(merge_text("glossary.yaml", now, base, &clash, false).is_none(), "both changed what `a` means");
    let won = merge_text("glossary.yaml", now, base, &clash, true).unwrap();
    assert!(won.contains("Z") && won.contains("term: b"), "{}", won);
    // line ends stay as the file here has them
    assert!(merge_text("x.yaml", "a: 1\r\nb: 1\r\n", "a: 1\nb: 1\n", "a: 1\nb: 2\n", false).unwrap().contains("b: 2\r\n"));
}

// Open drafts

/// A save on the page by `who`, on their own draft, as the page makes it.
fn draft_save(dir: &Path, spaces_root: &Path, who: &str, rel: &str, text: &str) {
    let repo = crate::branch::Repo::of(dir, spaces_root).unwrap().unwrap();
    let id = crate::branch::draft_id(who);
    let d = crate::branch::draft(&repo, &id).unwrap();
    let over = d.as_ref().map(|d| d.overrides()).unwrap_or_default();
    let (_, before) = edit::check_many(dir, &over).unwrap();
    let by = format!("{} via page", who);
    let out = edit::apply_draft(dir, gate(), &repo, &id, d.as_ref(), &before, &[(rel.to_string(), Some(text.to_string()))], &Note { via: &by, summary: &format!("{} edits {}", who, rel), ..Default::default() }, None);
    assert!(out.written, "{:?} {:?}", out.refused, out.diagnostics);
}

fn draft_of(dir: &Path, spaces_root: &Path, who: &str) -> crate::branch::Draft {
    let repo = crate::branch::Repo::of(dir, spaces_root).unwrap().unwrap();
    crate::branch::draft(&repo, &crate::branch::draft_id(who)).unwrap().unwrap()
}

/// What the page says the draft changes, its grades aside.
fn draft_files(dir: &Path, spaces_root: &Path, who: &str) -> Vec<String> {
    draft_of(dir, spaces_root, who).files.into_iter().map(|(f, _)| f).filter(|f| f != crate::trust::FILE).collect()
}

/// The page's Ask for review, and whether the draft is shown to a reviewer.
fn ask_review(dir: &Path, who: &str) {
    let d = draft_of(dir, dir, who);
    let id = crate::branch::draft_id(who);
    crate::asks::set(dir, &id, Some(crate::asks::Ask { draft: id.clone(), by: format!("{} via page", who), tip: d.tip, at: "2026-12-10T10:00:00Z".into(), ..Default::default() })).unwrap();
    assert!(waits(dir, who));
}

fn waits(dir: &Path, who: &str) -> bool {
    let repo = crate::branch::Repo::of(dir, dir).unwrap().unwrap();
    crate::asks::get(dir, &crate::branch::draft_id(who)).is_some_and(|a| crate::asks::shown(dir, &repo, &a).unwrap().is_some())
}

/// The page's Publish.
fn publish(dir: &Path, who: &str) -> edit::Outcome {
    let repo = crate::branch::Repo::of(dir, dir).unwrap().unwrap();
    let (ont, before) = edit::check_many(dir, &Overrides::new()).unwrap();
    edit::publish_draft(dir, gate(), &repo, &draft_of(dir, dir, who), &before, &format!("{} via page", who), &ont, 0, "")
}

/// Everything a sync could move in a copy: `HEAD`, where each branch is, and every file's bytes.
type State = (String, Vec<(String, String)>, BTreeMap<String, Vec<u8>>);

fn state(dir: &Path) -> State {
    fn walk(top: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(at).unwrap().flatten().filter(|e| ![".git", ".lorefile"].contains(&e.file_name().to_string_lossy().as_ref())) {
            if e.path().is_dir() {
                walk(top, &e.path(), out);
            } else {
                out.insert(e.path().strip_prefix(top).unwrap().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    (head(dir), history::current().refs(dir, &["refs/heads".to_string()]).unwrap().into_iter().map(|r| (r.name, r.id)).collect(), files)
}

fn working(dir: &Path) -> Vec<String> {
    history::current().refs(dir, &[WORKING_REFS.to_string()]).unwrap().into_iter().map(|r| r.name).collect()
}

const SAMS_PROJECT: &str = "entity: Project\ndescription: Work for one client, in Sam's words.\nproperties:\n  project_id: { type: string, key: true, description: The project code. }\n";

/// Sam accepts a description of Invoice, then starts a draft that edits only Project; the server's
/// Invoice is kept. The draft moves along with its own edit alone, its two saves as they were, and
/// publishes; the change left out is in neither `main` nor its history.
#[test]
fn a_draft_begun_on_a_change_left_out_keeps_only_its_own_edits_and_publishes() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        let left_out = head(&p.a);
        draft_save(&p.a, &p.a, "Sam", "types/project.yaml", &PROJECT.replace("one client", "a client"));
        draft_save(&p.a, &p.a, "Sam", "types/project.yaml", SAMS_PROJECT);
        let before = draft_of(&p.a, &p.a, "Sam");
        ask_review(&p.a, "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let done = sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap();
        assert!(done.pushed && done.drafts == ["drafts/sam"] && done.said.contains("drafts/sam"), "{:?}", done);
        assert!(!read(&p.a, "types/project.yaml").contains("Sam's words"), "a draft stays a draft");
        let after = draft_of(&p.a, &p.a, "Sam");
        assert_eq!(draft_files(&p.a, &p.a, "Sam"), ["types/project.yaml"]);
        assert_eq!((after.changes, &after.author, &after.since, &after.last), (2, &before.author, &before.since, &before.last), "its saves are as they were");
        assert_eq!(after.files.iter().find(|(f, _)| f == "types/project.yaml").unwrap().1.as_deref(), Some(SAMS_PROJECT));
        assert!(!after.behind() && working(&p.a).is_empty());
        assert!(waits(&p.a, "Sam"), "it waits for its review as before");
        assert_eq!(backups(&p.a).iter().filter(|r| r.name.ends_with("-drafts/sam") && r.id == before.tip).count(), 1, "the draft as it was is kept too");
        let out = publish(&p.a, "Sam");
        assert!(out.written, "{:?}", out.refused);
        assert_eq!(read(&p.a, "types/project.yaml"), SAMS_PROJECT);
        assert!(read(&p.a, "types/invoice.yaml").contains("after each milestone"));
        assert!(!history::current().is_ancestor(&p.a, &left_out, "HEAD").unwrap(), "what was left out stays out of history");
    }
}

/// With no conflict: the draft's base was replayed, and the draft still holds only its own edit, in
/// the very file the other copy changed too.
#[test]
fn a_draft_begun_on_a_replayed_change_moves_along_in_a_file_both_changed() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-replayed-{:?}", backend)) else { return };
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        draft_save(&p.a, &p.a, "Sam", "types/invoice.yaml", &INVOICE.replace("What the client owes.", "What the client owes with tax."));
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        assert_eq!(sync(&p.a).drafts, ["drafts/sam"]);
        assert_eq!(draft_files(&p.a, &p.a, "Sam"), ["types/invoice.yaml"]);
        assert!(publish(&p.a, "Sam").written);
        let text = read(&p.a, "types/invoice.yaml");
        assert!(text.contains("with tax") && text.contains("after each milestone"), "{}", text);
    }
}

/// A draft begun before the copies parted isn't built on anything sync replaces: its branch is not
/// touched, and it publishes as before.
#[test]
fn a_draft_not_built_on_a_replaced_change_is_left_as_it_is_and_publishes() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-apart-{:?}", backend)) else { return };
        draft_save(&p.a, &p.a, "Sam", "types/project.yaml", SAMS_PROJECT);
        let before = draft_of(&p.a, &p.a, "Sam").tip;
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.pushed && done.drafts.is_empty(), "{:?}", done);
        assert_eq!(draft_of(&p.a, &p.a, "Sam").tip, before);
        let out = publish(&p.a, "Sam");
        assert!(out.written, "{:?}", out.refused);
        assert_eq!(read(&p.a, "types/project.yaml"), SAMS_PROJECT);
        assert!(read(&p.a, "glossary.yaml").contains("retainer"));
    }
}

/// Two people's drafts, one of which clashes with what sync brings in: nothing moves. `main`, both
/// drafts, the files and the shared copy are as they were, and the words name the draft. Once that
/// draft is discarded, the same sync goes through and the other draft moves along.
#[test]
fn one_draft_that_clashes_stops_the_sync_and_nothing_moves() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-clash-{:?}", backend)) else { return };
        let id = accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        draft_save(&p.a, &p.a, "Ana", "types/project.yaml", SAMS_PROJECT);
        draft_save(&p.a, &p.a, "Lee", "types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill, in Lee's words."));
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        let (before, shared, record) = (state(&p.a), history::current().resolve(&p.far, "main", How::Plain).unwrap(), proposals::get(&p.a, &id).unwrap().commit);
        let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
        assert!(err.contains("Lee's draft (drafts/lee)") && err.contains("types/invoice.yaml") && err.contains("Nothing changed here"), "{}", err);
        assert!(!err.contains("Ana"), "{}", err);
        assert_eq!(state(&p.a), before, "main, both drafts and the files are as they were");
        assert!(changed_here(&p.a).unwrap().is_empty() && working(&p.a).is_empty());
        assert_eq!(history::current().resolve(&p.far, "main", How::Plain).unwrap(), shared, "nothing was pushed");
        assert_eq!(proposals::get(&p.a, &id).unwrap().commit, record);
        crate::branch::discard(&crate::branch::Repo::of(&p.a, &p.a).unwrap().unwrap(), &draft_of(&p.a, &p.a, "Lee")).unwrap();
        let done = sync(&p.a);
        assert!(done.pushed && done.drafts == ["drafts/ana"], "{:?}", done);
        assert!(publish(&p.a, "Ana").written);
    }
}

/// A draft whose edits merge but leave the space with an error (it links to what the other copy
/// removed) stops the sync the same way.
#[test]
fn a_draft_that_no_longer_fits_the_space_stops_the_sync() {
    let Some(p) = pair("draft-misfit") else { return };
    accepted(&p.a, describe("Invoice", "A bill."), "Sam");
    draft_save(&p.a, &p.a, "Sam", "types/invoice.yaml", &format!("{}relationships:\n  project: {{ to: Project, cardinality: many-to-one, description: What it bills. }}\n", read(&p.a, "types/invoice.yaml")));
    std::fs::remove_file(p.b.join("types/project.yaml")).unwrap();
    edit::commit_files(&p.b, &["types/project.yaml".into()], "Drop Project", "Kim via editor").unwrap().unwrap();
    push(&p.b);
    let before = state(&p.a);
    let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
    assert!(err.contains("Sam's draft (drafts/sam) no longer fits") && err.contains("Nothing changed here"), "{}", err);
    assert_eq!(state(&p.a), before);
}

/// The computer goes off in the middle: right after the files are laid, or after the drafts moved and
/// before the sync was over. The next sync puts `main`, the files and the drafts back, then does it
/// all. A draft saved on since it was moved is never taken back: then nothing changes, and the words
/// say where the old versions are.
#[test]
fn a_computer_that_goes_off_after_the_drafts_moved_gets_them_back() {
    for (backend, moment, saved_since) in backends().into_iter().flat_map(|b| [(b, "the files laid", false), (b, "the drafts moved", false), (b, "the drafts moved", true)]) {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-off-{:?}-{}-{}", backend, moment.len(), saved_since)) else { return };
        accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        draft_save(&p.a, &p.a, "Sam", "types/project.yaml", SAMS_PROJECT);
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        ask_review(&p.a, "Sam");
        let before = state(&p.a);
        // the answer is for what was shown before the computer went off, which is what is put back
        let (keep, seen) = (vec![("entity Invoice".to_string(), Keep::Theirs)], seen(&p.a, &p.a));
        let answered = || run(&p.a, &p.a, &Ask { keep: &keep, seen: Some(&seen), ..Default::default() });
        off_at(moment);
        assert_eq!(answered().unwrap_err(), OFF);
        let off = state(&p.a);
        assert_ne!(off.0, before.0, "main had moved");
        assert_eq!(off.1.iter().find(|(n, _)| n.ends_with("drafts/sam")) != before.1.iter().find(|(n, _)| n.ends_with("drafts/sam")), moment == "the drafts moved", "{:?}", off.1);
        if saved_since {
            draft_save(&p.a, &p.a, "Sam", "types/project.yaml", &SAMS_PROJECT.replace("words", "later words"));
            let now = state(&p.a);
            let err = answered().unwrap_err();
            assert!(err.contains("stopped part way") && err.contains("changes nothing") && err.contains(BACKUP_REFS), "{}", err);
            assert_eq!(state(&p.a), now, "nothing changes");
            assert!(backups(&p.a).iter().any(|r| before.1.iter().any(|(n, id)| n.ends_with("drafts/sam") && *id == r.id)), "the draft as it was is there");
            continue;
        }
        // what the next sync does first: everything is back, the draft too
        put_back_stopped(&p.a, &spaces_in(&p.a, &p.a).unwrap()).unwrap();
        assert_eq!(state(&p.a), before);
        assert!(waits(&p.a, "Sam") && working(&p.a).is_empty() && changed_here(&p.a).unwrap().is_empty());
        // off once more at the same moment, and then a sync by itself gets there
        off_at(moment);
        assert_eq!(answered().unwrap_err(), OFF);
        let done = answered().unwrap();
        assert!(done.pushed && done.drafts == ["drafts/sam"], "{:?}", done);
        assert_eq!(draft_files(&p.a, &p.a, "Sam"), ["types/project.yaml"]);
        assert!(publish(&p.a, "Sam").written);
    }
}

/// Off after all of it was made and only the push was left: the sync is finished here, drafts too, so
/// the next one has nothing to put back and sends it.
#[test]
fn a_computer_that_goes_off_right_before_the_push_only_has_the_push_left() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("draft-push-{:?}", backend)) else { return };
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "A project billed monthly." }), "Sam");
        draft_save(&p.a, &p.a, "Sam", "types/project.yaml", SAMS_PROJECT);
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        off_at("before the push");
        assert_eq!(run(&p.a, &p.a, &Ask::default()).unwrap_err(), OFF);
        let made = state(&p.a);
        let done = sync(&p.a);
        assert!(done.pushed && done.said.starts_with("Sent 1 change"), "{:?}", done);
        assert_eq!(state(&p.a), made);
        assert_eq!(head(&p.a), history::current().resolve(&p.far, "main", How::Plain).unwrap());
        assert!(publish(&p.a, "Sam").written);
    }
}

/// A proposal that waited through a sync, its branch begun on a replaced change, is still accepted,
/// and brings no text back that was left out (its merge does name the old commits as a parent, as the
/// branch began there).
#[test]
fn a_proposal_that_waited_through_a_sync_is_still_accepted() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("waited-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
        proposed(&p.a, describe("Project", "Work an agent described."));
        accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
        push(&p.b);
        assert!(sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap().pushed);
        let space = Space::load(&p.a).unwrap();
        let w = space.proposals().unwrap().remove(0);
        assert!(space.accept(&w, &Decider::person("Sam")).unwrap().written);
        assert!(read(&p.a, "types/project.yaml").contains("an agent described") && read(&p.a, "types/invoice.yaml").contains("after each milestone"));
        assert!(sync(&p.a).pushed && sync(&p.b).written);
        assert_eq!(read(&p.a, "types/invoice.yaml"), read(&p.b, "types/invoice.yaml"));
    }
}

/// A draft made with git whose one commit is a merge keeps its edit too.
#[test]
fn a_draft_of_one_merge_keeps_its_edit() {
    let Some(p) = pair("draft-merge") else { return };
    let first = head(&p.a);
    accepted(&p.a, describe("Invoice", "A bill sent once per project per month."), "Sam");
    let repo = crate::branch::Repo::of(&p.a, &p.a).unwrap().unwrap();
    let at = head(&p.a);
    let merge = repo.commit(&at, &[&at, &first], &[("types/project.yaml".into(), Some(SAMS_PROJECT.into()))], "Sam via page", None, "By hand").unwrap();
    repo.set("refs/heads/drafts/sam", &merge, None).unwrap();
    accepted(&p.b, describe("Invoice", "A bill sent after each milestone."), "Kim");
    push(&p.b);
    assert_eq!(sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap().drafts, ["drafts/sam"]);
    assert_eq!(draft_files(&p.a, &p.a, "Sam"), ["types/project.yaml"]);
    assert!(publish(&p.a, "Sam").written);
}

// What a shared copy can put in this folder

/// A commit on the copy at `dir`, on top of its `main`, that no save of Lorefile's would make: one
/// entry of any mode (`120000` a link, `160000` a submodule), or `None` taken out, with more files
/// beside it. The folder itself is left as it is.
fn odd_commit(dir: &Path, entries: &[(&str, &str, Option<&str>)]) {
    #[cfg(feature = "git-builtin")]
    {
        let r = git2::Repository::open(dir).unwrap();
        let at = r.head().unwrap().peel_to_commit().unwrap();
        let mut idx = git2::Index::new().unwrap();
        idx.read_tree(&at.tree().unwrap()).unwrap();
        for (mode, path, text) in entries {
            let Some(text) = text else {
                idx.remove_path(Path::new(path)).unwrap();
                continue;
            };
            let id = if *mode == "160000" { at.id() } else { r.blob(text.as_bytes()).unwrap() };
            let zero = git2::IndexTime::new(0, 0);
            idx.add(&git2::IndexEntry { ctime: zero, mtime: zero, dev: 0, ino: 0, mode: u32::from_str_radix(mode, 8).unwrap(), uid: 0, gid: 0, file_size: 0, id, flags: path.len() as u16, flags_extended: 0, path: path.as_bytes().to_vec() }).unwrap();
        }
        let tree = r.find_tree(idx.write_tree_to(&r).unwrap()).unwrap();
        let who = git2::Signature::now("Kim", "kim@localhost").unwrap();
        r.commit(Some("HEAD"), &who, &who, "Something odd", &tree, &[&at]).unwrap();
    }
    #[cfg(not(feature = "git-builtin"))]
    {
        let index = dir.join(".git/odd-index");
        let git = |args: &[&str], input: &str| {
            use std::io::Write as _;
            let mut c = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Kim", "-c", "user.email=kim@localhost"]).args(args).env("GIT_INDEX_FILE", &index).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
            let out = c.wait_with_output().unwrap();
            assert!(out.status.success(), "git {:?}", args);
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["read-tree", "HEAD"], "");
        for (mode, path, text) in entries {
            let Some(text) = text else {
                git(&["update-index", "--force-remove", path], "");
                continue;
            };
            let id = if *mode == "160000" { head(dir) } else { git(&["hash-object", "-w", "--stdin"], text) };
            git(&["update-index", "--add", "--cacheinfo", &format!("{},{},{}", mode, id, path)], "");
        }
        let tree = git(&["write-tree"], "");
        let commit = git(&["commit-tree", &tree, "-p", "HEAD", "-m", "Something odd"], "");
        git(&["update-ref", "HEAD", &commit], "");
        std::fs::remove_file(index).unwrap();
    }
}

/// Pull, and the Pull a sync is when this copy is only behind, and a sync when both changed, bring
/// nothing into `.lorefile` (by any spelling), no link and no submodule: refused before any file
/// changes.
#[test]
fn nothing_shared_lands_in_lorefiles_own_folder_or_as_a_link() {
    let odd = [("100644", ".lorefile/auth.toml"), ("100644", ".LoreFile/proposals/p-1.json"), ("100644", "LOREFI~1/auth.toml"), ("120000", "notes"), ("160000", "vendor")];
    for (backend, (mode, path)) in backends().into_iter().flat_map(|b| odd.map(|o| (b, o))) {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("odd-{:?}-{}", backend, mode.len() + path.len())) else { return };
        // one file an ordinary change brings beside it: that doesn't arrive either
        odd_commit(&p.b, &[(mode, path, Some("../outside")), ("100644", "README.md", Some("hello\n"))]);
        push(&p.b);
        let before = state(&p.a);
        let had = |f: &str| std::fs::symlink_metadata(p.a.join(f)).is_ok();
        let unchanged = |what: &str, err: String| {
            assert!(err.contains(path) && (err.contains("this computer's own") || err.contains("a link or a submodule")), "{} {}: {}", what, path, err);
            assert_eq!(state(&p.a), before, "{} {}", what, path);
            assert!(!had("README.md") && (!had(path) || path.to_lowercase().starts_with(".lorefile/p")), "{} {}", what, path);
        };
        unchanged("pull", edit::git_pull_with(&p.a, &p.a, edit::NetAsk::default()).unwrap_err());
        unchanged("sync, behind", run(&p.a, &p.a, &Ask::default()).unwrap_err());
        accepted(&p.a, describe("Project", "Work."), "Sam");
        let before = state(&p.a);
        let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
        assert!(err.contains(path) && err.contains("Nothing changed here"), "{}", err);
        assert_eq!(state(&p.a), before, "sync, both changed: {}", path);
        assert!(working(&p.a).is_empty());
    }
}

/// Only what a Pull brings is looked at: a history that already holds such a file goes on pulling, and
/// a Pull that takes it away goes through.
#[test]
fn a_history_that_already_holds_such_a_file_still_pulls() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("odd-held-{:?}", backend)) else { return };
        odd_commit(&p.b, &[("100644", ".lorefile/old.json", Some("{}")), ("120000", "notes", Some("README.md"))]);
        push(&p.b);
        // a copy that has them already, as one cloned or pulled by an older Lorefile does
        let c = p.root.join("c");
        clone(&p.far, &c);
        let c = edit::canon(&c);
        assert!(c.join(".lorefile/old.json").is_file());
        odd_commit(&p.b, &[("100644", "README.md", Some("hello\n"))]);
        push(&p.b);
        assert!(edit::git_pull_with(&c, &c, edit::NetAsk::default()).unwrap().starts_with("Pulled 1 change"));
        assert_eq!(read(&c, "README.md"), "hello\n");
        odd_commit(&p.b, &[("", ".lorefile/old.json", None), ("", "notes", None)]);
        push(&p.b);
        assert!(edit::git_pull_with(&c, &c, edit::NetAsk::default()).unwrap().starts_with("Pulled 1 change"));
        assert!(!c.join(".lorefile/old.json").exists() && std::fs::symlink_metadata(c.join("notes")).is_err());
    }
}

/// A link where a temporary file once went, by the names Lorefile used: neither a sync nor a save
/// writes through it, and both go through.
#[cfg(unix)]
#[test]
fn a_link_at_an_old_temporary_name_is_never_written_through() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("planted-{:?}", backend)) else { return };
        let outside = p.root.join("outside.txt");
        std::fs::write(&outside, "mine\n").unwrap();
        // out of git's sight, as a link both copies already hold is
        std::fs::create_dir_all(p.a.join(".git/info")).unwrap();
        std::fs::write(p.a.join(".git/info/exclude"), ".*.sync-*\n*.tmp-*\n").unwrap();
        let pid = std::process::id();
        for at in [format!(".README.md.sync-{}", pid), format!("types/.invoice.yaml.sync-{}", pid), format!("types/project.yaml.tmp-{}", pid), format!("trust.yaml.tmp-{}", pid)] {
            std::os::unix::fs::symlink(&outside, p.a.join(at)).unwrap();
        }
        // an ordinary save (Accept writes project.yaml and trust.yaml)
        accepted(&p.a, describe("Project", "Work."), "Sam");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n", "a save");
        by_hand(&p.b, &[("README.md", "shared\n"), ("types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "A bill."))], "Words", "Kim via editor");
        push(&p.b);
        let done = run(&p.a, &p.a, &Ask::default());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n", "a sync");
        assert!(done.unwrap().pushed);
        assert!(read(&p.a, "README.md") == "shared\n" && !std::fs::symlink_metadata(p.a.join("README.md")).unwrap().file_type().is_symlink());
    }
}

/// A file a git filter is meant to change (git-crypt, Git LFS) is refused before anything is written,
/// whichever copy has it: by the shared copy's own `.gitattributes`, which come with it, or this one's.
#[test]
fn a_filtered_file_stops_a_sync_before_anything_is_written() {
    for (backend, ours) in backends().into_iter().flat_map(|b| [(b, false), (b, true)]) {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("sealed-{:?}-{}", backend, ours)) else { return };
        if ours {
            if history::shell::git_present() != Some(true) {
                continue;
            }
            // as git-crypt leaves it: sealed in history, open in the folder, and git takes that for the same
            write(&p.a, ".gitattributes", "keys.txt filter=sealed\n");
            write(&p.a, "keys.txt", "open\n");
            std::fs::File::options().write(true).open(p.a.join("keys.txt")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
            for args in [&["add", ".gitattributes", "keys.txt"][..], &["commit", "-q", "-m", "Keys"][..]] {
                assert!(std::process::Command::new("git").arg("-C").arg(&p.a).args(["-c", "user.name=Sam", "-c", "user.email=sam@localhost", "-c", "filter.sealed.clean=tr a-z A-Z"]).args(args).status().unwrap().success());
            }
            assert_eq!(history::current().blob(&p.a, "HEAD", "keys.txt", How::Plumb).unwrap().unwrap(), b"OPEN\n");
            assert!(changed_here(&p.a).unwrap().is_empty());
            by_hand(&p.b, &[("README.md", "hello\n")], "Readme", "Kim via editor");
        } else {
            odd_commit(&p.b, &[("100644", ".gitattributes", Some("keys.txt filter=sealed\n")), ("100644", "keys.txt", Some("SEALED\n"))]);
            accepted(&p.a, describe("Project", "Work."), "Sam");
        }
        push(&p.b);
        let before = state(&p.a);
        let err = run(&p.a, &p.a, &Ask::default()).unwrap_err();
        assert!(err.contains("keys.txt is set to go through a git filter (`filter=sealed`") && err.contains("nothing was synced"), "{}", err);
        assert_eq!(state(&p.a), before);
        assert!(working(&p.a).is_empty());
    }
}

/// An Accept made again on a definition the other copy changed too raises no grade on it: the person
/// who accepted never saw that change, so it reads "changed since". One only this copy changed is
/// graded as the Accept graded it.
#[test]
fn a_replayed_accept_signs_nothing_the_person_never_saw() {
    use crate::{schema::Grade, trust::Kind};
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("grades-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill, as Sam accepted it."), "Sam");
        accepted(&p.a, describe("Project", "Work, as Sam accepted it."), "Sam");
        accepted(&p.b, json!({ "op": "set_property_description", "type": "Invoice", "property": "amount", "text": "What they owe, as Kim accepted it." }), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.replayed.len() == 2 && done.conflicts.is_empty(), "different items, so nobody is asked: {:?}", done);
        let (ont, _) = edit::check_many(&p.a, &Overrides::new()).unwrap();
        let of = |k: Kind, n: &str| crate::trust::fingerprint(&crate::trust::things(&ont, k)[n]);
        let book = ont.trust.as_ref().unwrap();
        let invoice = &book.entities["Invoice"];
        assert!(invoice.by.starts_with("Kim") && invoice.of != of(Kind::Entity, "Invoice"), "Kim's, for Invoice as Kim saw it: {:?}", invoice);
        assert_ne!(ont.graded.get(Kind::Entity, "Invoice").grade, Some(Grade::Accepted), "it reads changed since");
        let project = &book.entities["Project"];
        assert!(project.by.starts_with("Sam") && project.of == of(Kind::Entity, "Project"), "{:?}", project);
        assert_eq!(ont.graded.get(Kind::Entity, "Project").grade, Some(Grade::Accepted));
    }
}

/// A sent folder's settings can name a program git starts to check a signed commit: no read of a sync
/// starts it.
#[cfg(unix)]
#[test]
fn a_sync_checks_no_signature_with_a_program_the_folder_names() {
    if history::shell::git_present() != Some(true) {
        return;
    }
    history::use_for_tests(history::Backend::Shell);
    let Some(p) = pair("signed") else { return };
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&p.a).args(args).output().unwrap();
        assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    by_hand(&p.a, &[("types/project.yaml", &PROJECT.replace("one client", "a client"))], "Words", "Sam via editor");
    let text = p.root.join("commit.txt");
    std::fs::write(&text, format!("tree {}\nparent {}\nauthor Sam <sam@localhost> 1764000000 +0000\ncommitter Sam <sam@localhost> 1764000000 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\nWords\n", git(&["rev-parse", "HEAD^{tree}"]), git(&["rev-parse", "HEAD^"]))).unwrap();
    let signed = git(&["hash-object", "-t", "commit", "-w", &text.to_string_lossy()]);
    git(&["update-ref", "refs/heads/main", &signed]);
    let (prog, mark) = (p.root.join("checker"), p.root.join("ran"));
    std::fs::write(&prog, format!("#!/bin/sh\necho ran >> '{}'\nexit 1\n", mark.display())).unwrap();
    std::fs::set_permissions(&prog, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(&["config", "log.showSignature", "true"]);
    git(&["config", "gpg.program", &prog.to_string_lossy()]);
    git(&["log", "-1", "--format=%h"]);
    assert!(mark.exists(), "plain git log starts it");
    std::fs::remove_file(&mark).unwrap();
    by_hand(&p.b, &[("README.md", "hello\n")], "Readme", "Kim via editor");
    push(&p.b);
    run(&p.a, &p.a, &Ask { status: true, ..Default::default() }).unwrap();
    assert!(!mark.exists(), "a look");
    let done = sync(&p.a);
    assert!(done.pushed && done.carried.len() == 1, "{:?}", done);
    assert!(!mark.exists(), "a sync");
}

/// The other copy's words reach a terminal as words: no escape codes, no text turned around, and no
/// line of their own.
#[test]
fn the_other_copys_text_cannot_steer_a_terminal() {
    let side = |t: &str| Side { change: t.into(), by: t.into(), at: String::new(), says: t.into() };
    let c = Conflict { item: "entity Invoice".into(), ours: side("fine"), theirs: side("a\u{1b}[2J\u{1b}]0;x\u{7}b\u{9b}31m\u{202e}c\r\nConflict: entity Other"), both: false, can_keep_ours: true, note: String::new() };
    let text = conflict_text(&c, Shell::Unix);
    assert!(!text.chars().any(|c| c != '\n' && (c.is_control() || c == '\u{202e}')), "{:?}", text);
    assert_eq!(text.lines().filter(|l| l.starts_with("Conflict:")).count(), 1, "{}", text);
    assert_eq!(for_terminal("one\ntwo\tthree \u{1b}[31mé"), "one\ntwo\tthree [31mé");
}

// The engineer review (E1 to E9)

fn on_day(d: u32) {
    crate::rules::TEST_NOW.with(|t| t.set(chrono::DateTime::parse_from_rfc3339(&format!("2026-12-{:02}T10:00:00Z", d)).ok().map(|t| t.to_utc())));
}

fn check(dir: &Path, name: &str, by: &str) {
    let (_, report) = edit::check_many(dir, &Overrides::new()).unwrap();
    let op = edit::GradeOp::Check { kind: crate::trust::Kind::Entity, name: name.into(), against: "billing".into(), note: "It matches.".into() };
    let out = edit::grade(dir, gate(), &report, &op, by);
    assert!(out.written, "{:?}", out.refused);
}

fn entity_grade(dir: &Path, name: &str) -> crate::schema::TrustRecord {
    edit::check_many(dir, &Overrides::new()).unwrap().0.trust.unwrap().entities[name].clone()
}

/// E1: Sam accepts on one day, checks on the next and syncs on a later one. The Accept's grade comes over
/// with its own day, so the check after it does too; a word's new grade, and a pair said to be different
/// on purpose, come over as they were written.
#[test]
fn a_check_given_after_an_accept_survives_a_sync_on_a_later_day() {
    use crate::schema::Grade;
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("days-{:?}", backend)) else { return };
        on_day(1);
        accepted(&p.a, describe("Invoice", "A bill, as Sam accepted it."), "Sam");
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "Billed monthly." }), "Sam");
        on_day(2);
        check(&p.a, "Invoice", "Sam via page");
        let (_, report) = edit::check_many(&p.a, &Overrides::new()).unwrap();
        assert!(edit::grade(&p.a, gate(), &report, &edit::GradeOp::Distinct { a: "entity:Invoice".into(), b: "entity:Project".into(), why: "One bills the other.".into() }, "Sam via page").written);
        on_day(3);
        accepted(&p.a, describe("Project", "Work, as Sam accepted it."), "Sam");
        let before = edit::check_many(&p.a, &Overrides::new()).unwrap().0.trust.unwrap();
        assert!(before.entities["Invoice"].grade == Grade::Checked && before.distinct.len() == 1, "{:?}", before);
        on_day(4);
        by_hand(&p.b, &[("README.md", "hello\n")], "Readme", "Kim via editor");
        accepted(&p.b, json!({ "op": "add_term", "term": "job", "means": "Project", "description": "The same." }), "Kim");
        push(&p.b);
        on_day(9);
        let done = sync(&p.a);
        assert!(done.pushed, "{:?}", done);
        let after = edit::check_many(&p.a, &Overrides::new()).unwrap().0.trust.unwrap();
        for (what, was, is) in [("Invoice", &before.entities, &after.entities), ("Project", &before.entities, &after.entities), ("retainer", &before.terms, &after.terms)] {
            assert_eq!(was[what], is[what], "{}: who, when and against what, as written", what);
        }
        assert_eq!((after.entities["Invoice"].at.as_str(), after.terms["retainer"].at.as_str(), after.terms["job"].at.as_str()), ("2026-12-02", "2026-12-01", "2026-12-04"));
        assert_eq!(after.distinct, before.distinct);
        crate::rules::TEST_NOW.with(|t| t.set(None));
    }
}

/// E1, two copies grading one thing: the grade that fits the definition stays, a check over an accept, and
/// a person is told when the shared copy's stayed instead of theirs.
#[test]
fn two_copies_that_graded_one_thing_keep_the_grade_that_says_more() {
    use crate::schema::Grade;
    for backend in backends() {
        history::use_for_tests(backend);
        // Sam checks here what Kim accepts there, word for word the same definition
        let Some(p) = pair(&format!("two-grades-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill."), "Sam");
        check(&p.a, "Invoice", "Sam via page");
        accepted(&p.b, describe("Invoice", "A bill."), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.conflicts.is_empty() && done.pushed, "{:?}", done);
        let g = entity_grade(&p.a, "Invoice");
        assert!(g.grade == Grade::Checked && g.by.starts_with("Sam"), "{:?}", g);
        // and the other way round: Kim's check stays, and Sam is told
        let Some(p) = pair(&format!("two-grades-back-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "A bill."), "Sam");
        accepted(&p.b, describe("Invoice", "A bill."), "Kim");
        check(&p.b, "Invoice", "Kim via page");
        accepted(&p.a, describe("Project", "Work."), "Sam");
        push(&p.b);
        let done = sync(&p.a);
        let g = entity_grade(&p.a, "Invoice");
        assert!(g.grade == Grade::Checked && g.by.starts_with("Kim"), "{:?}", g);
        assert!(done.already_there.len() == 1 && done.replayed.len() == 1, "{:?}", done);
    }
}

/// E2: both copies added the same word. With other words, either side can be kept, and the rest of the
/// proposal comes along; the very same is no question at all, and what only one side decided about it
/// is kept.
#[test]
fn the_same_thing_added_on_both_copies_can_be_kept_from_either_side() {
    let word = |d: &str| json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": d });
    let field = |d: &str| json!({ "op": "add_property", "type": "Invoice", "property": "due", "datatype": "date", "description": d });
    let rule = |r: &str| json!({ "op": "add_constraint", "applies_to": "Invoice", "name": "Paid in time", "rule": r, "severity": "warn", "rationale": "The terms say so." });
    for backend in backends() {
        history::use_for_tests(backend);
        for (tag, mine, theirs, item) in [("word", word("Billed monthly."), word("Paid ahead."), "word retainer"), ("field", field("When it is due."), field("The last day to pay."), "field Invoice.due")] {
            let Some(p) = pair(&format!("both-added-{}-{:?}", tag, backend)) else { return };
            let space = Space::load(&p.a).unwrap();
            let id = space.propose(&Change::ops([mine, describe("Project", "Work, from the same proposal.")]), &crate::Note::new("why").from_agent("shop-assistant")).unwrap().id;
            let w = Space::load(&p.a).unwrap().proposals().unwrap().into_iter().find(|w| w.id == id).unwrap();
            assert!(Space::load(&p.a).unwrap().accept(&w, &Decider::person("Sam")).unwrap().written);
            accepted(&p.b, theirs, "Kim");
            push(&p.b);
            let done = sync_keeping(&p.a, &[(item, Keep::Theirs)]).unwrap();
            assert!(done.pushed && done.replayed.len() == 1 && done.replayed[0].contains("part of it"), "{}: {:?}", tag, done);
            let (all, b) = (read(&p.a, "glossary.yaml") + &read(&p.a, "types/invoice.yaml"), read(&p.b, "glossary.yaml") + &read(&p.b, "types/invoice.yaml"));
            assert_eq!(all, b, "{}: the shared copy's, as it is", tag);
            assert!(read(&p.a, "types/project.yaml").contains("from the same proposal"));
        }
        // exactly the same on both: nothing is asked and nothing is written twice
        let Some(p) = pair(&format!("both-same-{:?}", backend)) else { return };
        for op in [word("Billed monthly."), field("When it is due."), rule("amount > 0")] {
            accepted(&p.a, op.clone(), "Sam");
            accepted(&p.b, op, "Kim");
        }
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.conflicts.is_empty() && done.already_there.len() == 3 && done.pushed, "{:?}", done);
        assert_eq!(read(&p.a, "glossary.yaml").matches("term: retainer").count(), 1);
        assert_eq!(head(&p.a), head(&p.b));
        // the same word, with a decision only this copy has: the decision is kept
        let Some(p) = pair(&format!("both-same-fact-{:?}", backend)) else { return };
        let mut mine = word("Billed monthly.");
        mine["decided"] = json!({ "by": "Sam", "at": "2026-12-01", "statement": "A retainer is billed on the first.", "source": { "kind": "call", "ref": "c-1" } });
        accepted(&p.a, mine, "Sam");
        accepted(&p.b, word("Billed monthly."), "Kim");
        push(&p.b);
        let done = sync(&p.a);
        assert!(done.conflicts.is_empty() && done.pushed, "{:?}", done);
        let g = read(&p.a, "glossary.yaml");
        assert!(g.matches("term: retainer").count() == 1 && g.contains("billed on the first"), "{}", g);
    }
}

/// E3: one hand edit of two things both copies changed. Two kinds of answer can't both be honoured, so
/// they are refused before anything is written; the conflict says beforehand that such a change is left
/// out whole.
#[test]
fn two_kinds_of_answer_for_one_hand_edit_are_refused_before_anything_is_written() {
    let Some(p) = pair("mixed") else { return };
    by_hand(&p.a, &[("types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "Sam's bill.")), ("types/project.yaml", &PROJECT.replace("Work done", "Sam's work"))], "Sam's words", "Sam via editor");
    by_hand(&p.b, &[("types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "Kim's bill.")), ("types/project.yaml", &PROJECT.replace("Work done", "Kim's work"))], "Kim's words", "Kim via editor");
    push(&p.b);
    let before = state(&p.a);
    let stop = sync(&p.a);
    assert!(stop.conflicts.len() == 2 && stop.conflicts.iter().all(|c| c.note.contains("leaves all of it out") && conflict_text(c, Shell::Unix).contains("leaves all of it out")), "{:?}", stop.conflicts);
    let err = sync_keeping(&p.a, &[("entity Invoice", Keep::Ours), ("entity Project", Keep::Theirs)]).unwrap_err();
    assert!(err.contains("kept or left out whole") && err.contains("entity Invoice, entity Project"), "{}", err);
    assert_eq!(state(&p.a), before);
    assert!(sync_keeping(&p.a, &[("entity Invoice", Keep::Ours), ("entity Project", Keep::Ours)]).unwrap().pushed);
    assert!(read(&p.a, "types/invoice.yaml").contains("Sam's bill") && read(&p.a, "types/project.yaml").contains("Sam's work"));
}

/// E4: a field added to an entity the other copy renamed. No item is the same, so nothing is asked first;
/// the change that can't be made again is, and leaving it out lets the others through.
#[test]
fn a_change_to_something_renamed_there_can_be_left_out() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("renamed-{:?}", backend)) else { return };
        accepted(&p.a, json!({ "op": "add_property", "type": "Invoice", "property": "due", "datatype": "date", "description": "When it is due." }), "Sam");
        accepted(&p.a, describe("Project", "Work, in Sam's words."), "Sam");
        std::fs::remove_file(p.b.join("types/invoice.yaml")).unwrap();
        write(&p.b, "types/bill.yaml", &INVOICE.replace("entity: Invoice", "entity: Bill"));
        edit::commit_files(&p.b, &["types/invoice.yaml".into(), "types/bill.yaml".into()], "Invoice is Bill", "Kim via editor").unwrap().unwrap();
        push(&p.b);
        let before = state(&p.a);
        let stop = sync(&p.a);
        assert!(stop.conflicts.len() == 1 && stop.conflicts[0].item.starts_with("change ") && stop.said.contains("Leave it out"), "{:?}", stop);
        assert_eq!(state(&p.a), before);
        let done = sync_keeping(&p.a, &[(&stop.conflicts[0].item, Keep::Theirs)]).unwrap();
        assert!(done.pushed && done.left_out.len() == 1 && done.replayed.len() == 1, "{:?}", done);
        assert!(read(&p.a, "types/project.yaml").contains("Sam's words") && !p.a.join("types/invoice.yaml").exists());
    }
}

/// E5: an answer counts for what was shown. When the shared copy moved on, or this one did, nothing is
/// written and the items are shown as they are now; an answer never shown counts for nothing.
#[test]
fn an_answer_counts_only_for_what_was_shown() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("shown-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "Sam's bill."), "Sam");
        accepted(&p.b, describe("Invoice", "Kim's bill."), "Kim");
        push(&p.b);
        let keep = vec![("entity Invoice".to_string(), Keep::Ours)];
        let with = |seen: Option<&str>| run(&p.a, &p.a, &Ask { keep: &keep, seen, ..Default::default() }).unwrap();
        let first = with(None);
        assert!(!first.written && first.said.starts_with("An answer counts for what you were shown"), "{:?}", first);
        // the command line remembers what it listed, and only that
        assert_eq!(last_shown(&p.a, &mut keep.clone()), None);
        now_shown(&p.a, &first);
        assert_eq!(last_shown(&p.a, &mut keep.clone()), first.seen);
        assert_eq!(last_shown(&p.a, &mut [("entity Project".to_string(), Keep::Ours)]), None);
        accepted(&p.b, describe("Invoice", "Kim's bill, said again."), "Kim");
        push(&p.b);
        let before = state(&p.a);
        let again = with(first.seen.as_deref());
        assert!(!again.written && again.conflicts[0].theirs.says.contains("said again") && again.seen != first.seen, "{:?}", again);
        assert_eq!(state(&p.a), before);
        accepted(&p.a, describe("Invoice", "Sam's bill, said again."), "Sam");
        let mine = with(again.seen.as_deref());
        assert!(!mine.written && mine.conflicts[0].ours.says.contains("said again"), "this copy moved on: {:?}", mine);
        let done = with(mine.seen.as_deref());
        assert!(done.pushed && read(&p.a, "types/invoice.yaml").contains("Sam's bill, said again"), "{:?}", done);
        now_shown(&p.a, &done);
        assert_eq!(last_shown(&p.a, &mut keep.clone()), None);
    }
}

/// E6: rows committed once by mistake, then taken out of history and kept in the folder. A sync makes both
/// commits again and leaves the rows alone, changed since or not; so does one that is refused.
#[test]
fn rows_taken_out_of_history_and_kept_stay_in_the_folder() {
    for (backend, refused) in backends().into_iter().flat_map(|b| [(b, false), (b, true)]) {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("untracked-{:?}-{}", backend, refused)) else { return };
        let rows = "id\nSam's rows\n";
        odd_commit(&p.a, &[("100644", "rows/mine.csv", Some(rows))]);
        odd_commit(&p.a, &[("100644", ".gitignore", Some(&(read(&p.a, ".gitignore") + "/rows/\n"))), ("", "rows/mine.csv", None)]);
        write(&p.a, ".gitignore", &(read(&p.a, ".gitignore") + "/rows/\n"));
        write(&p.a, "rows/mine.csv", rows);
        history::current().reset_paths(&p.a, &[".gitignore".into()]);
        assert!(changed_here(&p.a).unwrap().is_empty(), "{:?}", changed_here(&p.a));
        if refused {
            accepted(&p.a, json!({ "op": "add_relationship", "type": "Invoice", "name": "project", "to": "Project", "cardinality": "many-to-one", "description": "What it bills." }), "Sam");
            std::fs::remove_file(p.b.join("types/project.yaml")).unwrap();
            edit::commit_files(&p.b, &["types/project.yaml".into()], "Drop Project", "Kim via editor").unwrap().unwrap();
        } else {
            by_hand(&p.b, &[("README.md", "hello\n")], "Readme", "Kim via editor");
        }
        push(&p.b);
        let before = state(&p.a);
        let done = sync(&p.a);
        assert_eq!(read(&p.a, "rows/mine.csv"), rows, "{:?}", done);
        if refused {
            assert!(done.conflicts.len() == 1 && state(&p.a) == before, "{:?}", done);
        } else {
            assert!(done.pushed && read(&p.a, ".gitignore").contains("/rows/"), "{:?}", done);
            assert!(history::current().blob(&p.a, "HEAD", "rows/mine.csv", How::Plumb).unwrap().is_none());
        }
    }
}

/// E7: the computer goes off while files are being written, or before git's index knows of them, on the
/// way there, on the way back, or between a save and its commit. Each time the next sync puts everything
/// back and goes on. A person's own edit since is still never taken back.
#[test]
fn a_computer_that_goes_off_while_files_are_written_gets_everything_back() {
    for backend in backends() {
        history::use_for_tests(backend);
        let off = |p: &Pair, at: &'static str| {
            off_at(at);
            assert_eq!(run(&p.a, &p.a, &Ask::default()).unwrap_err(), OFF, "{}", at);
            assert!(!working(&p.a).is_empty(), "{}", at);
        };
        let start = |tag: &str| {
            let p = pair(&format!("off-{}-{:?}", tag, backend))?;
            accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "Billed monthly." }), "Sam");
            draft_save(&p.a, &p.a, "Sam", "types/project.yaml", SAMS_PROJECT);
            by_hand(&p.b, &[("README.md", "hello\n"), ("docs/new.md", "new\n"), ("types/invoice.yaml", &INVOICE.replace("A bill sent to a client.", "Kim's bill."))], "Words", "Kim via editor");
            push(&p.b);
            let before = state(&p.a);
            Some((p, before))
        };
        for (tag, at) in [("lay", "a file laid"), ("index", "the branch moved"), ("made", "a change made again")] {
            let Some((p, before)) = start(tag) else { return };
            off(&p, at);
            // and off again on the way back, at each place, where the branch had moved
            if at != "a file laid" {
                off(&p, "a file put back");
                off(&p, "the branch put back");
            }
            put_back_stopped(&p.a, &spaces_in(&p.a, &p.a).unwrap()).unwrap();
            assert_eq!(state(&p.a), before, "{}", at);
            assert!(working(&p.a).is_empty() && changed_here(&p.a).unwrap().is_empty() && !saving_file(&p.a).exists(), "{}", at);
            assert!(sync(&p.a).pushed, "{}", at);
            assert!(read(&p.a, "glossary.yaml").contains("retainer") && read(&p.a, "README.md") == "hello\n", "{}", at);
            assert_eq!(draft_files(&p.a, &p.a, "Sam"), ["types/project.yaml"], "{}", at);
        }
        // between a save and its commit: the file as the save wrote it, and a temporary file half written
        let Some((p, before)) = start("save") else { return };
        off(&p, "the files laid");
        let text = "terms:\n- term: retainer\n";
        write(&p.a, "glossary.yaml", text);
        write(&p.a, "types/.lorefile-00112233aabbccdd.tmp", "hal");
        std::fs::write(saving_file(&p.a), json!({ "glossary.yaml": mark(Some(text.as_bytes())) }).to_string()).unwrap();
        put_back_stopped(&p.a, &spaces_in(&p.a, &p.a).unwrap()).unwrap();
        assert_eq!(state(&p.a), before);
        // a person's edit since: nothing changes
        let Some((p, _)) = start("edited") else { return };
        off(&p, "a file laid");
        write(&p.a, "types/project.yaml", &PROJECT.replace("one client", "an edit since"));
        let now = state(&p.a);
        assert!(run(&p.a, &p.a, &Ask::default()).unwrap_err().contains("something here was saved since"));
        assert_eq!(state(&p.a), now);
    }
}

/// E8: a second sync, from the command line beside the page or from another space of the repository,
/// waits for the one that is running and never takes it for a stopped one.
#[test]
fn a_second_sync_waits_for_the_one_that_is_running() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("two-syncs-{:?}", backend)) else { return };
        accepted(&p.a, describe("Project", "Work, in Sam's words."), "Sam");
        accepted(&p.a, json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "Billed monthly." }), "Sam");
        by_hand(&p.b, &[("README.md", "hello\n")], "Readme", "Kim via editor");
        push(&p.b);
        let (a, other) = (p.a.clone(), std::sync::Arc::new(std::sync::Mutex::new(None)));
        let started = other.clone();
        AT.with(|m| *m.borrow_mut() = Some(("a change made again", Box::new(move || {
            let (mid, dir) = (head(&a), a.clone());
            *started.lock().unwrap() = Some(std::thread::spawn(move || {
                history::use_for_tests(backend);
                run(&dir, &dir, &Ask::default())
            }));
            std::thread::sleep(std::time::Duration::from_millis(1500));
            assert_eq!(head(&a), mid, "the running sync's branch is where it left it");
            assert!(!working(&a).is_empty(), "and so are its marks");
            assert!(run(&a, &a, &Ask { status: true, ..Default::default() }).unwrap_err().starts_with("A sync is running here"));
            false
        }))));
        let done = sync(&p.a);
        assert!(done.pushed && done.replayed.len() == 2, "{:?}", done);
        let second = other.lock().unwrap().take().unwrap().join().unwrap().unwrap();
        assert!(second.said.starts_with("Nothing to sync"), "{:?}", second);
        assert!(!p.a.join(".lorefile/sync.lock").exists());
    }
}

/// E9: accepting a proposal that waited through a sync brings no old commit back: not into history, so not
/// to the shared copy. What Branches shows of an import that waited is its own change. In a space that
/// never synced, Accept is a merge of the proposal's branch, as ever.
#[test]
fn a_proposal_accepted_after_a_sync_brings_no_old_commit_back() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("waited-history-{:?}", backend)) else { return };
        accepted(&p.a, describe("Invoice", "Left out."), "Sam");
        let left_out = head(&p.a);
        let id = proposed(&p.a, describe("Project", "Work an agent described."));
        let repo = crate::branch::Repo::of(&p.a, &p.a).unwrap().unwrap();
        crate::branch::open(&repo, crate::branch::Kind::Import, "i-1", &[("types/new.yaml".into(), Some("entity: New\n".into()))], "agent via MCP", "An import").unwrap();
        let shown = |what: &str| {
            let l = crate::branch::listing(&repo, &proposals::list(&p.a), None).unwrap();
            let i = l["branches"].as_array().unwrap().iter().find(|b| b["kind"] == "import").unwrap().clone();
            let d = crate::branch::diff(&repo, &format!("proposals/{}", id)).unwrap()["diff"].as_str().unwrap().to_string();
            assert_eq!((i["files"].as_u64(), i["changes"].as_u64()), (Some(1), Some(1)), "{}: {}", what, i);
            assert!(d.contains("Work an agent described.") && !d.contains("Left out."), "{}: {}", what, d);
        };
        shown("before");
        accepted(&p.b, describe("Invoice", "Kim's bill."), "Kim");
        push(&p.b);
        assert!(sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap().pushed);
        shown("after a sync");
        let space = Space::load(&p.a).unwrap();
        let w = space.proposals().unwrap().into_iter().find(|w| w.id == id).unwrap();
        let commit = space.accept(&w, &Decider::person("Sam")).unwrap().commit.unwrap();
        let top = log(&p.a, 1).remove(0);
        assert!(top.id.starts_with(&commit) && top.parents.len() == 1 && top.body.contains(&format!("Merged proposals/{}", id)), "{:?}", top);
        assert!(sync(&p.a).pushed);
        let h = history::current();
        assert!(!h.is_ancestor(&p.a, &left_out, "HEAD").unwrap());
        assert!(h.commits_held(&p.far, std::slice::from_ref(&left_out), std::time::Instant::now() + std::time::Duration::from_secs(30)).unwrap().is_empty(), "the shared copy never got it");
        // History lists it as one change, and Undo takes it back
        let hist = edit::git_log(&p.a, 5, None).unwrap();
        assert_eq!(hist["commits"][0]["files"].as_array().unwrap().iter().filter(|f| f.as_str() != Some("trust.yaml")).count(), 1, "{}", hist["commits"][0]);
        let (_, report) = edit::check_many(&p.a, &Overrides::new()).unwrap();
        assert!(edit::undo(&p.a, gate(), &report, &commit, "Sam via page").written);
        assert!(!read(&p.a, "types/project.yaml").contains("an agent described"));
        // the copy that never synced by replay
        accepted(&p.b, describe("Project", "Kim's."), "Kim");
        assert_eq!(log(&p.b, 1)[0].parents.len(), 2, "a merge, as ever");
    }
}

/// A space kept in a store (#72) has no repository: a sync, or a look at one, is refused in words with
/// git asked nothing about it and the store left as it is. A folder opened as a store is the folder, and
/// syncs as it does.
#[cfg(feature = "git-builtin")]
#[test]
fn a_space_kept_in_a_store_is_not_synced_and_git_is_asked_nothing() {
    use std::sync::Arc;
    let store: Arc<dyn crate::Store> = Arc::new(crate::MemoryStore::new().with_file("ontology.yaml", "name: shop\nformat: 5\n").with_file("types/invoice.yaml", INVOICE));
    let space = Space::open(store.clone()).unwrap();
    let before = store.version().unwrap();
    for ask in [crate::SyncOptions::new(), crate::SyncOptions::new().status(), crate::SyncOptions::new().token("tok-store-1")] {
        let err = space.sync(&ask).unwrap_err();
        assert!(matches!(&err, crate::Error::Refused { message } if message.contains("kept in a store") && message.contains("no git history to be synced") && !message.contains("tok-store-1")), "{:?}", err);
    }
    assert_eq!(history::root_asks(space.dir()), 0, "git was asked nothing");
    assert_eq!(store.version().unwrap(), before);
    let Some(p) = pair("folder-store") else { return };
    accepted(&p.a, describe("Invoice", "A bill."), "Sam");
    let space = Space::open(Arc::new(crate::FolderStore::new(&p.a).unwrap())).unwrap();
    assert!(space.sync(&crate::SyncOptions::new()).unwrap().pushed);
}

/// A command a person pastes holds the other copy's text as text: nothing in it is the shell's to read.
#[cfg(unix)]
#[test]
fn a_printed_command_gives_the_shell_nothing_to_run() {
    for word in ["entity Invoice", "decided entity Invoice: It's $(touch x) `id` \"now\" \\ !! ; | & > y", "file docs/a b.md", "word café"] {
        let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", shell_word(word, Shell::Unix).unwrap())).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), word);
    }
    assert_eq!(shell_word("a\u{1b}[2Jb", Shell::Unix).unwrap(), "'a[2Jb'");
    // a fact with no id is named by its words: printed on one line, and that line still answers it
    let t = scratch("printed");
    let side = || Side { change: "x".into(), says: "y".into(), ..Default::default() };
    let item = "decided entity Invoice: Paid\n  means settled.";
    let open = vec![Conflict { item: item.into(), ours: side(), theirs: side(), both: false, can_keep_ours: true, note: String::new() }];
    let command = answer_command(&[], &[], &open, Shell::Unix);
    assert!(command.ends_with("\n  lorefile sync --keep SIDE \"decided entity Invoice: Paid means settled.\""), "{}", command);
    now_shown(&t, &Done { conflicts: open, seen: Some("a..b".into()), ..Default::default() });
    let mut typed = [("decided entity Invoice: Paid means settled.".to_string(), Keep::Theirs)];
    assert_eq!(last_shown(&t, &mut typed).as_deref(), Some("a..b"));
    assert_eq!(typed[0].0, item);
    let _ = std::fs::remove_dir_all(&t);
}

/// cmd.exe and PowerShell share no way to quote every character, so on Windows a command is printed only
/// when each word in it is plain; otherwise it says to answer on the Share card, and no line has the name
/// as something to paste.
#[test]
fn on_windows_a_command_is_printed_only_when_every_word_is_plain() {
    let side = || Side { change: "x".into(), says: "y".into(), ..Default::default() };
    let asked = |item: &str, can_keep_ours| Conflict { item: item.into(), ours: side(), theirs: side(), both: false, can_keep_ours, note: String::new() };
    let command = |dir: &str, given: &[(String, Keep)], open: &[Conflict], shell| answer_command(&[("--dir", Some(dir)), ("--space", Some("shop")), ("--include-private", None)], given, open, shell);
    let (plain, change) = (asked("entity Invoice", true), asked("change 1a2b3c4d5e", false));
    let given = [("file docs/a b.md".to_string(), Keep::Ours)];
    let both = [plain.clone(), change];
    // plain words: the same command for every shell, and a Windows path as it is
    let want = "To answer, run this with a side in place of each SIDE (it repeats your answers so far: they are taken all at once):\n  lorefile sync --dir \"acme\" --space \"shop\" --include-private --keep ours \"file docs/a b.md\" --keep SIDE \"entity Invoice\" --keep theirs \"change 1a2b3c4d5e\"";
    for shell in [Shell::Unix, Shell::Windows] {
        assert_eq!(command("acme", &given, &both, shell), want);
        assert!(conflict_text(&plain, shell).ends_with("\n--keep ours | --keep theirs  \"entity Invoice\""));
    }
    for dir in [r"C:\Users\Sam Lee\acme-shop", r"\\server\share\acme", "C:/acme"] {
        assert_eq!(command(dir, &given, &both, Shell::Windows), want.replace("\"acme\"", &format!("\"{}\"", dir)));
    }
    let no_command = |text: &str| text.starts_with("Answer on the page's Share card instead") && !text.contains("--keep") && text.lines().count() == 1;
    for c in ["&", "|", "%", "^", "\"", "'", ";", "$", "`", "\n", "\r", "\t", "!", "<", ">", "(", ")", "{", "}", "@", "#", ",", "=", "*", "?", "~", "\u{201c}", "\u{201d}", "\u{2018}", "\u{2019}", "\u{ff02}", "\u{202e}", "\u{1b}", "é"] {
        let name = format!("decided entity Invoice: a{}b", c);
        assert_eq!(shell_word(&name, Shell::Windows), None, "{:?}", c);
        // a folder, a space or an answer given before, as much as an item still open
        assert!(no_command(&command(&format!("C:\\a{}b", c), &[], &both, Shell::Windows)), "{:?}", c);
        assert!(no_command(&answer_command(&[("--space", Some(&name))], &[], &both, Shell::Windows)), "{:?}", c);
        if one_line(&name).chars().all(|c| c.is_ascii_alphanumeric() || " :".contains(c)) {
            continue; // an item is printed on one line, without its control characters: plain again
        }
        assert!(no_command(&command("acme", &[(name.clone(), Keep::Ours)], &both, Shell::Windows)), "{:?}", c);
        let odd = asked(&name, true);
        assert!(no_command(&command("acme", &[], &[plain.clone(), odd.clone()], Shell::Windows)), "{:?}", c);
        let text = conflict_text(&odd, Shell::Windows);
        assert!(text.ends_with("\nKeep ours or theirs on the Share card.") && text.starts_with(&format!("Conflict: {}\n", name)) && text.matches(&name).count() == 1 && !text.contains("--keep"), "{}", text);
        assert!(conflict_text(&odd, Shell::Unix).contains("\n--keep ours | --keep theirs  '"));
    }
    // last in a word, a backslash takes the closing quote into the word
    assert!(no_command(&command("C:\\acme\\", &[], &both, Shell::Windows)));
    // a name over two lines is printed on one
    assert!(command("acme", &[], &[asked("decided entity Invoice: Paid\n  means settled", true)], Shell::Windows).ends_with(" --keep SIDE \"decided entity Invoice: Paid means settled\""));
    assert_eq!(Shell::here() == Shell::Windows, cfg!(windows));
}

/// A folder and all in it, its history too, as a person copies one.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(|e| e.unwrap()) {
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() { copy_folder(&e.path(), &to) } else { std::fs::copy(e.path(), to).map(|_| ()).unwrap() }
    }
}

/// One proposal accepted on both copies: the folder was copied while it waited, so both merge the very same
/// commit (as they do when the same proposal is made on both within a second). Git's merge base is then
/// that commit; what it changed is still something both copies have.
#[test]
fn a_proposal_both_copies_held_and_accepted_is_already_there() {
    let word = json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "Billed monthly." });
    let field = json!({ "op": "add_property", "type": "Invoice", "property": "due", "datatype": "date", "description": "When it is due." });
    for backend in backends() {
        history::use_for_tests(backend);
        for later in [false, true] {
            let Some(p) = pair(&format!("held-{}-{:?}", later, backend)) else { return };
            let ids: Vec<String> = [describe("Invoice", "A bill."), word.clone(), field.clone()].into_iter().map(|op| proposed(&p.a, op)).collect();
            let kim = p.root.join("kim");
            copy_folder(&p.a, &kim);
            let kim = edit::canon(&kim);
            for id in &ids {
                accept(&p.a, id, "Sam");
                accept(&kim, id, "Kim");
            }
            let merged = |dir: &Path| log(dir, 1).remove(0).parents[1].clone();
            assert_eq!(merged(&p.a), merged(&kim), "both merged one commit");
            assert_ne!(head(&p.a), head(&kim));
            accepted(&p.a, describe("Project", "Sam's work."), "Sam");
            if later {
                accepted(&kim, describe("Invoice", "A bill, as Kim says it later."), "Kim");
            }
            push(&kim);
            let mut done = sync(&p.a);
            if later {
                // what Kim changed after it is still asked about, as for any item both changed
                assert!(!done.written && done.conflicts.len() == 1 && done.conflicts[0].item == "entity Invoice", "{:?}", done);
                done = sync_keeping(&p.a, &[("entity Invoice", Keep::Theirs)]).unwrap();
            }
            assert!(done.conflicts.is_empty() && done.pushed && done.replayed.len() == 1 && done.already_there.len() + done.left_out.len() == 3, "{:?}", done);
            assert_eq!(done.left_out.len(), usize::from(later), "{:?}", done);
            assert_eq!(read(&p.a, "types/invoice.yaml").contains("as Kim says it later"), later);
            assert!(read(&p.a, "glossary.yaml").matches("term: retainer").count() == 1 && read(&p.a, "types/project.yaml").contains("Sam's work."));
            sync(&kim);
            assert_eq!(head(&p.a), head(&kim));
        }
    }
}

/// The other copy took this one's main line in with a merge made by hand: what it took in is no change of
/// its own, so a change made here since is no question.
#[test]
fn a_main_line_the_other_copy_merged_by_hand_is_no_change_of_its_own() {
    for backend in backends() {
        history::use_for_tests(backend);
        let Some(p) = pair(&format!("hand-merge-{:?}", backend)) else { return };
        let h = history::current();
        accepted(&p.a, describe("Invoice", "Sam's bill."), "Sam");
        push(&p.a);
        let sams = head(&p.a);
        accepted(&p.b, describe("Project", "Kim's work."), "Kim");
        let url = p.far.to_string_lossy().to_string();
        history::net(None).fetch(&p.b, &url, "far", "main", None).unwrap();
        let files: Vec<(String, Option<String>)> = ["types/invoice.yaml", "trust.yaml"].iter().map(|f| (f.to_string(), Some(read(&p.a, f)))).collect();
        let merge = h.commit_tree(&p.b, "HEAD", &[&head(&p.b), &sams], &files, &history::Ident::new("Kim", "kim@example.com"), None, "Merge by hand").unwrap();
        h.update_ref(&p.b, "HEAD", &merge, Some(&head(&p.b)), "merge").unwrap();
        push(&p.b);
        accepted(&p.a, describe("Invoice", "Sam's bill, said again."), "Sam");
        let done = sync(&p.a);
        assert!(done.conflicts.is_empty() && done.pushed && done.replayed.len() == 1, "{:?}", done);
        assert!(read(&p.a, "types/invoice.yaml").contains("said again") && read(&p.a, "types/project.yaml").contains("Kim's work."));
    }
}

/// Each of git's answers sync reads, failing once: the sync stops in words with the space as it was, or
/// ends as it would have. A failed read is never a question to a person, a change lost, or one made twice.
/// `LOREFILE_SWEEP=all` fails every call of git's in turn, the writes too: one that stops part way is then
/// put right by the next sync.
#[cfg(unix)]
#[test]
fn a_failed_read_is_never_taken_for_an_answer() {
    use std::os::unix::fs::PermissionsExt;
    if history::shell::git_present() != Some(true) {
        return;
    }
    history::use_for_tests(history::Backend::Shell);
    let all = std::env::var("LOREFILE_SWEEP").is_ok_and(|v| v == "all");
    let word = json!({ "op": "add_term", "term": "retainer", "means": "Project", "description": "Billed monthly." });
    let Some(p) = pair("failed-read") else { return };
    by_hand(&p.a, &[("types/project.yaml", &PROJECT.replace("Work done", "Sam's work done"))], "Sam's words", "Sam via editor");
    accepted(&p.a, word.clone(), "Sam");
    accepted(&p.b, word, "Kim");
    push(&p.b);
    let kept = scratch("failed-read-kept");
    let copies = ["a", "far.git"];
    copies.iter().for_each(|d| copy_folder(&p.root.join(d), &kept.join(d)));
    // git, but the call whose turn it is ends with an error and no words
    let (fake, count, turn) = (kept.join("git"), kept.join("count"), kept.join("turn"));
    let watched = if all { "*" } else { "*' diff-tree '*|*' cat-file '*|*' merge-base '*|*' log '*" };
    std::fs::write(&fake, format!("#!/bin/sh\ncase \" $* \" in {})\n  n=$(($(cat '{c}')+1)); echo $n > '{c}'\n  if [ $n = $(cat '{t}') ]; then echo \"$*\" > '{c}.what'; exit 128; fi;;\nesac\nexec git \"$@\"\n", watched, c = count.display(), t = turn.display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let before = state(&p.a);
    let ended_right = |done: &Done, what: &str| {
        assert!(done.conflicts.is_empty() && done.left_out.is_empty(), "{}: {:?}", what, done);
        let (g, w) = (read(&p.a, "glossary.yaml"), read(&p.a, "types/project.yaml"));
        assert!(g.matches("term: retainer").count() == 1 && w.contains("Sam's work done"), "{}: {}{}", what, g, w);
    };
    let (mut stopped, mut turns) = (0, 1);
    loop {
        std::fs::write(&count, "0").unwrap();
        std::fs::write(&turn, turns.to_string()).unwrap();
        history::shell::FAKE_GIT.with(|g| *g.borrow_mut() = Some(fake.to_string_lossy().to_string()));
        let out = run(&p.a, &p.a, &Ask::default());
        history::shell::FAKE_GIT.with(|g| *g.borrow_mut() = None);
        let what = format!("call {}, {}", turns, read(&kept, "count.what"));
        let reached = read(&kept, "count").trim().parse::<usize>().unwrap() >= turns;
        if all {
            eprintln!("{} {:?}", what, out.as_ref().map(|d| &d.said));
        }
        let as_it_was = match &out {
            Err(e) => {
                assert!(e.chars().any(char::is_alphabetic) && !e.starts_with('.') && !e.contains("read ()"), "{}: {}", what, e);
                stopped += 1;
                let same = state(&p.a) == before;
                assert!(same || all, "{}: {}", what, e);
                if !same {
                    ended_right(&sync(&p.a), &what);
                }
                same
            }
            Ok(done) => {
                ended_right(done, &what);
                assert!(done.already_there.len() == 1 && done.carried.len() == 1, "{}: {:?}", what, done);
                false
            }
        };
        if !reached {
            assert!(out.is_ok_and(|d| d.pushed));
            break;
        }
        if !as_it_was {
            for d in copies {
                std::fs::remove_dir_all(p.root.join(d)).unwrap();
                copy_folder(&kept.join(d), &p.root.join(d));
            }
        }
        turns += 1;
    }
    assert!(stopped > 20, "{} of {} stopped it", stopped, turns);
    let _ = std::fs::remove_dir_all(&kept);
}

/// What is in the folder: a file, nothing or a folder in its place, and a file that can't be read, which is
/// not nothing.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_not_a_missing_one() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("unreadable");
    write(&d, "a.yaml", "a: 1\n");
    write(&d, ".lorefile/proposals/p-1.json", "{}");
    assert_eq!(file_here(&d.join("a.yaml")).unwrap().as_deref(), Some("a: 1\n".as_bytes()));
    for none in ["b.yaml", ".lorefile", "a.yaml/c.yaml"] {
        assert_eq!(file_here(&d.join(none)).unwrap(), None, "{}", none);
    }
    assert!(proposals::list_whole(&d).unwrap().is_empty(), "a record that doesn't parse is left out");
    for f in ["a.yaml", ".lorefile/proposals/p-1.json"] {
        std::fs::set_permissions(d.join(f), std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    // a computer's administrator reads every file
    if std::fs::read(d.join("a.yaml")).is_err() {
        let e = file_here(&d.join("a.yaml")).unwrap_err();
        assert!(e.contains("a.yaml could not be read") && e.contains("so sync stopped"), "{}", e);
        assert!(proposals::list_whole(&d).unwrap_err().0.ends_with("p-1.json"));
    }
    let _ = std::fs::remove_dir_all(&d);
}
