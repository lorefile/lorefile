//! A whole space in one file, and back (#99, specs/2026-12-09-issue-99-one-file-export.md):
//! `acme.tar` holds the YAML files as written, the proposals still waiting and the past changes as a
//! list to read. The program's only (`cli`): the library has no `tar`.
//!
//! **Writing.** Private definitions stay out unless asked for: the files under `private/`, a proposal
//! that touches one, and a private name in prose or a comment, which reads `(private)` as in the
//! other exports. A definition that says `private: true` in a shared file stops the export, as Push
//! stops. What is written is read back by the reader below before the file is made.
//!
//! **Reading.** The file may come from a stranger. Nothing is unpacked: the entries are read into
//! memory, each a plain file at a name this module writes, within limits, and the space's files go
//! through the save gate as one change. A proposal is made again by the tool an agent would call,
//! edits off, so the file has an agent's powers and no more: an approval, a decision or a record in
//! it is never read. Grades and `people.yaml` load only when asked (`keep_grades`). The past changes
//! are kept apart from the activity log, which decides who reviewed what: they prove nothing.

use crate::loader::Overrides;
use crate::private::{Kind, PrivateSet, Scrub};
use crate::{edit, proposals, review, trust};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The version of the file's own layout.
const VERSION: u64 = 1;
const ABOUT: &str = "lorefile.json";
const SPACE: &str = "space/";
const PROPOSALS: &str = "proposals.jsonl";
const CHANGES: &str = "changes.jsonl";
/// Where a loaded space keeps the past changes, under `.lorefile/`.
const EARLIER: &str = "earlier.jsonl";

const MB: u64 = 1024 * 1024;

/// What one file may hold. The tests use small ones.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub file: u64,
    pub entries: usize,
    pub yaml: u64,
    pub proposals: usize,
    pub proposal: usize,
    pub changes: usize,
    pub change: usize,
}

pub const LIMITS: Limits = Limits { file: 256 * MB, entries: 20_000, yaml: 16 * MB, proposals: 500, proposal: 5 * MB as usize, changes: 10_000, change: 4096 };

/// The first entry: what this is. Its counts are for a person who looks; the reader counts.
#[derive(Debug, Serialize, Deserialize)]
struct About {
    lorefile_file: u64,
    format: u32,
    written_by: String,
    space: String,
    files: usize,
    proposals: usize,
    changes: usize,
}

/// One past change, to read: no id, nothing to undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub at: String,
    pub who: String,
    pub text: String,
    #[serde(default)]
    pub files: Vec<String>,
}

/// A waiting proposal as the file carries it: what it would do (`ops`, whole `files`, or a reported
/// `check`), why, and who sent it. Never a run's step texts, which stay where the run was saved, and
/// nothing that was decided about it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Carried {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ops: Vec<Json>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<CarriedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<CarriedCheck>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<CarriedRun>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CarriedFile {
    path: String,
    content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CarriedCheck {
    kind: String,
    name: String,
    against: String,
    note: String,
}

/// The run a proposal came from: its name, its day, whom it was for, and the step numbers each op
/// cites, so the Accept signs each decision with the person who accepts it, as for any run.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CarriedRun {
    name: String,
    at: String,
    by: String,
    steps: Vec<Vec<u64>>,
}

/// What an export wrote, with a sentence for each thing left out or changed.
#[derive(Debug, Default)]
pub struct Written {
    pub files: usize,
    pub proposals: usize,
    pub changes: usize,
    pub notes: Vec<String>,
}

/// What a load made.
#[derive(Debug, Default)]
pub struct Loaded {
    pub space: String,
    pub files: usize,
    pub proposals: usize,
    pub changes: usize,
    /// `on`, or why the new space has no history.
    pub history: String,
    pub notes: Vec<String>,
}

fn count(n: usize, one: &str) -> String {
    format!("{} {}{}", n, one, if n == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Write the space at `dir` into the new file `to`. Nothing is written over, and nothing is written
/// when the export is refused.
pub fn export(dir: &Path, to: &Path, include_private: bool) -> Result<Written, String> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(format!("{} exists already; pick another name", to.display()));
    }
    let (bytes, written) = pack(dir, include_private, &LIMITS)?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(|e| format!("could not make {}: {}", to.display(), e))?;
    if let Err(e) = f.write_all(&bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(to);
        return Err(format!("could not write {}: {}", to.display(), e));
    }
    Ok(written)
}

/// The file's bytes, read back by the reader before they are given.
fn pack(dir: &Path, include_private: bool, limits: &Limits) -> Result<(Vec<u8>, Written), String> {
    let now = crate::spaces::Loaded::open(dir, false).map_err(|e| format!("{:#}", e))?;
    if let Some(why) = now.ont.newer_refusal().or_else(|| now.ont.older_refusal()) {
        return Err(why);
    }
    if !now.report.ok() {
        return Err(format!("this space has {}, so the file could not be loaded again: {}. Fix {} first (`lorefile validate`)", count(now.report.errors().len(), "error"), first_errors(&now.report), if now.report.errors().len() == 1 { "it" } else { "them" }));
    }
    let mut out = Written::default();
    let files = space_files(&now, include_private, &mut out.notes)?;
    let carried = waiting(&now, include_private, limits, &mut out.notes);
    let changes = past_changes(&now, include_private, limits, &mut out.notes);
    for u in now.ont.manifest.uses.iter().filter_map(|u| u.space.as_deref()) {
        out.notes.push(format!("This space uses the space {}, which is not in the file: load it where {} is the folder beside it.", u.trim(), u.trim()));
    }
    if include_private && !now.private_set().is_empty() {
        out.notes.push("The private definitions are in the file: keep it to yourself.".into());
    }
    (out.files, out.proposals, out.changes) = (files.len(), carried.len(), changes.len());
    let about = About { lorefile_file: VERSION, format: crate::schema::FORMAT, written_by: crate::VERSION.into(), space: now.ont.manifest.name.clone(), files: out.files, proposals: out.proposals, changes: out.changes };
    let mut tar = tar::Builder::new(Vec::new());
    let mut add = |name: &str, text: &str| -> Result<(), String> {
        // the same bytes for the same space: no time, no user
        let mut h = tar::Header::new_ustar();
        h.set_entry_type(tar::EntryType::Regular);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_size(text.len() as u64);
        tar.append_data(&mut h, name, text.as_bytes()).map_err(|e| format!("{}: {}", name, e))
    };
    add(ABOUT, &(serde_json::to_string_pretty(&about).map_err(|e| e.to_string())? + "\n"))?;
    for (rel, text) in &files {
        add(&format!("{}{}", SPACE, rel), text)?;
    }
    add(PROPOSALS, &lines(&carried)?)?;
    add(CHANGES, &lines(&changes)?)?;
    let bytes = tar.into_inner().map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limits.file {
        return Err(format!("this space is {} MB as one file, and a file holds at most {} MB", bytes.len() as u64 / MB, limits.file / MB));
    }
    // never a file that can't be loaded again
    unpack(&bytes[..], limits).map_err(|e| format!("this space can't go into one file: {}", e))?;
    Ok((bytes, out))
}

fn lines<T: Serialize>(list: &[T]) -> Result<String, String> {
    let mut s = String::new();
    for x in list {
        s.push_str(&serde_json::to_string(x).map_err(|e| e.to_string())?);
        s.push('\n');
    }
    Ok(s)
}

fn first_errors(report: &crate::validate::Report) -> String {
    report.errors().iter().take(3).map(|d| format!("{} {}", d.code, d.message)).collect::<Vec<_>>().join("; ")
}

/// The YAML files the loader reads, as written; without `include_private`, as anyone may read them.
fn space_files(now: &crate::spaces::Loaded, include_private: bool, notes: &mut Vec<String>) -> Result<Vec<(String, String)>, String> {
    let mut files: Vec<(String, String)> = Vec::new();
    for rel in crate::store::folder::list(&now.dir).map_err(|e| e.to_string())? {
        let text = crate::store::read(&now.dir, &rel).map_err(|e| format!("reading {}: {}", rel, e))?;
        if !text.trim().is_empty() {
            files.push((rel, text));
        }
    }
    let set = now.private_set();
    if include_private || set.is_empty() && !files.iter().any(|(f, _)| crate::private::under_private(f)) {
        return Ok(files);
    }
    // a private definition in a shared file: the file can't go without it, and can't be cut without
    // losing its comments and layout, so the person decides (as Push)
    let keyed = crate::private::keyed_pushed(set);
    if !keyed.is_empty() {
        let mut said: Vec<String> = keyed.iter().take(5).map(|(i, e)| format!("{} holds a private definition ({})", e.file, i.words())).collect();
        if keyed.len() > 5 {
            said.push(format!("and {} more", keyed.len() - 5));
        }
        return Err(format!("{}: move the file to private/, or add --include-private", said.join("; ")));
    }
    let all = files.len();
    files.retain(|(f, _)| !crate::private::under_private(f));
    let left = all - files.len();
    if left > 0 {
        notes.push(format!("Left out, private: {} under private/. Add --include-private to write {}.", count(left, "file"), if left == 1 { "it" } else { "them" }));
    }
    let scrub = now.scrub();
    let names = defined_names(set);
    let mut masked = 0;
    for (rel, text) in files.iter_mut() {
        let stuck = |why: &str| format!("{} names a private definition {}: change it there, or add --include-private", rel, why);
        if *rel == trust::FILE {
            // a grade left behind by a definition that moved to private/
            let book = trust::parse(text)?;
            let (shared, private) = trust::split_private(&now.ont, &book);
            if !trust::is_empty(&private) {
                *text = trust::render(&shared);
            }
        }
        if scrub.generated(rel) != *rel {
            return Err(stuck("in its own path"));
        }
        match mask(scrub, &names, text) {
            Ok(None) => {}
            Ok(Some(m)) => {
                *text = m;
                masked += 1;
            }
            Err(why) => return Err(stuck(&why)),
        }
    }
    // what is left is a space of its own (E041 asks it of the files; asked again of the masked texts)
    let mut ov: Overrides = crate::store::folder::list(&now.dir).map_err(|e| e.to_string())?.into_iter().filter(|f| crate::private::under_private(f)).map(|f| (f, None)).collect();
    ov.extend(files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))));
    let (_, report) = edit::check_many(&now.dir, &ov).map_err(|e| format!("{:#}", e))?;
    if !report.ok() {
        return Err(format!("without its private definitions this space has {}: {}. Add --include-private, or fix {}", count(report.errors().len(), "error"), first_errors(&report), if report.errors().len() == 1 { "it" } else { "them" }));
    }
    if masked > 0 {
        notes.push(format!("A private name in the text or a comment of {} reads (private).", count(masked, "file")));
        let moved = |r: &crate::validate::Report| r.diags.iter().filter(|d| d.code == "W113").count();
        let lost = moved(&report).saturating_sub(moved(&now.report));
        if lost > 0 {
            notes.push(format!("{} no longer {} its text because of that, so a person has to accept it again.", count(lost, "grade"), if lost == 1 { "matches" } else { "match" }));
        }
    }
    Ok(files)
}

/// The names private definitions are written by, where one stands alone in a file: a reference.
fn defined_names(set: &PrivateSet) -> HashSet<String> {
    set.iter().filter(|(i, _)| matches!(i.kind, Kind::Entity | Kind::Action | Kind::Metric | Kind::Function | Kind::Source | Kind::Guardrail | Kind::FieldSet | Kind::Area)).map(|(i, _)| i.name.clone()).collect()
}

/// A YAML file's value as the exports read one.
fn value(text: &str) -> Option<Json> {
    serde_yaml::from_str::<serde_yaml::Value>(text).ok().and_then(|v| serde_json::to_value(v).ok())
}

/// `text` with each private name in its prose and its comments read as `(private)`, the rest byte
/// for byte; `None` when there is none. The prose is what the other exports mask
/// (`Scrub::export_json`): a rule, a key, an enum's value or a row stays as written, since
/// `(private)` there would be another rule. An error, in words, when the text can't be brought to
/// exactly that: a name that shares its line with one that must stay, or runs over two lines.
fn mask(scrub: &Scrub, names: &HashSet<String>, text: &str) -> Result<Option<String>, String> {
    let was = value(text).ok_or("and could not be read")?;
    if let Some(n) = refers(&was, names, false) {
        return Err(format!("where it can't be masked ({})", n));
    }
    if scrub.generated(text) == text && !comments(text).iter().any(|c| scrub.generated(c) != *c) {
        // a name over two lines of prose is one name once the lines are read
        return if scrub.export_json(was.clone()) == was { Ok(None) } else { Err("over two lines".into()) };
    }
    let want = scrub.export_json(was.clone());
    let mut out: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mut tries = 0;
    for i in 0..out.len() {
        let line = out[i].clone();
        if scrub.generated(&line) == line {
            continue;
        }
        // the whole line; else only a comment at its end
        let mut ways = vec![scrub.text(&line), scrub.generated(&line)];
        for (at, _) in line.match_indices('#') {
            ways.push(format!("{}{}", &line[..at], scrub.generated(&line[at..])));
        }
        for way in ways {
            if way == line {
                continue;
            }
            tries += 1;
            if tries > 5000 {
                return Err("in too many places to mask".into());
            }
            out[i] = way;
            if value(&out.join("\n")).is_some_and(|v| prose_only(&was, &v, false)) {
                break;
            }
            out[i] = line.clone();
        }
    }
    let text = out.join("\n");
    if value(&text).as_ref() != Some(&want) {
        return Err("beside text that must stay as it is, or over two lines".into());
    }
    if comments(&text).iter().any(|c| scrub.generated(c) != *c) {
        return Err("in a comment that can't be masked".into());
    }
    Ok(Some(text))
}

/// Whether two readings of a file differ in prose alone.
fn prose_only(a: &Json, b: &Json, prose: bool) -> bool {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            let rule = x.contains_key("rule");
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| prose_only(v, w, k != "instances" && (prose || crate::private::PROSE_KEYS.contains(&k.as_str()) || (rule && k == "name")))))
        }
        (Json::Array(x), Json::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| prose_only(v, w, prose)),
        (Json::String(_), Json::String(_)) if prose => true,
        _ => a == b,
    }
}

/// The first private definition's name that stands alone outside prose: a reference to it.
fn refers(j: &Json, names: &HashSet<String>, prose: bool) -> Option<String> {
    match j {
        Json::String(s) if !prose => names.get(s.trim()).cloned(),
        Json::Array(a) => a.iter().find_map(|x| refers(x, names, prose)),
        Json::Object(o) => o.iter().find_map(|(k, v)| names.get(k.trim()).cloned().or_else(|| refers(v, names, k == "instances" || prose || crate::private::PROSE_KEYS.contains(&k.as_str())))),
        _ => None,
    }
}

/// The comments of a file: each whole-line comment, the ones under each other joined, so a name over
/// two of them is seen too.
fn comments(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for l in text.lines() {
        match l.trim().strip_prefix('#') {
            Some(c) => {
                let c = c.trim_start_matches('#').trim();
                match out.last_mut().filter(|_| open) {
                    Some(last) => *last = format!("{} {}", last, c),
                    None => out.push(c.to_string()),
                }
                open = true;
            }
            None => open = false,
        }
    }
    out
}

/// Whether any text in `j`, a key or a value, names something private.
fn names_private(scrubs: &[&Scrub], j: &Json) -> bool {
    let hit = |s: &str| scrubs.iter().any(|k| k.generated(s) != s);
    match j {
        Json::String(s) => hit(s),
        Json::Array(a) => a.iter().any(|x| names_private(scrubs, x)),
        Json::Object(o) => o.iter().any(|(k, v)| hit(k) || names_private(scrubs, v)),
        _ => false,
    }
}

/// The proposals still waiting, oldest first, each as it would be made today.
fn waiting(now: &crate::spaces::Loaded, include_private: bool, limits: &Limits, notes: &mut Vec<String>) -> Vec<Carried> {
    let (mut private, mut stale, mut large) = (0, 0, 0);
    let mut out = Vec::new();
    for p in proposals::list(&now.dir).into_iter().rev().filter(|p| p.status == "pending") {
        let Some((c, files)) = carried(now, &p) else {
            stale += 1;
            continue;
        };
        if !include_private && touches_private(now, &c, &files) {
            private += 1;
            continue;
        }
        if out.len() >= limits.proposals || serde_json::to_string(&c).map_or(true, |s| s.len() > limits.proposal) {
            large += 1;
            continue;
        }
        out.push(c);
    }
    if private > 0 {
        notes.push(format!("Left out, private: {}. Add --include-private to write {}.", count(private, "proposal"), if private == 1 { "it" } else { "them" }));
    }
    if stale > 0 {
        notes.push(format!("Left out: {} that no longer {} the space as it is.", count(stale, "proposal"), if stale == 1 { "fits" } else { "fit" }));
    }
    if large > 0 {
        notes.push(format!("Left out: {} past what one file holds ({} proposals of {} MB each).", count(large, "proposal"), limits.proposals, limits.proposal as u64 / MB));
    }
    out
}

/// One proposal as the file carries it, and the files it would write today; `None` when it no longer
/// applies.
fn carried(now: &crate::spaces::Loaded, p: &proposals::Proposal) -> Option<(Carried, Vec<(String, String)>)> {
    let base = Carried { reason: p.reason.clone(), from: p.via.clone(), ..Default::default() };
    if let Some(c) = &p.check {
        // a check of a definition that changed since says nothing about the one the file carries
        let (kind, name) = edit::find_graded(&now.ont, trust::Kind::parse(&c.kind), &c.name).ok()?;
        let today = trust::things(&now.ont, kind).get(&name).map(trust::fingerprint)?;
        return (today == c.of).then(|| (Carried { check: Some(CarriedCheck { kind: c.kind.clone(), name: c.name.clone(), against: c.against.clone(), note: c.note.clone() }), ..base }, vec![]));
    }
    let files = match review::prepare(&now.ont, p) {
        review::Prepared::Fresh { files, .. } | review::Prepared::Replayed { files, .. } => files,
        review::Prepared::Stale { .. } => return None,
    };
    let c = match (&p.run, &p.replay) {
        (Some(run), _) => {
            let claims: Vec<&proposals::RunClaim> = run.claims.iter().filter(|c| !run.left_out.contains(&c.n)).collect();
            Carried { ops: claims.iter().map(|c| unowned(&c.op)).collect(), run: Some(CarriedRun { name: run.name.clone(), at: run.at.clone(), by: run.by.clone(), steps: claims.iter().map(|c| c.steps.iter().map(|s| s.n).collect()).collect() }), ..base }
        }
        (None, Some(proposals::Replay::Ops { ops })) if p.accepted_groups.is_empty() => Carried { ops: ops.iter().map(unowned).collect(), ..base },
        // whole files: but for the two that only Lorefile writes
        _ => Carried { files: files.iter().filter(|(f, _)| !edit::is_trust_file(f) && !edit::is_people_file(f)).map(|(f, t)| CarriedFile { path: f.clone(), content: t.clone() }).collect(), ..base },
    };
    Some((c, files))
}

/// An op without what only Lorefile writes on a decision (who confirmed it, when): the tool that
/// makes the proposal again refuses those from anyone.
fn unowned(op: &Json) -> Json {
    let mut op = op.clone();
    let clean = |d: &mut Json| {
        if let Some(x) = d.get_mut("extra").and_then(|x| x.as_object_mut()) {
            x.retain(|k, _| !crate::decisions::OWNED_EXTRA.contains(&k.trim()));
            if x.is_empty() {
                d.as_object_mut().map(|o| o.remove("extra"));
            }
        }
    };
    match op.get_mut("decided") {
        Some(Json::Array(ds)) => ds.iter_mut().for_each(clean),
        Some(d) => clean(d),
        None => {}
    }
    op
}

/// Whether a proposal touches, names or would make a private definition.
fn touches_private(now: &crate::spaces::Loaded, c: &Carried, files: &[(String, String)]) -> bool {
    let set = now.private_set();
    if files.iter().any(|(f, _)| crate::private::under_private(f) || !crate::private::in_file(set, f).is_empty()) {
        return true;
    }
    let said = serde_json::to_value(c).unwrap_or_default();
    if names_private(&[now.scrub()], &said) {
        return true;
    }
    !files.is_empty() && crate::private::would_add(&now.dir, set, files)
}

/// The past changes, newest first: the folder's own history, then what an earlier load brought.
fn past_changes(now: &crate::spaces::Loaded, include_private: bool, limits: &Limits, notes: &mut Vec<String>) -> Vec<Change> {
    let mut out = match own_changes(&now.dir, limits.changes) {
        Ok(list) => list,
        Err(why) => {
            notes.push(format!("The past changes are not in the file: {}.", why));
            Vec::new()
        }
    };
    if !include_private && !out.is_empty() {
        // a definition that was private once may be gone from the files and still named in a sentence
        match edit::once_private(&now.dir) {
            Ok(once) => {
                for c in out.iter_mut() {
                    c.text = once.iter().fold(now.scrub().generated(&c.text), |t, n| without(&t, n));
                    c.files = c.files.iter().filter(|f| !crate::private::under_private(f)).map(|f| once.iter().fold(now.scrub().generated(f), |t, n| without(&t, n))).collect();
                }
                if crate::store::is_dir(&now.dir, crate::private::FOLDER.trim_end_matches('/')) {
                    notes.push("A past change may still name something deleted from private/ since: nothing here remembers that name, so it can't be masked.".into());
                }
            }
            Err(why) => {
                out.clear();
                notes.push(format!("The past changes are not in the file: their older versions could not be checked for private definitions ({}).", why.trim_end_matches('.')));
            }
        }
    }
    let mut kept = earlier(&now.dir);
    if !include_private {
        for c in kept.iter_mut() {
            c.text = now.scrub().generated(&c.text);
            c.files = c.files.iter().map(|f| now.scrub().generated(f)).collect();
        }
    }
    out.extend(kept);
    if out.len() > limits.changes {
        notes.push(format!("The newest {} past changes are in the file, of {}.", limits.changes, out.len()));
        out.truncate(limits.changes);
    }
    out.into_iter().map(|c| fit(c, limits.change)).collect()
}

/// The folder's own line of changes, when the repository is the space's or its folder of spaces'.
fn own_changes(dir: &Path, limit: usize) -> Result<Vec<Change>, String> {
    let here = edit::canon(dir);
    let Some(repo) = edit::git_root(dir).map_err(|_| "git did not answer".to_string())? else { return Ok(Vec::new()) };
    if repo != here && here.parent() != Some(repo.as_path()) {
        return Err("this space lives inside another project's repository, whose history is not only its own".into());
    }
    let h = crate::history::current();
    let ask = crate::history::LogAsk { first_parent: true, merge_files: true, limit: Some(limit), names: true, ..Default::default() };
    let log = |ask: &crate::history::LogAsk| match h.log(&repo, ask, crate::history::How::Plain) {
        Err(e) if e.contains("does not have any commits") => Ok(Vec::new()),
        r => r,
    };
    let mine = log(&crate::history::LogAsk { scope: Some(&here), ..ask.clone() })?;
    let inside = |f: &String| repo.join(f).strip_prefix(&here).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
    // in a folder of spaces, a change that touched another space too may say what that one did
    let shared: HashSet<String> = if repo == here { HashSet::new() } else { log(&crate::history::LogAsk { limit: None, ..ask.clone() })?.into_iter().filter(|e| e.files.iter().any(|f| inside(f).is_none())).map(|e| e.id).collect() };
    Ok(mine
        .into_iter()
        .map(|e| {
            let files: Vec<String> = e.files.iter().filter_map(inside).collect();
            let text = if shared.contains(&e.id) { format!("Changed {} here, and other spaces", count(files.len(), "file")) } else { e.subject.trim().to_string() };
            Change { at: e.at, who: e.author.trim().to_string(), text, files }
        })
        .collect())
}

/// `text` with the whole word `name`, in any case, read as `(private)`.
fn without(text: &str, name: &str) -> String {
    match regex::Regex::new(&format!(r"(?i)(^|[^\p{{L}}\p{{N}}_]){}($|[^\p{{L}}\p{{N}}_])", regex::escape(name))) {
        // twice: two names side by side share the space between them
        Ok(re) => re.replace_all(&re.replace_all(text, "${1}(private)${2}"), "${1}(private)${2}").into_owned(),
        Err(_) => text.to_string(),
    }
}

/// A change within its limit: its sentence and its files cut, never the line.
fn fit(mut c: Change, limit: usize) -> Change {
    c.who = clean(&c.who, 120);
    c.text = clean(&c.text, 300);
    c.files.truncate(50);
    while !c.files.is_empty() && serde_json::to_string(&c).map_or(0, |s| s.len()) > limit {
        c.files.pop();
    }
    c
}

/// One line of at most `max` characters, with nothing a terminal or a page would act on.
fn clean(s: &str, max: usize) -> String {
    s.chars().map(|c| if c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c) { ' ' } else { c }).take(max).collect::<String>().trim().to_string()
}

/// The past changes a loaded space keeps to read, newest first.
pub fn earlier(dir: &Path) -> Vec<Change> {
    std::fs::read_to_string(dir.join(".lorefile").join(EARLIER)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A file read and checked, nothing written yet.
#[derive(Debug, Default)]
struct Packed {
    space: String,
    files: Vec<(String, String)>,
    proposals: Vec<Carried>,
    /// Proposals that are not ones this version writes.
    unread: usize,
    changes: Vec<Change>,
}

/// A name from the file as a message may print it.
fn shown(name: &str) -> String {
    let s: String = name.chars().take(120).flat_map(|c| c.escape_debug()).collect();
    if name.chars().count() > 120 { format!("{}…", s) } else { s }
}

/// What a computer Lorefile runs on can't hold under this name, or would hold under another.
fn unportable(rel: &str) -> Option<&'static str> {
    for part in rel.split('/') {
        if part.ends_with('.') || part.ends_with(' ') || part.starts_with(' ') {
            return Some("a name that begins or ends with a space, or ends with a dot");
        }
        if part.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\')) {
            return Some("a name with a character Windows can't hold");
        }
        let stem = part.split('.').next().unwrap_or("").trim().to_ascii_lowercase();
        let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
        if device {
            return Some("a name Windows keeps for a device");
        }
    }
    None
}

/// Read a file's entries into memory and check each: only what this module writes, within `limits`.
fn unpack(from: impl Read, limits: &Limits) -> Result<Packed, String> {
    let bad = |e: std::io::Error| format!("it is not a file `lorefile export --to` wrote ({})", shown(&e.to_string()));
    // one byte past the limit: a file that grew while it was read is seen
    let mut ar = tar::Archive::new(from.take(limits.file + 1));
    let mut out = Packed::default();
    let mut about: Option<About> = None;
    let (mut seen, mut folded): (BTreeSet<String>, HashSet<String>) = Default::default();
    let mut total = 0u64;
    for (n, item) in ar.entries().map_err(bad)?.enumerate() {
        let mut e = item.map_err(bad)?;
        if n >= limits.entries {
            return Err(format!("it holds more than {} files", limits.entries));
        }
        let name = String::from_utf8(e.path_bytes().into_owned()).map_err(|_| "it holds a name that is not text".to_string())?;
        let kind = e.header().entry_type();
        if !kind.is_file() {
            let what = if kind.is_symlink() || kind.is_hard_link() { "a link" } else if kind.is_dir() { "a folder" } else { "not a plain file" };
            return Err(format!("{} is {}; only plain files are read", shown(&name), what));
        }
        if name.split('/').any(|p| p == "..") {
            return Err(format!("{} is a path with .. in it", shown(&name)));
        }
        let rel = name.strip_prefix(SPACE);
        let max = match (name.as_str(), rel) {
            (ABOUT, _) => 64 * 1024,
            (_, Some(_)) => limits.yaml,
            (PROPOSALS | CHANGES, _) => limits.file,
            _ => return Err(format!("{} is not something a space's file holds", shown(&name))),
        };
        if (n == 0) != (name == ABOUT) {
            return Err(format!("it does not begin with one {}", ABOUT));
        }
        if let Some(rel) = rel {
            // the path a save would write, spelled as a save spells it
            match edit::safe_rel_path(rel) {
                Ok(safe) if safe == rel && !rel.split('/').any(|p| p == "data" || p == "target") => {}
                Ok(_) => return Err(format!("{} is not a path of a space's file", shown(&name))),
                Err(why) => return Err(format!("{}: {}", shown(&name), shown(&why))),
            }
            if let Some(why) = unportable(rel) {
                return Err(format!("{} is {}", shown(&name), why));
            }
        }
        if !seen.insert(name.clone()) {
            return Err(format!("{} is in it twice", shown(&name)));
        }
        if !folded.insert(name.to_lowercase()) {
            return Err(format!("{} is in it twice, but for upper and lower case", shown(&name)));
        }
        let mut bytes = Vec::new();
        e.by_ref().take(max + 1).read_to_end(&mut bytes).map_err(bad)?;
        total += bytes.len() as u64;
        if bytes.len() as u64 > max || total > limits.file {
            return Err(format!("{} is larger than a space's file may be", shown(&name)));
        }
        let text = String::from_utf8(bytes).map_err(|_| format!("{} is not text", shown(&name)))?;
        match rel {
            Some(rel) => out.files.push((rel.to_string(), text)),
            None if name == ABOUT => about = Some(read_about(&text)?),
            None => {
                let (what, most, long) = if name == PROPOSALS { ("proposals", limits.proposals, limits.proposal) } else { ("past changes", limits.changes, limits.change) };
                let rows: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                if rows.len() > most {
                    return Err(format!("it holds more than {} {}", most, what));
                }
                if rows.iter().any(|l| l.len() > long) {
                    return Err(format!("one of its {} is longer than {} bytes", what, long));
                }
                for row in rows {
                    if name == PROPOSALS {
                        match serde_json::from_str::<Carried>(row) {
                            Ok(c) => out.proposals.push(c),
                            Err(_) => out.unread += 1,
                        }
                    } else if let Ok(c) = serde_json::from_str::<Change>(row) {
                        // a date that is none is left blank; the rest is text to read
                        let at = chrono::DateTime::parse_from_rfc3339(c.at.trim()).map(|_| c.at.trim().to_string()).unwrap_or_default();
                        out.changes.push(fit(Change { at, files: c.files.iter().map(|f| clean(f, 200)).collect(), ..c }, limits.change));
                    }
                }
            }
        }
    }
    let Some(about) = about else { return Err("it is empty".into()) };
    if !out.files.iter().any(|(f, _)| f == "ontology.yaml" || f == "ontology.yml") {
        return Err("it holds no ontology.yaml".into());
    }
    out.space = clean(&about.space, 80);
    Ok(out)
}

fn read_about(text: &str) -> Result<About, String> {
    let not = || format!("its {} does not read", ABOUT);
    let j: Json = serde_json::from_str(text).map_err(|_| not())?;
    // the version first, and alone: a newer file may say the rest another way
    match j.get("lorefile_file").and_then(|v| v.as_u64()) {
        Some(VERSION) => {}
        Some(v) if v > VERSION => return Err(format!("it was written by a newer Lorefile (file version {}; this copy reads {})", v, VERSION)),
        _ => return Err(not()),
    }
    let about: About = serde_json::from_value(j).map_err(|_| not())?;
    if about.format > crate::schema::FORMAT {
        return Err(format!("its space is format {}, which needs a newer Lorefile (this copy reads {})", about.format, crate::schema::FORMAT));
    }
    Ok(about)
}

/// Load the file `from` into `into`, a folder that is new or empty, as `by` (`person via CLI`).
/// Refused whole, with the folder as it was, unless every entry is in order and the space compiles.
pub fn load(from: &Path, into: &Path, keep_grades: bool, by: &str) -> Result<Loaded, String> {
    load_within(from, into, keep_grades, by, &LIMITS)
}

fn load_within(from: &Path, into: &Path, keep_grades: bool, by: &str, limits: &Limits) -> Result<Loaded, String> {
    let name = from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let f = std::fs::File::open(from).map_err(|e| format!("reading {}: {}", from.display(), e))?;
    let meta = f.metadata().map_err(|e| format!("reading {}: {}", from.display(), e))?;
    let refuse = |why: String| format!("{} is refused: {}. Nothing was written.", name, why.trim_end_matches('.'));
    if !meta.is_file() {
        return Err(refuse("it is not a file".into()));
    }
    if meta.len() > limits.file {
        return Err(refuse(format!("it is larger than {} MB", limits.file / MB)));
    }
    let mut packed = unpack(std::io::BufReader::new(f), limits).map_err(refuse)?;
    let mut out = Loaded { space: packed.space.clone(), ..Default::default() };

    // who stands behind what, and who is who: anyone can type that into a file
    if !keep_grades {
        let all = packed.files.len();
        packed.files.retain(|(f, _)| !edit::is_trust_file(f) && !edit::is_people_file(f));
        if packed.files.len() < all {
            out.notes.push("Nobody here has approved these definitions yet: the grades and the people list in the file were not loaded (--keep-grades, only for your own export).".into());
        }
    }

    let existed = match std::fs::read_dir(into) {
        Ok(mut d) => {
            if into.join("ontology.yaml").exists() || into.join("ontology.yml").exists() {
                return Err(format!("{} holds a space already; load into a new or empty folder", into.display()));
            }
            if d.next().is_some() {
                return Err(format!("{} is not empty; load into a new or empty folder", into.display()));
            }
            true
        }
        Err(_) if std::fs::symlink_metadata(into).is_ok() => return Err(format!("{} is not a folder; load into a new or empty folder", into.display())),
        Err(_) => false,
    };
    std::fs::create_dir_all(into).map_err(|e| format!("could not make {}: {}", into.display(), e))?;
    // beside other spaces in one repository, the load ends in a commit there: a file it can't commit
    // is refused before anything is written, as by every save (0.4.6 lane F)
    let spaces_root = into.parent().unwrap_or(Path::new("."));
    if edit::owns_history(into, spaces_root) == Some(true) {
        let will: Vec<PathBuf> = packed.files.iter().filter_map(|(f, _)| edit::resolve_in_root(into, f).ok()).collect();
        if let Some(why) = edit::commit_refused(into, &will, false) {
            undo(into, existed);
            return Err(format!("{} was not loaded: {}", name, why));
        }
    }
    if let Err(why) = save(into, &packed.files, &packed.space, &name, by) {
        undo(into, existed);
        return Err(why);
    }
    out.files = packed.files.len();

    if !packed.changes.is_empty() {
        let kept = lines(&packed.changes).and_then(|t| std::fs::write(crate::spaces::lorefile_dir(into).join(EARLIER), t).map_err(|e| e.to_string()));
        match kept {
            Ok(()) => out.changes = packed.changes.len(),
            Err(e) => out.notes.push(format!("The past changes could not be kept: {}.", e)),
        }
    }
    out.history = edit::init_space_with(into, spaces_root, by, &format!("Loaded {} from {}", packed.space, name));
    // event: space_changed, from the save (edit::apply_files)
    proposals::log(into, by, &format!("loaded the space from {} ({})", name, count(out.files, "file")), "ontology.yaml");

    let mut left = packed.unread;
    if !packed.proposals.is_empty() {
        let l = crate::spaces::Loaded::open(into, false).map_err(|e| format!("{:#}", e))?;
        for c in &packed.proposals {
            if queue(&l, c) {
                out.proposals += 1;
            } else {
                left += 1;
            }
        }
    }
    if left > 0 {
        out.notes.push(format!("Left out: {} that {} not apply to this space.", count(left, "proposal"), if left == 1 { "does" } else { "do" }));
    }
    Ok(out)
}

/// The space's files through the save gate, as one change; then the folder holds exactly them.
fn save(into: &Path, files: &[(String, String)], space: &str, name: &str, by: &str) -> Result<(), String> {
    let set: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
    let cfg = edit::EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Never, git_silent: false, own: false };
    let summary = format!("Loaded {} from {}", space, name);
    // `keep_grades`: the gate stamps nothing, so loading a definition is never accepting it
    let note = edit::Note { via: by, summary: &summary, keep_grades: true, ..Default::default() };
    let out = edit::apply_files(into, cfg, &crate::validate::Report::default(), &set, &note, Some(("space", space)));
    if let Some(why) = out.refused {
        return Err(format!("{} was not loaded: {}", name, why));
    }
    if !out.written {
        let errors: Vec<String> = out.diagnostics.iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| format!("{} {}", d.code, d.message)).collect();
        return Err(format!("the space in {} has {}, so it was not loaded: {}", name, count(errors.len(), "error"), errors.iter().take(3).cloned().collect::<Vec<_>>().join("; ")));
    }
    // a disk that takes two names for one (an accent written two ways) would hold one file of the two
    let held = crate::store::folder::list(into).map_err(|e| e.to_string())?;
    if held.len() != files.len() || files.iter().any(|(f, t)| std::fs::read_to_string(into.join(f)).ok().as_deref() != Some(t)) {
        return Err(format!("{} was not loaded: this disk does not keep all of its files apart", name));
    }
    Ok(())
}

/// The folder as it was before a load that failed: gone, or empty.
fn undo(into: &Path, existed: bool) {
    if !existed {
        let _ = std::fs::remove_dir_all(into);
        return;
    }
    for e in std::fs::read_dir(into).into_iter().flatten().flatten() {
        let _ = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
    }
}

/// Make one carried proposal again, by the tool an agent calls and with edits off: whatever guards an
/// agent's proposal guards this one, and it waits for a person. False when the tool refuses it.
fn queue(l: &crate::spaces::Loaded, c: &Carried) -> bool {
    let reason = c.reason.as_str();
    let (tool, args) = match (&c.check, c.ops.is_empty(), c.files.as_slice()) {
        (Some(k), true, []) => ("propose_patch", json!({ "op": "record_check", "kind": k.kind, "name": k.name, "against": k.against, "note": k.note, "reason": reason })),
        (None, false, []) => ("propose_patch", json!({ "ops": c.ops, "reason": reason })),
        (None, true, [one]) => ("propose_change", json!({ "file": one.path, "content": one.content, "reason": reason })),
        (None, true, [_, ..]) => ("propose_bundle", json!({ "files": c.files, "reason": reason })),
        _ => return false,
    };
    let server = crate::mcp::Server::with_data(&l.ont, l.data()).with_via(&sender(&c.from)).with_whole(true);
    let said = server.call_tool(tool, &args);
    if said["isError"] == json!(true) {
        return false;
    }
    let Some(id) = said["content"][0]["text"].as_str().and_then(|t| serde_json::from_str::<Json>(t).ok()).and_then(|j| j["queued"].as_str().map(str::to_string)) else { return false };
    if let Some(run) = &c.run {
        as_run(l, &id, run);
    }
    true
}

/// A proposal that came from a run stays one, so each decision in it is signed by the person who
/// accepts it. Its claims are the ops the tool took, said in Lorefile's words; the file gives only the
/// run's name and day, whom it was for, and the step numbers. Nobody here said yes to any of it, and
/// each decision says so, as a run's does: an agent reported it, confirmed nowhere.
fn as_run(l: &crate::spaces::Loaded, id: &str, run: &CarriedRun) {
    let Some(mut p) = proposals::get(&l.dir, id) else { return };
    let Some(proposals::Replay::Ops { ops }) = &p.replay else { return };
    let mut ops = ops.clone();
    for d in ops.iter_mut().filter_map(|op| op.get_mut("decided")).flat_map(|d| if d.is_array() { d.as_array_mut().unwrap().iter_mut().collect() } else { vec![d] }) {
        if let Some(d) = d.as_object_mut() {
            let mut extra = d.get("extra").and_then(|x| x.as_object()).cloned().unwrap_or_default();
            extra.insert("confirmed_in".into(), json!("none"));
            extra.insert("reported_by".into(), json!("agent"));
            d.insert("extra".into(), Json::Object(extra));
        }
    }
    // the texts it shows are the ones its Accept would write
    if let Ok(plan) = crate::patch::plan_many(&l.ont, &ops) {
        for (f, text) in plan.files {
            if p.file == f {
                p.content = text.clone();
            }
            if let Some(part) = p.files.iter_mut().find(|x| x.file == f) {
                part.content = text;
            }
        }
        p.replay = Some(proposals::Replay::Ops { ops: ops.clone() });
    }
    let by = clean(&run.by, 80);
    let claims = ops.iter().enumerate().map(|(i, op)| proposals::RunClaim {
        n: i + 1,
        saves: crate::run::saves(op),
        op: op.clone(),
        steps: run.steps.get(i).into_iter().flatten().take(20).map(|n| proposals::RunStep { n: *n, action: "(not in the file)".into(), result: "The step's text stayed where the run was saved.".into() }).collect(),
        ..Default::default()
    });
    p.run = Some(proposals::RunRecord { name: clean(&run.name, 80), at: clean(&run.at, 10), by: if by.is_empty() { "a person".into() } else { by }, claims: claims.collect(), ..Default::default() });
    let _ = proposals::save(&l.dir, &p);
}

/// Who a loaded proposal is from: always an agent's name, whoever the file says sent it, and always
/// said to come from a file: `agent via MCP (Claude Code)` is `agent via file (Claude Code)`.
fn sender(from: &str) -> String {
    let (label, _) = crate::mcp::split_via(from);
    let inner = label.rsplit_once('(').map(|(_, i)| i.trim_end_matches(')')).unwrap_or(label);
    let plain: String = inner.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_' | '+')).take(40).collect();
    match crate::mcp::client_name(&json!({ "clientInfo": { "name": plain } })) {
        Some(n) => format!("agent via file ({})", n),
        None => "agent via file".into(),
    }
}

#[cfg(test)]
#[path = "onefile_tests.rs"]
mod tests;
