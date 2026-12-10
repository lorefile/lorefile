//! Sync (#66, 0.4.8): two copies of a space's history that both changed are lined up by replaying
//! what a person already accepted here on top of what the other copy has, and a person is asked
//! only where both changed the same item.
//!
//! Pull stays fast-forward only. Sync, on this copy:
//!
//! 1. fetches the shared copy's branch (`history::net`, the one door to git);
//! 2. when one side is simply ahead, does what Pull or Push does;
//! 3. when both changed, lists this copy's commits since they parted, oldest first, and finds each
//!    one's accepted proposal by its commit: one with ops (`propose_patch`, `learn_file`) is
//!    *replayed*, the others (a page save, a raw file proposal, a text editor's edit) are *carried*
//!    as a three-way merge of their files;
//! 4. names what each side changed, item by item (each definition of the space compiled at each
//!    commit, in `review::compare`'s words, and each decided fact), and stops at an item both
//!    changed until a person keeps one;
//! 5. keeps the old state at `refs/lorefile/sync-backup/<time>`, writes the shared copy's files into
//!    the folder as git holds them (with no compile: that copy's own save gate passed them), moves
//!    the branch there only if it has not moved, replays and carries each of this copy's changes
//!    through the save gate with its original author, date and reason (`Lorefile-Replayed: <old>`),
//!    and pushes, fast-forward. An open draft that began on one of the replaced commits is moved
//!    along with only its own edits; one that clashes stops the sync. Any refusal puts the folder and the branch back as they were; a
//!    sync the computer stopped part way is put back by the next one (`WORKING_REFS`).
//!
//! Never a force push. `.lorefile/` is never sent, and nothing the shared copy has is ever written into
//! it (or into `.git/`), as a link, or still encrypted: here, and in the Pull that a sync is when this
//! copy is only behind (`history::brought`). No read here starts a program the folder names.

use crate::edit::{self, EditConfig, Note, SpaceLock};
use crate::history::{self, Entry, How, LogAsk};
use crate::loader::Overrides;
use crate::ontology::Ontology;
use crate::proposals::{self, Proposal, Replay};
use serde::Serialize;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// Where the old state is kept after a sync moved the branch: one ref per sync, dropped after 30
/// days or by `lorefile sync --forget`.
pub const BACKUP_REFS: &str = "refs/lorefile/sync-backup";

/// While a sync is moving the branch: where it was (`…/from`) and where it was moved to (`…/onto`),
/// and each draft moved along, as it was (`…/was/drafts/sam`) and as it is (`…/now/drafts/sam`).
/// Gone when the sync ends; still there when the computer stopped part way, for the next sync.
const WORKING_REFS: &str = "refs/lorefile/sync-working";

/// How long a sync's backup ref is kept.
const KEEP_DAYS: i64 = 30;

/// The trailer a replayed or carried commit ends with: the commit it was made from.
pub const TRAILER: &str = "Lorefile-Replayed";

/// Which side a person keeps for an item both copies changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    /// This copy's change wins; the other copy's stays in history.
    Ours,
    /// The other copy's change stays; this copy's change to that item is left out.
    Theirs,
    /// A decided fact only: both decisions stay, each with `status: conflict`.
    Both,
}

impl Keep {
    /// `ours`, `theirs` or `both` (`laptop`/`here` and `server`/`there` read as ours and theirs).
    pub fn parse(s: &str) -> Result<Keep, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ours" | "mine" | "here" | "laptop" | "local" => Ok(Keep::Ours),
            "theirs" | "there" | "server" | "remote" | "shared" => Ok(Keep::Theirs),
            "both" => Ok(Keep::Both),
            other => Err(format!("keep `{}`? Say ours, theirs or both", other)),
        }
    }
}

/// What one sync is told.
#[derive(Clone, Copy, Default)]
pub struct Ask<'a> {
    /// A token for an https address, for this call only (needs the built-in).
    pub token: Option<&'a str>,
    /// Only say what a sync would do: fetch, count, list the conflicts; nothing else is written.
    pub status: bool,
    /// The person's answers: an item, as a conflict names it, and the side kept.
    pub keep: &'a [(String, Keep)],
    /// What the person was shown when they answered (`Done::seen`). An answer counts only for that: when
    /// either copy changed since, none does, and the items are asked again as they are now.
    pub seen: Option<&'a str>,
    /// Show private definitions' names and words in the answer (the page's person; `--include-private`).
    pub include_private: bool,
}

/// It never prints the token.
impl std::fmt::Debug for Ask<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ask").field("token", &self.token.map(|_| "(given)")).field("status", &self.status).field("keep", &self.keep).field("seen", &self.seen).field("include_private", &self.include_private).finish()
    }
}

/// One side of a conflict: the change, who made or accepted it, when, and what it says now.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Side {
    pub change: String,
    pub by: String,
    pub at: String,
    pub says: String,
}

/// An item both copies changed, waiting for a person.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Conflict {
    /// What `--keep` takes: `field Invoice.rate`, `decided entity Invoice D-3`, `file README.md`.
    pub item: String,
    pub ours: Side,
    pub theirs: Side,
    /// Keep both is offered: a decided fact with an id.
    pub both: bool,
    /// Keep ours is offered: not for a change (`change 9d49c6a370`) that can't be made again at all.
    pub can_keep_ours: bool,
    /// What else an answer does, in words: a change with no steps to replay is left out whole. Empty
    /// when it decides this item alone.
    pub note: String,
}

/// What a sync did, or with `status`, would do.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Done {
    /// In words, for the person who asked: "Got 1 change from … (…). Replayed 2 of yours on top (…)."
    pub said: String,
    /// The same with counts only, for the activity log and a host's events, which more people read:
    /// a change's own words can name a private definition. Empty when there is nothing to record.
    #[serde(skip)]
    pub line: String,
    pub to_send: usize,
    pub to_get: usize,
    /// The other copy's changes brought in, by their subjects.
    pub got: Vec<String>,
    /// This copy's accepted proposals made again on top.
    pub replayed: Vec<String>,
    /// This copy's other changes, merged in as they were.
    pub carried: Vec<String>,
    /// This copy's accepted proposals the other copy already had in full.
    pub already_there: Vec<String>,
    /// This copy's changes a person left out (Keep theirs).
    pub left_out: Vec<String>,
    /// The open drafts moved along onto the new history (`drafts/sam`), each with its own edits only.
    pub drafts: Vec<String>,
    /// Items both changed, waiting for a person: nothing was written.
    pub conflicts: Vec<Conflict>,
    /// With `conflicts`: what they were read from, the two copies' commits. An answer gives it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
    /// The folder's files changed.
    pub written: bool,
    pub pushed: bool,
    /// Where the state before this sync is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
}

/// Nothing to sync with yet.
const NO_ADDRESS: &str = "nothing to sync with yet: paste an address under Share first";

// ---------------------------------------------------------------------------------------------
// The spaces a repository holds
// ---------------------------------------------------------------------------------------------

fn has_manifest(d: &Path) -> bool {
    d.join("ontology.yaml").is_file() || d.join("ontology.yml").is_file()
}

/// The spaces in `repo`: the repository itself when it is one space, else each folder in it with a
/// manifest (a folder of spaces), and always `root`.
fn spaces_in(repo: &Path, root: &Path) -> Result<Vec<PathBuf>, String> {
    let root = edit::canon(root);
    if has_manifest(repo) && root == repo {
        return Ok(vec![root]);
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(repo).and_then(|rd| rd.map(|e| e.map(|e| e.path())).collect()).map_err(|e| unread(&repo.display().to_string(), &e.to_string()))?;
    let mut out: Vec<PathBuf> = dirs.into_iter().filter(|p| p.is_dir() && !p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true) && has_manifest(p)).map(|p| edit::canon(&p)).collect();
    if has_manifest(repo) {
        out.push(repo.to_path_buf());
    }
    if !out.contains(&root) {
        out.push(root);
    }
    // the deepest first, so a path is matched to the space nearest to it
    out.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Reads: one that fails stops the sync in words. It is never "no such file", "not changed" or "not
// the same", which would ask about a thing both copies have, or write it twice.
// ---------------------------------------------------------------------------------------------

/// Why a sync stopped at a read.
fn unread(what: &str, why: &str) -> String {
    if edit::is_silent(why) {
        return edit::git_silent_save();
    }
    format!("{} could not be read ({}), so sync stopped: try again in a moment", what, why.trim().trim_end_matches('.'))
}

/// Words that name a failed read or write of this computer's, not something wrong with a change.
fn is_unread(why: &str) -> bool {
    why.contains("(os error ")
}

/// A file as the commit `rev` holds it, from the repository's top. `there`: the commit is known to have it,
/// so an empty answer is a failed read too.
fn file_at(repo: &Path, rev: &str, path: &str, there: bool) -> Result<Option<Vec<u8>>, String> {
    let held = history::current().blobs(repo, rev, &[path.to_string()]).map_err(|e| unread(path, &e))?.pop().flatten();
    if there && held.is_none() {
        return Err(unread(path, "git gave nothing for it"));
    }
    Ok(held)
}

/// A file in the folder; `None` when there is none (nothing, or a folder, is there).
fn file_here(full: &Path) -> Result<Option<Vec<u8>>, String> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::read(full) {
        Ok(b) => Ok(Some(b)),
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) || full.is_dir() => Ok(None),
        Err(e) => Err(unread(&full.display().to_string(), &e.to_string())),
    }
}

/// Which space a path (from the repository's top) is in, and its path inside it.
fn space_of(repo: &Path, spaces: &[PathBuf], path: &str) -> Option<(usize, String)> {
    let full = repo.join(path);
    spaces.iter().enumerate().find_map(|(i, s)| full.strip_prefix(s).ok().map(|r| (i, r.to_string_lossy().replace('\\', "/"))))
}

fn is_yaml(rel: &str) -> bool {
    rel.ends_with(".yaml") || rel.ends_with(".yml")
}

/// A space's own words for an item when the repository holds several: `shop: field Order.id`.
fn named(repo: &Path, spaces: &[PathBuf], i: usize, item: &str) -> String {
    if spaces.len() < 2 {
        return item.to_string();
    }
    let name = spaces[i].strip_prefix(repo).ok().map(|p| p.to_string_lossy().replace('\\', "/")).filter(|p| !p.is_empty()).unwrap_or_else(|| "(the top folder)".into());
    format!("{}: {}", name, item)
}

// ---------------------------------------------------------------------------------------------
// Items: what a change touched, by name
// ---------------------------------------------------------------------------------------------

/// A decided fact, as sync keys it: the definition it is on (`entity Invoice`), its file, its id or
/// its words, and the whole of it.
#[derive(Debug, Clone, PartialEq)]
struct Fact {
    on: String,
    file: String,
    id: Option<String>,
    statement: String,
    whole: Json,
}

/// What one change touched: each item with what it says after the change, and the decided facts
/// among them.
#[derive(Debug, Clone, Default)]
struct Items {
    says: BTreeMap<String, String>,
    facts: BTreeMap<String, Fact>,
    /// The definition after the change, whole; none for one taken away.
    whole: BTreeMap<String, Json>,
}

impl Items {
    fn add(&mut self, key: String, says: String) {
        self.says.entry(key).or_insert(says);
    }
}

fn s(v: &Json) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// "description: A bill sent …; owner: Finance": a change's diffs, decided facts left out.
fn diffs_words(c: &Json) -> String {
    c["diffs"].as_array().map(|ds| ds.iter().filter(|d| d["what"] != "decided").map(|d| format!("{}: {}", s(&d["what"]), s(&d["after"]))).collect::<Vec<_>>().join("; ")).unwrap_or_default()
}

/// What `review::compare` says of each thing it lists, under the name sync gives it.
fn compared(before: &Ontology, after: &Ontology) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut add = |k: String, v: String| {
        out.entry(k).or_insert(v);
    };
    for c in crate::review::compare(before, after) {
        let (kind, op, name) = (s(&c["kind"]), s(&c["op"]), s(&c["name"]));
        match op.as_str() {
            "change" => {
                let says = diffs_words(&c);
                // a change of decided facts alone is those facts' items, and one of its fields alone theirs
                if !says.is_empty() || (kind == "area" && c["diffs"].is_null()) {
                    add(format!("{} {}", kind, if name.is_empty() { "order" } else { &name }), if says.is_empty() { s(&c["sentence"]) } else { says });
                }
                for f in c["fields"].as_array().into_iter().flatten() {
                    let says = match s(&f["op"]).as_str() {
                        "add" => format!("added: {}", s(&f["description"])),
                        "remove" => "removed".to_string(),
                        "rename" => {
                            add(format!("field {}.{}", name, s(&f["from"])), format!("renamed to {}", s(&f["name"])));
                            format!("renamed from {}", s(&f["from"]))
                        }
                        _ => diffs_words(f),
                    };
                    add(format!("field {}.{}", name, s(&f["name"])), says);
                }
            }
            "rename" => {
                for f in c["fields"].as_array().into_iter().flatten() {
                    add(format!("field {}.{}", name, s(&f["name"])), if s(&f["op"]) == "remove" { "removed".into() } else { diffs_words(f) });
                }
                add(format!("{} {}", kind, s(&c["from"])), format!("renamed to {}", name));
                add(format!("{} {}", kind, name), format!("renamed from {}", s(&c["from"])));
            }
            "remove" => add(format!("{} {}", kind, name), "removed".into()),
            _ => {
                let says = [&c["description"], &c["sentence"], &c["as_written"]].iter().map(|v| s(v)).find(|t| !t.trim().is_empty()).unwrap_or_else(|| "added".into());
                add(format!("{} {}", kind, name), says);
            }
        }
    }
    out
}

/// Every `decided:` list in a definition, taken out of it: each fact is an item of its own.
fn take_facts(v: &mut Json, out: &mut Vec<Json>) {
    let is_fact = |d: &Json| d.get("statement").is_some_and(|x| x.is_string()) && d.get("by").is_some();
    match v {
        Json::Object(m) => {
            if m.get("decided").and_then(|d| d.as_array()).is_some_and(|ds| ds.iter().all(is_fact)) {
                if let Some(Json::Array(ds)) = m.remove("decided") {
                    out.extend(ds);
                }
            }
            for child in m.values_mut() {
                take_facts(child, out);
            }
        }
        Json::Array(xs) => xs.iter_mut().for_each(|x| take_facts(x, out)),
        _ => {}
    }
}

/// Every definition of a space by the name sync gives it, whole (so a change `review::compare` has
/// no words for, a `private:` or a review date, is still seen), without its decided facts; and those
/// facts. Which file holds a definition, and the space's format number, are no part of it.
fn definitions(ont: &Ontology) -> (BTreeMap<String, Json>, BTreeMap<String, Fact>) {
    let mut defs = BTreeMap::new();
    let mut facts = BTreeMap::new();
    let mut put = |item: String, file: &str, v: Json, without: &[&str]| {
        let mut v = v;
        if let Some(m) = v.as_object_mut() {
            for k in without.iter().chain(&["file"]) {
                m.remove(*k);
            }
        }
        let mut found = Vec::new();
        take_facts(&mut v, &mut found);
        for d in found {
            let (id, statement) = (d["id"].as_str().map(|i| i.trim().to_string()), s(&d["statement"]).trim().to_string());
            let key = match &id {
                Some(id) => format!("decided {} {}", item, id),
                None => format!("decided {}: {}", item, statement),
            };
            facts.insert(key, Fact { on: item.clone(), file: file.to_string(), id, statement, whole: d });
        }
        defs.insert(item, v);
    };
    for t in ont.types.values() {
        put(format!("entity {}", t.name), &t.file, json!(t), &["properties", "relationships"]);
        for (n, p) in t.own_properties() {
            put(format!("field {}.{}", t.name, n), &t.file, json!(p.normalize()), &[]);
        }
    }
    for r in &ont.relationships {
        put(format!("link {}", r.qualified()), &r.file, json!(r), &[]);
    }
    for m in ont.metrics.values() {
        put(format!("metric {}", m.name), &m.file, json!(m), &[]);
    }
    for c in ont.constraints.values() {
        put(format!("rule {}", c.id), &c.file, json!(c), &[]);
    }
    for g in &ont.glossary {
        put(format!("word {}", g.term), g.file_or_default(), json!(g), &[]);
    }
    for c in ont.sources.values() {
        put(format!("source {}", c.connection), &c.file, json!(c), &[]);
    }
    for f in ont.functions.values() {
        put(format!("function {}", f.name), &f.file, json!(f), &[]);
    }
    for a in ont.actions.values() {
        put(format!("action {}", a.name), &a.file, json!(a), &[]);
    }
    for (n, f) in &ont.field_sets {
        put(format!("field set {}", n), &f.file, json!(f), &[]);
    }
    // which entities an area lists is each entity's own area (`review::compare` says it there)
    for d in &ont.manifest.domains {
        let mut v = json!(d);
        for sub in v["areas"].as_array_mut().into_iter().flatten().filter_map(|a| a.as_object_mut()) {
            sub.remove("entities");
        }
        put(format!("area {}", d.name), "ontology.yaml", v, &["entities"]);
    }
    if let Json::Object(m) = json!(ont.manifest) {
        for (k, v) in m.into_iter().filter(|(k, _)| k != "areas" && k != "format") {
            put(format!("setting {}", k), "ontology.yaml", v, &[]);
        }
    }
    (defs, facts)
}

/// "private: true; owner: Finance": what differs between two versions of one definition.
fn differs_words(was: &Json, now: &Json) -> String {
    let (Some(a), Some(b)) = (was.as_object(), now.as_object()) else { return now.as_str().map(String::from).unwrap_or_else(|| now.to_string()) };
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).collect();
    let words: Vec<String> = keys
        .into_iter()
        .map(|k| match b.get(k) {
            Some(v) => format!("{}: {}", k, v.as_str().map(String::from).unwrap_or_else(|| v.to_string())),
            None => format!("{}: taken out", k),
        })
        .collect();
    words.join("; ").chars().take(300).collect()
}

/// The items `before` → `after` changed: every definition that is not the same, and every thing
/// `review::compare` lists (an entity that moved to another area), in its words where it has them;
/// and each decided fact added, removed or changed.
fn items(before: &Ontology, after: &Ontology) -> Items {
    let mut out = Items { says: compared(before, after), ..Default::default() };
    let ((was, was_facts), (now, now_facts)) = (definitions(before), definitions(after));
    for k in was.keys().chain(now.keys()) {
        match (was.get(k), now.get(k)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => out.add(k.clone(), differs_words(a, b)),
            (None, _) => out.add(k.clone(), "added".into()),
            (_, None) => out.add(k.clone(), "removed".into()),
        }
    }
    for (k, f) in &now_facts {
        if was_facts.get(k).map(|w| w.whole != f.whole).unwrap_or(true) {
            out.add(k.clone(), f.statement.clone());
            out.facts.insert(k.clone(), f.clone());
        }
    }
    for k in was_facts.keys().filter(|k| !now_facts.contains_key(*k)) {
        out.add(k.clone(), "removed".into());
    }
    out.whole = now.into_iter().chain(now_facts.into_iter().map(|(k, f)| (k, f.whole))).filter(|(k, _)| out.says.contains_key(k)).collect();
    out
}

/// The space as the commit `rev` has it, compiled: the folder (as `head` has it, since sync runs
/// only on a folder whose files are all in history) with each file that differs laid over it. `None` when
/// a file in it is not text, so it doesn't load.
fn space_at(repo: &Path, space: &Path, head: &str, rev: &str) -> Result<Option<Ontology>, String> {
    let h = history::current();
    let scope = space.to_string_lossy().to_string();
    let listed = h.changed(repo, head, rev, &scope, false, How::Plumb).map_err(|e| unread("this space's history", &e))?;
    let mut ov = Overrides::new();
    for (st, path) in listed {
        let Ok(rel) = repo.join(&path).strip_prefix(space).map(|r| r.to_string_lossy().replace('\\', "/")) else { continue };
        if !is_yaml(&rel) {
            continue;
        }
        let text = if st == 'D' { None } else { file_at(repo, rev, &path, true)?.map(|b| String::from_utf8_lossy(&b).into_owned()) };
        ov.insert(rel, text);
    }
    match edit::compile_many(space, &ov) {
        Ok(ont) => Ok(Some(ont)),
        Err(e) if e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData)) => Ok(None),
        Err(e) => Err(unread(&space.display().to_string(), &format!("{:#}", e))),
    }
}

/// What a commit range (`from` → `to`) changed in each space it touched, by item, keyed by name as
/// a person reads it (`shop: field Order.id` when the repository holds several spaces). A space that
/// doesn't compile at one end is named by its changed files instead.
fn range_items(repo: &Path, spaces: &[PathBuf], head: &str, from: &str, to: &str, files: &[(char, String)]) -> Result<Items, String> {
    let mut out = Items::default();
    let touched: BTreeSet<usize> = files.iter().filter_map(|(_, p)| space_of(repo, spaces, p).filter(|(_, rel)| is_yaml(rel)).map(|(i, _)| i)).collect();
    for i in touched {
        let space = &spaces[i];
        match (space_at(repo, space, head, from)?, space_at(repo, space, head, to)?) {
            (Some(b), Some(a)) => {
                let its = items(&b, &a);
                for (k, v) in its.says {
                    out.add(named(repo, spaces, i, &k), v);
                }
                out.whole.extend(its.whole.into_iter().map(|(k, v)| (named(repo, spaces, i, &k), v)));
                for (k, f) in its.facts {
                    out.facts.insert(named(repo, spaces, i, &k), Fact { on: named(repo, spaces, i, &f.on), ..f });
                }
            }
            _ => {
                for (_, p) in files {
                    if let Some((j, rel)) = space_of(repo, spaces, p).filter(|(j, rel)| *j == i && is_yaml(rel)) {
                        out.add(named(repo, spaces, j, &format!("file {}", rel)), "changed (the space does not load at one end, so it is named by its file)".into());
                    }
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// This copy's commits and their records
// ---------------------------------------------------------------------------------------------

/// One of this copy's commits since the two copies parted.
struct Ours {
    entry: Entry,
    /// Its first parent.
    parent: String,
    /// What it changed, from the repository's top.
    files: Vec<(char, String)>,
    /// The space and the accepted proposal it made, with the ops to make it again.
    replay: Option<(usize, Proposal, Replay)>,
    items: Items,
}

/// The accepted proposal a commit made: by its commit, or by the branch a merge names.
fn record_for(entry: &Entry, records: &[Proposal]) -> Option<Proposal> {
    let accepted = |p: &&Proposal| p.status == "accepted";
    records
        .iter()
        .filter(accepted)
        .find(|p| p.commit.as_deref().is_some_and(|c| c.len() >= 7 && entry.id.starts_with(c)))
        .or_else(|| {
            let b = crate::branch::merged_line(&entry.body)?;
            records.iter().filter(accepted).find(|p| p.branch.as_deref() == Some(b.as_str()))
        })
        .cloned()
}

/// The ops that make an accepted proposal again, when its Accept wrote exactly those: never with a
/// person's fixes, a run's re-signed claims, a policy's approvers, groups taken one by one, a check,
/// or an import (each of those wrote more than its ops).
fn replay_of(p: &Proposal) -> Option<Replay> {
    let plain = p.fixes.is_empty() && p.run.is_none() && p.approvals.is_empty() && p.accepted_groups.is_empty() && p.check.is_none() && p.kind != crate::bundle::IMPORT;
    plain.then(|| p.replay.clone()).flatten()
}

/// The commit's message without the merge line an Accept of a branch wrote (a replay is no merge).
fn body_of(entry: &Entry) -> String {
    let merged = crate::branch::merged_line(&entry.body).map(|b| crate::branch::merged_trailer(&b));
    entry.body.lines().filter(|l| Some(l.trim()) != merged.as_deref()).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// "2026-12-09 14:03" from git's ISO date.
fn short_at(at: &str) -> String {
    at.get(..16).map(|t| t.replace('T', " ")).unwrap_or_else(|| at.to_string())
}

/// The commit's author date as seconds and an offset in minutes.
fn when_of(entry: &Entry) -> Option<(i64, i32)> {
    chrono::DateTime::parse_from_rfc3339(&entry.at).ok().map(|d| (d.timestamp(), d.offset().local_minus_utc() / 60))
}

/// Everything sync needs to know when the two copies both changed.
struct Diverged {
    head: String,
    theirs: String,
    ours: Vec<Ours>,
    their_commits: Vec<Entry>,
    /// What the other copy changed since they parted, by item, with the newest commit that did it.
    their_items: Items,
    their_by: BTreeMap<String, Side>,
    /// Items both copies now have the very same way: nothing to ask, and nothing to add twice.
    same: BTreeSet<String>,
}

/// Where the two copies' main lines parted: each side's changes are what came after. `ours` and `theirs`
/// are each side's own commits, oldest first. Git's merge base is not always it: that can be a commit of a
/// branch both copies merged, when one proposal waited on both (a folder copied while it waited, or the
/// same proposal made on both in one second) and was accepted on each. Measured from there the shared copy
/// would not have changed what that proposal changes, so this copy's Accept of it would not be seen as
/// already there.
fn parted(repo: &Path, head: &str, theirs_tip: &str, ours: &[Entry], theirs: &[Entry]) -> Result<String, String> {
    let h = history::current();
    // the newest commit of each main line that the other copy has too; the later of the two, when one
    // copy took in the other's main line with a merge
    let before = |l: &[Entry]| l.first().and_then(|e| e.parents.first()).cloned();
    if let (Some(a), Some(b)) = (before(ours), before(theirs)) {
        if a == b || h.is_ancestor(repo, &b, &a)? {
            return Ok(a);
        }
        if h.is_ancestor(repo, &a, &b)? {
            return Ok(b);
        }
    }
    // each took in the other's, or a line goes back to its first commit
    h.merge_base(repo, head, theirs_tip).map_err(|e| if edit::is_silent(&e) { e } else { "This space and the shared copy share no change at all, so sync cannot line them up. Was the shared copy started from another space?".to_string() })
}

fn classify(repo: &Path, spaces: &[PathBuf], head: &str, theirs: &str) -> Result<Diverged, String> {
    let h = history::current();
    let range = |a: &str, b: &str| -> Result<Vec<Entry>, String> {
        let r = format!("{}..{}", a, b);
        let mut l = h.log(repo, &LogAsk { rev: &r, first_parent: true, ..Default::default() }, How::Plumb)?;
        l.reverse();
        Ok(l)
    };
    let (our_commits, their_commits) = (range(theirs, head)?, range(head, theirs)?);
    let base = parted(repo, head, theirs, &our_commits, &their_commits)?;
    let records: Vec<Vec<Proposal>> = spaces.iter().map(|s| proposals::list_whole(s).map_err(|(f, e)| unread(&f, &e))).collect::<Result<_, _>>()?;
    let mut ours = Vec::new();
    for entry in our_commits {
        let parent = entry.parents.first().cloned().unwrap_or_else(|| base.clone());
        let files = h.changed(repo, &parent, &entry.id, ".", false, How::Plumb)?;
        if files.is_empty() {
            continue;
        }
        let places: BTreeSet<Option<usize>> = files.iter().map(|(_, p)| space_of(repo, spaces, p).filter(|(_, rel)| is_yaml(rel)).map(|(i, _)| i)).collect();
        let replay = match places.iter().collect::<Vec<_>>().as_slice() {
            [Some(i)] => record_for(&entry, &records[*i]).and_then(|p| replay_of(&p).map(|r| (*i, p, r))),
            _ => None,
        };
        let items = range_items(repo, spaces, head, &parent, &entry.id, &files)?;
        ours.push(Ours { entry, parent, files, replay, items });
    }
    let all_theirs = h.changed(repo, &base, theirs, ".", false, How::Plumb)?;
    let their_items = range_items(repo, spaces, head, &base, theirs, &all_theirs)?;
    // who changed each item on the other copy: the newest of its commits that did (asked of the
    // last 30 only; older ones are said as the newest)
    let mut their_by: BTreeMap<String, Side> = BTreeMap::new();
    for e in their_commits.iter().rev().take(30) {
        let parent = e.parents.first().cloned().unwrap_or_else(|| base.clone());
        let files = h.changed(repo, &parent, &e.id, ".", false, How::Plumb)?;
        for k in range_items(repo, spaces, head, &parent, &e.id, &files)?.says.into_keys() {
            their_by.entry(k).or_insert_with(|| Side { change: e.subject.clone(), by: commit_by(e), at: short_at(&e.at), says: String::new() });
        }
    }
    let our_net = range_items(repo, spaces, head, &base, head, &h.changed(repo, &base, head, ".", false, How::Plumb)?)?;
    let same = our_net.says.iter().filter(|(k, says)| their_items.says.get(*k) == Some(says) && their_items.whole.get(*k) == our_net.whole.get(*k)).map(|(k, _)| k.clone()).collect();
    Ok(Diverged { head: head.to_string(), theirs: theirs.to_string(), ours, their_commits, their_items, their_by, same })
}

/// Who a person reads as having made a commit: for an agent's change, the person who committed it
/// (who accepted it), else its author.
fn commit_by(e: &Entry) -> String {
    if crate::trust::Who::of(&e.author) == crate::trust::Who::Agent && !e.committer.trim().is_empty() && crate::trust::Who::of(&e.committer) == crate::trust::Who::Person {
        format!("{} (accepted)", Proposal::who(&e.committer))
    } else {
        e.author.clone()
    }
}

/// Who a person reads as having made one of this copy's changes: the person who accepted it, else
/// as the commit says.
fn our_by(o: &Ours) -> String {
    match &o.replay {
        Some((_, p, _)) => format!("{} (accepted)", Proposal::who(p.accepted_by.as_deref().unwrap_or(""))),
        None => commit_by(&o.entry),
    }
}

/// The name a change that can't be made again at all is asked under.
fn change_item(o: &Ours) -> String {
    format!("change {}", &o.entry.id[..o.entry.id.len().min(10)])
}

/// The name a clash in a file is asked under.
fn file_item(repo: &Path, spaces: &[PathBuf], path: &str) -> String {
    match space_of(repo, spaces, path) {
        Some((i, rel)) => named(repo, spaces, i, &format!("file {}", rel)),
        None => format!("file {}", path),
    }
}

/// Answers of two kinds for one change that has no steps to replay: it is kept or left out whole, so
/// one of them would not be honoured. Said before anything is written.
fn mixed(d: &Diverged, all: &[Conflict], keep: &[(String, Keep)]) -> Result<(), String> {
    for o in d.ours.iter().filter(|o| o.replay.is_none()) {
        let given: Vec<(&str, Keep)> = all.iter().filter(|c| o.items.says.contains_key(&c.item)).filter_map(|c| answer(keep, &c.item).map(|a| (c.item.as_str(), a))).collect();
        if given.iter().any(|(_, a)| *a == Keep::Ours) && given.iter().any(|(_, a)| *a != Keep::Ours) {
            return Err(format!("\"{}\" has no steps to replay, so it is kept or left out whole, and you kept this copy's side of some of it and not of the rest ({}). Give them the same side. Nothing was written.", o.entry.subject, given.iter().map(|(i, _)| *i).collect::<Vec<_>>().join(", ")));
        }
    }
    Ok(())
}

/// The items both copies changed, one conflict per item (this copy's newest change to it).
fn conflicts(d: &Diverged) -> Vec<Conflict> {
    let mut out: BTreeMap<String, Conflict> = BTreeMap::new();
    for o in &d.ours {
        for (k, says) in &o.items.says {
            let Some(theirs_says) = d.their_items.says.get(k).filter(|_| !d.same.contains(k)) else { continue };
            // the same words decided on the same thing on both copies: nothing to ask (the replay
            // leaves this copy's out, as Accept leaves out a claim the space already has)
            if o.replay.is_some() && o.items.facts.get(k).zip(d.their_items.facts.get(k)).is_some_and(|(a, b)| a.statement == b.statement) {
                continue;
            }
            let fallback = d.their_commits.last().map(|e| Side { change: e.subject.clone(), by: commit_by(e), at: short_at(&e.at), says: String::new() }).unwrap_or_default();
            let mut theirs = d.their_by.get(k).cloned().unwrap_or(fallback);
            theirs.says = theirs_says.clone();
            let both = o.items.facts.get(k).is_some_and(|f| f.id.is_some()) && d.their_items.facts.contains_key(k);
            out.insert(k.clone(), Conflict { item: k.clone(), ours: Side { change: o.entry.subject.clone(), by: our_by(o), at: short_at(&o.entry.at), says: says.clone() }, theirs, both, can_keep_ours: true, note: String::new() });
        }
    }
    for c in out.values_mut() {
        let whole: Vec<String> = d.ours.iter().filter(|o| o.replay.is_none() && o.items.says.contains_key(&c.item)).map(|o| format!("\"{}\"", o.entry.subject)).collect();
        if !whole.is_empty() {
            c.note = format!("{} {} no steps to replay, so keeping the shared copy's side leaves all of {} out.", whole.join(" and "), if whole.len() == 1 { "has" } else { "have" }, if whole.len() == 1 { "it" } else { "them" });
        }
    }
    out.into_values().collect()
}

// ---------------------------------------------------------------------------------------------
// Writing a tree into the folder, and putting it back
// ---------------------------------------------------------------------------------------------

/// Whether a folder on the way to `full` (below `top`) is a link: a write there would land elsewhere.
fn through_link(top: &Path, full: &Path) -> bool {
    let mut p = full.parent();
    while let Some(d) = p {
        if d == top || !d.starts_with(top) {
            return false;
        }
        if std::fs::symlink_metadata(d).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            return true;
        }
        p = d.parent();
    }
    false
}

/// Write a file whole; one that is there keeps who may read and run it.
fn write_bytes(full: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("creating {}: {}", parent.display(), e))?;
    }
    edit::write_beside(full, bytes, edit::Perms::AsItWas).map_err(|e| format!("writing {}: {}", full.display(), e))
}

/// `None` takes the file away (one that is gone already is fine).
fn set_file(full: &Path, bytes: Option<&[u8]>) -> Result<(), String> {
    match bytes {
        Some(b) => write_bytes(full, b),
        None => match std::fs::remove_file(full) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("removing {}: {}", full.display(), e)),
            _ => Ok(()),
        },
    }
}

/// The files here that differ from what is committed or are new, from the repository's top. An
/// error when git did not answer: that is never "nothing changed".
fn changed_here(repo: &Path) -> Result<Vec<String>, String> {
    history::current().status(repo, repo).map(|l| l.into_iter().map(|p| p.replace('\\', "/")).collect()).ok_or_else(edit::git_silent_save)
}

/// Which way files are laid: the shared copy's brought in, or this copy's own put back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lay {
    Bring,
    Back,
}

/// Make the folder hold what `to` holds where it now holds what `from` does: each file that differs
/// is written as git keeps it (byte for byte, no filter, no program run), or removed. Nothing is
/// written unless every file can be: a file here that `from` doesn't have (an ignored file, a
/// person's own rows) is never written over or removed, a file changed here and not committed is
/// never lost; and with `Lay::Bring`, nothing of the shared copy's lands in `.lorefile` or `.git`, as a
/// link or a submodule, or still encrypted (`history::brought`, `History::can_lay`). When a write
/// itself fails, the ones before it are put back. `own` are files sync itself wrote, so their state here is nobody's
/// change. Returns the paths, from the repository's top.
fn lay(repo: &Path, spaces: &[PathBuf], from: &str, to: &str, lay: Lay, own: &BTreeSet<String>) -> Result<Vec<String>, String> {
    let h = history::current();
    let listed = match lay {
        Lay::Bring => {
            let listed = history::brought(h, repo, from, to)?;
            // what it takes away or replaces must be something a stopped sync can put back
            let plain = history::plain_files(h, repo, from)?;
            if let Some((_, p)) = listed.iter().find(|(st, p)| *st != 'A' && !plain.contains(p)) {
                return Err(format!("{} is a link or a submodule here, and the shared copy changed it; line the two copies up with git", p));
            }
            let paths = |not: char| -> Vec<String> { listed.iter().filter(|(st, _)| *st != not).map(|(_, p)| p.clone()).collect() };
            h.can_lay(repo, to, &paths('D'))?;
            h.can_lay(repo, from, &paths('A'))?;
            listed
        }
        Lay::Back => h.changed(repo, from, to, ".", false, How::Plumb)?,
    };
    if listed.is_empty() {
        return Ok(vec![]);
    }
    let dirty: HashSet<String> = changed_here(repo)?.into_iter().collect();
    for (st, path) in &listed {
        let full = repo.join(path);
        if through_link(repo, &full) {
            return Err(format!("{} would be written through a link in this folder, so sync wrote nothing", path));
        }
        if *st == 'A' && std::fs::symlink_metadata(&full).is_ok() {
            return Err(format!("{} is in this folder but not in its history (an ignored file, or a new one), and the shared copy has a file there: move it, then sync again", path));
        }
        if dirty.contains(path) && !own.contains(path) {
            return Err(format!("{} has changes that are not in history yet: commit them first, then sync", path));
        }
    }
    let paths: Vec<String> = listed.iter().map(|(_, p)| p.clone()).collect();
    let (old, new) = (h.blobs(repo, from, &paths)?, h.blobs(repo, to, &paths)?);
    if let Some(((_, p), _)) = listed.iter().zip(&new).find(|((st, _), b)| *st != 'D' && b.is_none()) {
        return Err(format!("git could not read {} from the shared copy", p));
    }
    // another reader of a space waits until every file is written (`edit::being_written`)
    let _writing: Vec<edit::Writing> = spaces.iter().map(|s| edit::Writing::start(s)).collect();
    for (i, path) in paths.iter().enumerate() {
        if i == 1 {
            moment(if lay == Lay::Bring { "a file laid" } else { "a file put back" })?;
        }
        if let Err(e) = set_file(&repo.join(path), new[i].as_deref()) {
            for (p, was) in paths.iter().zip(&old).take(i) {
                let _ = set_file(&repo.join(p), was.as_deref());
            }
            return Err(e);
        }
    }
    Ok(paths)
}

/// Put the folder and the branch back at `head`, after a refusal part way: `tip` is where sync left
/// the branch, and `touched` the files a refused save may have written. When the branch is not at
/// `tip` (a save by someone else landed meanwhile) nothing is taken back: their change is never lost.
fn restore(repo: &Path, spaces: &[PathBuf], head: &str, tip: &str, touched: &BTreeSet<String>) -> Result<(), String> {
    let h = history::current();
    let _trust: Vec<SpaceLock> = spaces.iter().map(|s| SpaceLock::take(s, "trust.lock")).collect::<Result<_, _>>()?;
    let lock = edit::repo_lock(repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let cur = h.resolve(repo, "HEAD", How::Plumb)?;
    if cur != tip {
        return Err("something else was saved here while sync worked, and it is kept".into());
    }
    // looked at before anything is put back: a draft somebody went on with stays, and so does the rest
    let drafts = drafts_back(repo)?;
    let left: Vec<String> = changed_here(repo)?.into_iter().filter(|p| touched.contains(p)).collect();
    for (p, b) in left.iter().zip(h.blobs(repo, &cur, &left)?) {
        set_file(&repo.join(p), b.as_deref())?;
    }
    h.reset_paths(repo, &left);
    if cur != head {
        let laid = lay(repo, spaces, &cur, head, Lay::Back, touched)?;
        if let Err(e) = h.update_ref(repo, "HEAD", head, Some(&cur), "lorefile: sync stopped, put back") {
            let _ = lay(repo, spaces, head, &cur, Lay::Back, &laid.into_iter().collect());
            return Err(e);
        }
        moment("the branch put back")?;
        h.reset_paths(repo, &laid);
    }
    for (refname, was, now) in drafts {
        h.update_ref(repo, &refname, &was, Some(&now), "lorefile: sync stopped, draft put back")?;
        asked_moved(repo, spaces, &crate::branch::Repo::short(&refname), &now, &was);
    }
    stop_working(repo);
    Ok(())
}

/// The drafts a sync moved along that are still where it put them: each branch, where it was and
/// where it is. One that was not moved, that its author saved on as it was before, or discarded, is
/// theirs and left alone; one saved on since it was moved can't go back without losing that save.
fn drafts_back(repo: &Path) -> Result<Vec<(String, String, String)>, String> {
    let h = history::current();
    let kept = |what: &str| -> Result<BTreeMap<String, String>, String> {
        let at = format!("{}/{}", WORKING_REFS, what);
        Ok(h.refs(repo, std::slice::from_ref(&at))?.into_iter().filter_map(|r| r.name.strip_prefix(&format!("{}/", at)).map(|n| (n.to_string(), r.id.clone()))).collect())
    };
    let was = kept("was")?;
    let mut out = Vec::new();
    for (short, now) in kept("now")? {
        let refname = format!("refs/heads/{}", short);
        let (Some(was), Some(cur)) = (was.get(&short), h.tip(repo, &refname)?) else { continue };
        if cur == now {
            out.push((refname, was.clone(), now));
        } else if h.is_ancestor(repo, &now, &cur)? {
            return Err(format!("{} was saved since sync moved it, and that save is kept", short));
        }
    }
    Ok(out)
}

/// The sync is over: nothing for the next one to put back.
fn stop_working(repo: &Path) {
    let h = history::current();
    let _ = std::fs::remove_file(saving_file(repo));
    for r in h.refs(repo, &[WORKING_REFS.to_string()]).unwrap_or_default() {
        let _ = h.delete_ref(repo, &r.name, &r.id);
    }
}

/// A sync the computer stopped part way (a restart, a closed terminal): put back, so the changes it
/// had not made again yet are there again, when nothing but that sync's own commits came since.
/// Otherwise nothing is touched, and the words say where the state before it is.
fn put_back_stopped(repo: &Path, spaces: &[PathBuf]) -> Result<(), String> {
    let h = history::current();
    let at = |what: &str| h.tip(repo, &format!("{}/{}", WORKING_REFS, what));
    let Some(from) = at("from")? else {
        stop_working(repo);
        return Ok(());
    };
    let (tip, onto) = (h.resolve(repo, "HEAD", How::Plumb)?, at("onto")?);
    let own = match &onto {
        Some(onto) if tip != from => h.is_ancestor(repo, onto, &tip)? && h.log(repo, &LogAsk { rev: &format!("{}..{}", onto, tip), ..Default::default() }, How::Plumb)?.iter().all(|e| e.body.contains(&format!("{}: ", TRAILER))),
        _ => tip == from,
    };
    let revs: Vec<&str> = [Some(&from), onto.as_ref(), Some(&tip)].into_iter().flatten().map(String::as_str).collect();
    if let (true, Some(left), true) = (own, left_by_sync(repo, &revs)?, drafts_back(repo).is_ok()) {
        return restore(repo, spaces, &from, &tip, &left);
    }
    Err(format!("An earlier sync was stopped part way, and something here was saved since, so sync changes nothing. The space as it was before that sync is the commit {} (kept under {}, with each draft it moved). To go back to it, in this folder, in a terminal: git reset --hard {} (it drops what is here now), then git update-ref -d {}/from.", &from[..from.len().min(12)], BACKUP_REFS, &from[..from.len().min(12)], WORKING_REFS))
}

/// The files here that history doesn't have as they are, when each is one the stopped sync left: just as
/// one of `revs` holds it (laid, or on its way back), as the save it was about to commit wrote it
/// (`about_to_save`), or a temporary file of Lorefile's own. `None` when any is somebody's edit.
fn left_by_sync(repo: &Path, revs: &[&str]) -> Result<Option<BTreeSet<String>>, String> {
    let dirty = changed_here(repo)?;
    if dirty.is_empty() {
        return Ok(Some(BTreeSet::new()));
    }
    let held: Vec<Vec<Option<Vec<u8>>>> = revs.iter().map(|r| history::current().blobs(repo, r, &dirty)).collect::<Result<_, _>>()?;
    let saving: BTreeMap<String, String> = std::fs::read_to_string(saving_file(repo)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let here: Vec<Option<Vec<u8>>> = dirty.iter().map(|p| file_here(&repo.join(p))).collect::<Result<_, _>>()?;
    let ours = |(i, p): (usize, &String)| {
        let here = &here[i];
        let name = p.rsplit('/').next().unwrap_or("");
        held.iter().any(|h| h[i] == *here) || saving.get(p).is_some_and(|s| *s == mark(here.as_deref())) || (name.starts_with(".lorefile-") && name.ends_with(".tmp"))
    };
    Ok(dirty.iter().enumerate().all(ours).then(|| dirty.iter().cloned().collect()))
}

/// Where a sync says what its next save writes, until it is over.
fn saving_file(repo: &Path) -> PathBuf {
    repo.join(".lorefile").join("sync-saving.json")
}

/// A file's bytes, told from any others.
fn mark(bytes: Option<&[u8]>) -> String {
    bytes.map(|b| format!("{} {}", b.len(), crate::trust::fingerprint(&json!(String::from_utf8_lossy(b))))).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// One of this copy's changes, made again on top
// ---------------------------------------------------------------------------------------------

/// What making one change again came to.
enum Step {
    Replayed { space: usize, id: String, commit: Option<String>, dropped: bool },
    /// All of it was on the other copy already.
    There { space: usize, id: String },
    Carried,
    Left { id: Option<(usize, String)> },
}

/// Why a change could not be made again: a refusal in words, or two edits of one file's same lines
/// (a conflict for a person, found only when the files are merged).
enum Stop {
    Refused(String),
    Clash(Box<Conflict>),
}

#[cfg(test)]
type Moment = (&'static str, Box<dyn FnOnce() -> bool>);

#[cfg(test)]
thread_local! {
    /// What a test does when a sync on this thread reaches a moment; `true`: the computer goes off there.
    static AT: std::cell::RefCell<Option<Moment>> = const { std::cell::RefCell::new(None) };
}

/// What a step says when a test switched the computer off in it: nothing more runs, nothing is put back.
const OFF: &str = "(off)";

/// Tests only: a sync reached this moment. An error when the computer goes off here.
fn moment(_name: &'static str) -> Result<(), String> {
    #[cfg(test)]
    {
        let act = AT.with(|a| if a.borrow().as_ref().is_some_and(|(n, _)| *n == _name) { a.borrow_mut().take() } else { None });
        if act.is_some_and(|(_, act)| act()) {
            return Err(OFF.into());
        }
    }
    Ok(())
}

impl From<String> for Stop {
    fn from(s: String) -> Stop {
        Stop::Refused(s)
    }
}

/// The ops of a replay, planned on today's files.
fn replay_ops(ont: &Ontology, r: &Replay) -> Result<Vec<Json>, String> {
    match r {
        Replay::Ops { ops } => Ok(ops.clone()),
        Replay::Learn { input } => {
            let parsed = crate::learn::parse(input)?;
            let m = crate::learn::match_shape(ont, &[], &parsed);
            match crate::learn::plan(ont, &parsed, &m)? {
                crate::learn::Plan::Ops(p) => Ok(p.ops),
                crate::learn::Plan::Nothing(why) => Err(format!("nothing is left to save: {}", why)),
            }
        }
    }
}

/// The item an op is on, named as `items` names it (`to` adds the space): `word retainer` for an
/// `add_term`. A guardrail with no id of its own is the one the change made of that rule (`whole`). `None`
/// for an op on no one thing.
fn op_item(op: &Json, whole: &BTreeMap<String, Json>, to: impl Fn(&str) -> String) -> Option<String> {
    let f = |k: &str| op[k].as_str().map(str::trim).filter(|v| !v.is_empty());
    let on = |kind: &str, name: Option<&str>| name.map(|n| to(&format!("{} {}", kind, n)));
    let of = |kind: &str, part: &str| f("type").zip(f(part)).map(|(t, p)| to(&format!("{} {}.{}", kind, t, p)));
    match op["op"].as_str()? {
        "add_type" => on("entity", f("name")),
        "set_type_description" | "set_kind_of" | "set_source" | "move_to_area" | "set_row" => on("entity", f("type")),
        "add_property" | "set_property_description" => of("field", "property"),
        "add_relationship" => of("link", "name"),
        "set_relationship_description" => of("link", "relationship"),
        "add_term" => on("word", f("term")),
        "add_metric" | "set_metric" | "add_variant" | "set_filter" => on("metric", f("metric")),
        "add_source" | "set_source_info" | "add_site_page" | "add_site_note" => on("source", f("connection")),
        "add_action" | "set_does" | "add_skip" | "remove_skip" | "set_approval" | "set_approvals" => on("action", f("action")),
        "add_function" => on("function", f("function")),
        "add_field_set" => on("field set", f("name")),
        "add_area" => on("area", f("name")),
        "describe_area" | "set_area_steward" | "delete_area" | "rename_area" => on("area", f("area")),
        "add_constraint" => on("rule", f("id")).or_else(|| whole.iter().find(|(k, v)| k.contains("rule ") && v["rule"].as_str().map(str::trim) == f("rule") && v["applies_to"].as_str() == f("applies_to")).map(|(k, _)| k.clone())),
        _ => None,
    }
}

/// The text of a file inside a space as the change being made sees it: the files planned so far,
/// else the folder.
fn current(space: &Path, files: &[(String, String)], rel: &str) -> Option<String> {
    files.iter().find(|(f, _)| f == rel).map(|(_, t)| t.clone()).or_else(|| std::fs::read_to_string(space.join(rel)).ok())
}

fn put(files: &mut Vec<(String, String)>, rel: &str, text: String) {
    match files.iter_mut().find(|(f, _)| f == rel) {
        Some(e) => e.1 = text,
        None => files.push((rel.to_string(), text)),
    }
}

/// A step from a YAML value down to one of its children.
#[derive(Debug, Clone)]
enum Hop {
    Key(Yaml),
    At(usize),
}

/// Where the `decided:` value holding a decision (by id and words) sits in a file's YAML.
fn decided_path(v: &Yaml, fact: &Fact) -> Option<Vec<Hop>> {
    let is_it = |d: &Yaml| {
        let id = d.get("id").and_then(|x| x.as_str()).map(str::trim);
        let st = d.get("statement").and_then(|x| x.as_str()).map(str::trim).unwrap_or("");
        id == fact.id.as_deref().map(str::trim) && st == fact.statement.trim()
    };
    match v {
        Yaml::Mapping(m) => {
            if let Some(dv) = m.get("decided") {
                let holds = match dv {
                    Yaml::Sequence(ds) => ds.iter().any(is_it),
                    one @ Yaml::Mapping(_) => is_it(one),
                    _ => false,
                };
                if holds {
                    return Some(vec![Hop::Key(Yaml::from("decided"))]);
                }
            }
            for (k, child) in m {
                if let Some(mut p) = decided_path(child, fact) {
                    p.insert(0, Hop::Key(k.clone()));
                    return Some(p);
                }
            }
            None
        }
        Yaml::Sequence(xs) => xs.iter().enumerate().find_map(|(i, x)| decided_path(x, fact).map(|mut p| {
            p.insert(0, Hop::At(i));
            p
        })),
        _ => None,
    }
}

fn walk_mut<'a>(mut v: &'a mut Yaml, path: &[Hop]) -> Option<&'a mut Yaml> {
    for hop in path {
        v = match (hop, v) {
            (Hop::Key(k), Yaml::Mapping(m)) => m.get_mut(k)?,
            (Hop::At(i), Yaml::Sequence(xs)) => xs.get_mut(*i)?,
            _ => return None,
        };
    }
    Some(v)
}

fn sources(d: &Yaml) -> Vec<Yaml> {
    match d.get("source") {
        Some(Yaml::Sequence(xs)) => xs.clone(),
        Some(one @ Yaml::Mapping(_)) => vec![one.clone()],
        _ => vec![],
    }
}

/// Keep both (decision 2): the other copy's decision and this copy's, two entries in the one list,
/// each `status: conflict`, each with its own `by`, `at` and statement, and each naming both sides'
/// sources (its own first) so the conflict says where each side came from (W139).
fn keep_both(space: &Path, files: &mut Vec<(String, String)>, theirs: &Fact, ours_text: &str, ours: &Fact) -> Result<(), String> {
    let cur = current(space, files, &theirs.file).ok_or_else(|| format!("{} is not there", theirs.file))?;
    let mut v: Yaml = serde_yaml::from_str(&cur).map_err(|e| format!("{} does not read: {}", theirs.file, e))?;
    let ours_v: Yaml = serde_yaml::from_str(ours_text).map_err(|e| format!("{} does not read: {}", ours.file, e))?;
    let ours_path = decided_path(&ours_v, ours).ok_or_else(|| "this copy's decision is not where it was".to_string())?;
    let mut copy = ours_v.clone();
    let mut mine = match walk_mut(&mut copy, &ours_path).cloned() {
        Some(Yaml::Sequence(ds)) => ds.into_iter().find(|d| d.get("statement").and_then(|x| x.as_str()).map(str::trim) == Some(ours.statement.trim())),
        Some(one @ Yaml::Mapping(_)) => Some(one),
        _ => None,
    }
    .ok_or_else(|| "this copy's decision is not where it was".to_string())?;
    let path = decided_path(&v, theirs).ok_or_else(|| format!("the other copy's decision is not in {}", theirs.file))?;
    let list = walk_mut(&mut v, &path).ok_or_else(|| "the decided list moved".to_string())?;
    if matches!(list, Yaml::Mapping(_)) {
        let one = list.clone();
        *list = Yaml::Sequence(vec![one]);
    }
    let Yaml::Sequence(ds) = list else { return Err("`decided:` is not a list".into()) };
    let i = ds.iter().position(|d| d.get("statement").and_then(|x| x.as_str()).map(str::trim) == Some(theirs.statement.trim())).ok_or_else(|| "the other copy's decision moved".to_string())?;
    let (their_src, my_src) = (sources(&ds[i]), sources(&mine));
    let set = |d: &mut Yaml, own: &[Yaml], other: &[Yaml]| {
        if let Yaml::Mapping(m) = d {
            m.insert(Yaml::from("status"), Yaml::from("conflict"));
            if !own.is_empty() && !other.is_empty() {
                m.insert(Yaml::from("source"), Yaml::Sequence(own.iter().chain(other.iter()).cloned().collect()));
            }
        }
    };
    set(&mut ds[i], &their_src, &my_src);
    set(&mut mine, &my_src, &their_src);
    ds.insert(i + 1, mine);
    let text = crate::patch::write_yaml(&cur, &v)?;
    put(files, &theirs.file, text);
    Ok(())
}

/// What names an entry of a list in a space's files (`- term: retainer`), so two lists that both
/// grew are lined up entry by entry.
const NAMED_BY: [&str; 12] = ["entity", "term", "metric", "function", "action", "connection", "id", "name", "link", "field", "when", "statement"];

/// Each entry's name, when every entry has one and no two share it.
fn names_of(xs: &[Yaml]) -> Option<Vec<String>> {
    let names: Vec<String> = xs.iter().map(|x| NAMED_BY.iter().find_map(|k| x.get(*k).and_then(|v| v.as_str()).map(|v| format!("{} {}", k, v.trim())))).collect::<Option<_>>()?;
    (names.iter().collect::<HashSet<_>>().len() == names.len()).then_some(names)
}

/// `now` with the change from `base` to `mine` laid on, key by key and, in a list, entry by entry:
/// what only one side changed is kept from that side. What both changed differently is a clash
/// (`None`), or, with `mine_wins` (a person kept this copy's side of every item both changed), `mine`.
fn merge_named(now: Option<&Yaml>, base: Option<&Yaml>, mine: Option<&Yaml>, mine_wins: bool) -> Option<Option<Yaml>> {
    if mine == base || now == mine {
        return Some(now.cloned());
    }
    if now == base {
        return Some(mine.cloned());
    }
    match (now, base, mine) {
        (Some(Yaml::Mapping(n)), b, Some(Yaml::Mapping(m))) if matches!(b, None | Some(Yaml::Mapping(_))) => {
            let b = b.and_then(|b| b.as_mapping());
            let mut out = serde_yaml::Mapping::new();
            for k in n.keys().chain(m.keys().filter(|k| !n.contains_key(*k))) {
                if let Some(v) = merge_named(n.get(k), b.and_then(|b| b.get(k)), m.get(k), mine_wins)? {
                    out.insert(k.clone(), v);
                }
            }
            Some(Some(Yaml::Mapping(out)))
        }
        (Some(Yaml::Sequence(n)), b, Some(Yaml::Sequence(m))) if matches!(b, None | Some(Yaml::Sequence(_))) => {
            let empty = Vec::new();
            let b = b.and_then(|b| b.as_sequence()).unwrap_or(&empty);
            if let (Some(nn), Some(bn), Some(mn)) = (names_of(n), names_of(b), names_of(m)) {
                let of = |names: &[String], xs: &'_ [Yaml], k: &String| names.iter().position(|x| x == k).map(|i| xs[i].clone());
                let mut out = Vec::new();
                for k in nn.iter().chain(mn.iter().filter(|k| !nn.contains(*k))) {
                    let (x, y, z) = (of(&nn, n, k), of(&bn, b, k), of(&mn, m, k));
                    out.extend(merge_named(x.as_ref(), y.as_ref(), z.as_ref(), mine_wins)?);
                }
                return Some(Some(Yaml::Sequence(out)));
            }
            // a list of plain words (tags, an area's entities): what each side added and took out
            if [n, b, m].iter().all(|l| l.iter().all(|x| x.is_string() || x.is_number() || x.is_bool())) {
                let mut out: Vec<Yaml> = n.iter().filter(|x| m.contains(x) || !b.contains(x)).cloned().collect();
                out.extend(m.iter().filter(|x| !n.contains(x) && !b.contains(x)).cloned());
                return Some(Some(Yaml::Sequence(out)));
            }
            mine_wins.then(|| mine.cloned())
        }
        _ => mine_wins.then(|| mine.cloned()),
    }
}

/// A file three ways: this copy's change (`base` → `mine`) laid on the text here now, line by line,
/// else key by key, else entry by entry. A person's Keep for this copy's side decides only what both
/// changed: everything else the other copy changed in the file stays.
fn merge_text(rel: &str, now: &str, base: &str, mine: &str, mine_wins: bool) -> Option<String> {
    let lf = |t: &str| t.replace("\r\n", "\n");
    let (n, b, m) = (lf(now), lf(base), lf(mine));
    let merged = edit::merge3(&n, &b, &m).or_else(|| {
        if !is_yaml(rel) || [&n, &b, &m].iter().any(|t| crate::plainyaml::too_deep("", t).is_some()) {
            return None;
        }
        let read = |t: &str| serde_yaml::from_str::<Yaml>(t).ok();
        // a file both copies made (the first word of a glossary) has no text they share
        let base = if b.trim().is_empty() { None } else { Some(read(&b)?) };
        let v = merge_named(Some(&read(&n)?), base.as_ref(), Some(&read(&m)?), mine_wins)??;
        crate::patch::write_yaml(&n, &v).ok()
    })?;
    Some(edit::keep_line_ends(Some(now), &merged))
}

/// The answer a person gave for an item, if any.
fn answer(keep: &[(String, Keep)], item: &str) -> Option<Keep> {
    keep.iter().find(|(i, _)| i.trim() == item).map(|(_, k)| *k)
}

/// The save gate as sync uses it: edits on, each change its own commit, in the space's own history.
fn gate() -> EditConfig {
    EditConfig { allow: true, commit: true, policy: edit::CommitPolicy::Auto, git_silent: false, own: true, reviewed: false }
}

/// The words a refused save gives.
fn refusal(out: &edit::Outcome) -> String {
    out.refused.clone().or_else(|| out.git_error.clone()).unwrap_or_else(|| {
        let errs: Vec<String> = out.diagnostics.iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| format!("{}: {}", d.code, d.message)).collect();
        format!("the space would have {}: {}", crate::review::plural(errs.len(), "error"), errs.join("; "))
    })
}

/// One of this copy's changes on its way to being made again: what its commit says, and the files a
/// save of it may write (`restore` puts those back).
struct Again<'a> {
    repo: &'a Path,
    spaces: &'a [PathBuf],
    o: &'a Ours,
    keep: &'a [(String, Keep)],
    /// What both copies have the same way already (`Diverged::same`).
    same: &'a BTreeSet<String>,
    /// Where both copies graded a thing and the shared copy's grade stayed, in words.
    grades: &'a mut Vec<String>,
    /// The commit's body and the trailer naming the commit it was made from.
    reason: String,
    touched: &'a mut BTreeSet<String>,
}

/// Make one of this copy's changes again on the folder as it is now (the other copy's files, and
/// what came before it), through the save gate.
fn make_again(repo: &Path, spaces: &[PathBuf], o: &Ours, same: &BTreeSet<String>, keep: &[(String, Keep)], touched: &mut BTreeSet<String>, grades: &mut Vec<String>) -> Result<Step, Stop> {
    // one that could not be made again, which a person then left out
    if answer(keep, &change_item(o)).is_some_and(|a| a != Keep::Ours) {
        return Ok(Step::Left { id: o.replay.as_ref().map(|(i, p, _)| (*i, p.id.clone())) });
    }
    let body = body_of(&o.entry);
    let reason = format!("{}{}{}: {}", body, if body.is_empty() { "" } else { "\n\n" }, TRAILER, o.entry.id);
    let mut a = Again { repo, spaces, o, keep, same, grades, reason, touched };
    match &o.replay {
        Some((i, p, r)) => a.replay(*i, p, r),
        None => a.carry_or_leave(),
    }
}

impl Again<'_> {
    fn note(&self) -> Note<'_> {
        Note { via: &self.o.entry.author, summary: &self.o.entry.subject, reason: &self.reason, author: Some((&self.o.entry.author, &self.o.entry.email, when_of(&self.o.entry))), ..Default::default() }
    }

    /// The answers a person gave for the items this change touches.
    fn answers(&self) -> Vec<(&String, Keep)> {
        self.o.items.says.keys().filter_map(|k| answer(self.keep, k).map(|a| (k, a))).collect()
    }

    /// A save of these files (from the top, with what it writes) is about to run: they are put back if it
    /// is refused, and told for sync's own if the computer stops before it is committed. With the files
    /// the gate may add to it.
    fn about_to_save(&mut self, files: &[(String, Option<Vec<u8>>)]) {
        for (path, _) in files {
            self.touched.insert(path.clone());
            if let Some((i, _)) = space_of(self.repo, self.spaces, path) {
                for rel in [crate::trust::FILE, "ontology.yaml", "ontology.yml"] {
                    self.touched.insert(self.top_path(i, rel));
                }
            }
        }
        let marks: BTreeMap<&String, String> = files
            .iter()
            .map(|(p, b)| {
                // a save keeps the line ends of the file it replaces
                let text = b.as_ref().map(|b| match (std::str::from_utf8(b), std::fs::read_to_string(self.repo.join(p))) {
                    (Ok(t), Ok(was)) if is_yaml(p) => edit::keep_line_ends(Some(&was), t).into_bytes(),
                    _ => b.clone(),
                });
                (p, mark(text.as_deref()))
            })
            .collect();
        let _ = edit::write_beside(&saving_file(self.repo), json!(marks).to_string().as_bytes(), edit::Perms::New);
    }

    /// A space's file, from the top of the repository.
    fn top_path(&self, space: usize, rel: &str) -> String {
        self.spaces[space].join(rel).strip_prefix(self.repo).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
    }

    /// A save of a space's files through the gate, as this change's own commit.
    fn save(&mut self, space: usize, files: &[(String, Option<String>)], commit: bool, accepted_by: Option<&str>) -> Result<edit::Outcome, Stop> {
        let dir = self.spaces[space].clone();
        let (_, report) = edit::check_many(&dir, &Overrides::new()).map_err(|e| self.failed(&format!("{:#}", e)))?;
        self.about_to_save(&files.iter().map(|(f, t)| (self.top_path(space, f), t.clone().map(String::into_bytes))).collect::<Vec<_>>());
        // the grades are the change's own, among `files`: none is given anew
        let out = edit::apply_files(&dir, EditConfig { commit, ..gate() }, &report, files, &Note { accepted_by, keep_grades: true, people: true, ..self.note() }, None);
        if out.written && out.git_error.is_none() {
            return Ok(out);
        }
        let why = refusal(&out);
        Err(if out.written || edit::is_silent(&why) || why == edit::git_silent_save() || is_unread(&why) { self.failed(&why) } else { self.refused(&why) })
    }

    /// `trust.yaml` with the grades this change wrote, for the space with `files` laid over it; nothing
    /// when it wrote none, or the space has them all. `part`: only of what the change still changes.
    fn grades_with(&mut self, space: usize, files: &[(String, Option<String>)], part: bool) -> Result<Option<String>, Stop> {
        use crate::trust::{fingerprint, things, Kind};
        let path = self.top_path(space, crate::trust::FILE);
        let Some((st, _)) = self.o.files.iter().find(|(_, p)| *p == path) else { return Ok(None) };
        let text = |b: Option<Vec<u8>>| b.map(|b| String::from_utf8_lossy(&b).into_owned());
        let base = if *st == 'A' { None } else { text(file_at(self.repo, &self.o.parent, &path, true)?) };
        let mine = if *st == 'D' { None } else { text(file_at(self.repo, &self.o.entry.id, &path, true)?) };
        let dir = &self.spaces[space];
        let load = |ov: Overrides| edit::compile_many(dir, &ov).map_err(|e| self.failed(&format!("{:#}", e)));
        let (before, after) = (load(Overrides::new())?, load(files.iter().cloned().collect())?);
        let prints = |o: &Ontology| -> BTreeMap<(usize, String), String> { Kind::ALL.iter().enumerate().flat_map(|(i, k)| things(o, *k).into_iter().map(move |(n, v)| ((i, n), fingerprint(&v)))).collect() };
        let (was, is) = (prints(&before), prints(&after));
        let key = |k: Kind, n: &str| (Kind::ALL.iter().position(|x| *x == k).unwrap_or(0), n.to_string());
        let fits = |k: Kind, n: &str, r: &crate::schema::TrustRecord| is.get(&key(k, n)) == Some(&r.of);
        let brings = |k: Kind, n: &str, r: Option<&crate::schema::TrustRecord>| !part || was.get(&key(k, n)) != is.get(&key(k, n)) || r.is_some_and(|r| fits(k, n, r));
        let now = text(file_here(&dir.join(crate::trust::FILE))?);
        let (text, kept) = crate::trust::bring_grades(now.as_deref(), base.as_deref(), mine.as_deref(), &fits, &brings)?;
        for (k, n) in kept {
            let words = named(self.repo, self.spaces, space, &k.name_words(&n));
            if !self.grades.contains(&words) {
                self.grades.push(words);
            }
        }
        Ok(text.filter(|t| now.as_deref() != Some(t.as_str())))
    }

    /// This change can't be made again on what the shared copy has (it adds to something renamed or
    /// removed there): asked about as a whole, so a person can leave it out.
    fn refused(&self, why: &str) -> Stop {
        let o = self.o;
        let ours = Side { change: o.entry.subject.clone(), by: our_by(o), at: short_at(&o.entry.at), says: format!("could not be made again on the shared copy's files: {}", why) };
        let theirs = Side { change: "the shared copy as it is now".into(), says: "stays as it is".into(), ..Default::default() };
        Stop::Clash(Box::new(Conflict { item: change_item(o), ours, theirs, both: false, can_keep_ours: false, note: "Keeping the shared copy's side leaves this change out. A later change that builds on it may be asked about too. To keep it, change what it needs here or there, then sync again.".into() }))
    }

    /// The sync itself failed at this change (git, the disk): no answer of a person's helps.
    fn failed(&self, why: &str) -> Stop {
        Stop::Refused(format!("sync stopped at \"{}\": {}", self.o.entry.subject, why))
    }

    /// Keep both: the two decisions, for each fact a person said so of, laid on `files`.
    fn both(&self, space: usize, files: &mut Vec<(String, String)>) -> Result<(), String> {
        let dir = &self.spaces[space];
        for (k, _) in self.answers().into_iter().filter(|(_, a)| *a == Keep::Both) {
            let Some(mine) = self.o.items.facts.get(k) else { return Err(format!("Keep both is for a decided fact; {} is not one", k)) };
            // the other copy's decision of that name, as the folder has it now
            let now = edit::compile_many(dir, &files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect()).map_err(|e| format!("{:#}", e))?;
            let theirs = definitions(&now).1.into_iter().find(|(n, _)| named(self.repo, self.spaces, space, n) == *k).map(|(_, f)| f).ok_or_else(|| format!("the other copy's decision for {} is gone", k))?;
            let text = file_at(self.repo, &self.o.entry.id, &self.top_path(space, &mine.file), false)?.map(|b| String::from_utf8_lossy(&b).into_owned()).ok_or_else(|| format!("{} is not in this copy's change", mine.file))?;
            keep_both(dir, files, &theirs, &text, mine).map_err(|e| format!("Keep both could not be written for {}: {}", k, e))?;
        }
        Ok(())
    }

    /// An accepted proposal: its ops, planned on today's files, less those that touch an item a person
    /// kept the other side of, and those the other copy already has.
    fn replay(&mut self, i: usize, p: &Proposal, r: &Replay) -> Result<Step, Stop> {
        let ont = edit::compile_many(&self.spaces[i], &Overrides::new()).map_err(|e| self.failed(&format!("{:#}", e)))?;
        let left: BTreeSet<String> = self.answers().into_iter().filter(|(_, a)| *a != Keep::Ours).map(|(k, _)| k.clone()).collect();
        let ours_kept = self.answers().iter().any(|(_, a)| *a == Keep::Ours);
        let here: Vec<(String, String)> = definitions(&ont).1.into_values().map(|f| (named(self.repo, self.spaces, i, &f.on), f.statement)).collect();
        let has = |f: &Fact| here.iter().any(|(on, st)| *on == f.on && *st == f.statement);
        let there = self.o.items.facts.values().any(has) || self.o.items.says.keys().any(|k| self.same.contains(k));
        let planned: Result<Vec<(String, String)>, String> = if left.is_empty() && !there { crate::review::replay(&ont, r).map(|plan| plan.files) } else { self.ops_left(i, &ont, r, &left, &has) };
        let mut files = match planned {
            Ok(f) => f,
            Err(e) if is_unread(&e) => return Err(self.failed(&e)),
            // both copies added the same thing, and it is the same or a person kept this copy's: the op
            // can't add it twice, so this copy's text of it is laid on instead
            Err(_) if left.is_empty() && (ours_kept || there) => {
                let commit = self.carry(ours_kept)?;
                return Ok(if commit.is_none() { Step::There { space: i, id: p.id.clone() } } else { Step::Replayed { space: i, id: p.id.clone(), commit, dropped: false } });
            }
            Err(e) => return Err(self.refused(&e)),
        };
        self.both(i, &mut files)?;
        if files.is_empty() {
            return Ok(if left.is_empty() { Step::There { space: i, id: p.id.clone() } } else { Step::Left { id: Some((i, p.id.clone())) } });
        }
        let mut files: Vec<(String, Option<String>)> = files.into_iter().map(|(f, t)| (f, Some(t))).collect();
        files.extend(self.grades_with(i, &files.clone(), !left.is_empty() || there)?.map(|t| (crate::trust::FILE.to_string(), Some(t))));
        let out = self.save(i, &files, true, p.accepted_by.as_deref())?;
        Ok(Step::Replayed { space: i, id: p.id.clone(), commit: out.commit, dropped: !left.is_empty() })
    }

    /// The ops one at a time, each on what the ones before it left: one on an item in `left`, or that
    /// touches one, is left out, and so is one for what both copies have the same way (`same`) and one
    /// that only decides what is decided there already (`has`). Left out before it is planned: an op that
    /// adds a thing can't be planned where the thing is.
    fn ops_left(&self, i: usize, ont: &Ontology, r: &Replay, left: &BTreeSet<String>, has: &dyn Fn(&Fact) -> bool) -> Result<Vec<(String, String)>, String> {
        let space = &self.spaces[i];
        let mut pending: Vec<(String, String)> = Vec::new();
        let mut was: Option<Ontology> = None;
        let decided_there = |op: &Json| {
            let ds: Vec<&Json> = match &op["decided"] {
                Json::Array(ds) => ds.iter().collect(),
                d @ Json::Object(_) => vec![d],
                _ => vec![],
            };
            (!ds.is_empty(), ds.iter().all(|d| self.o.items.facts.values().any(|f| f.statement == s(&d["statement"]).trim() && has(f))))
        };
        for op in replay_ops(ont, r)? {
            let item = op_item(&op, &self.o.items.whole, |k| named(self.repo, self.spaces, i, k));
            let (decides, all_there) = decided_there(&op);
            let is_same = item.as_ref().is_some_and(|k| self.same.contains(k));
            if item.as_ref().is_some_and(|k| left.contains(k)) || (op["op"] == "add_decision" && decides && all_there) || (is_same && all_there) {
                continue;
            }
            let plan = crate::patch::plan_many_over(ont, &pending, std::slice::from_ref(&op))?;
            let next = edit::compile_many(space, &plan.files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect()).map_err(|e| format!("{:#}", e))?;
            if items(was.as_ref().unwrap_or(ont), &next).says.keys().any(|k| left.contains(&named(self.repo, self.spaces, i, k))) {
                continue;
            }
            pending = plan.files;
            was = Some(next);
        }
        Ok(pending)
    }

    /// A change with no ops (a page save, a raw file, a text editor's edit): carried, or left out whole
    /// when a person kept the other side of something in it. Keep both still writes both decisions.
    fn carry_or_leave(&mut self) -> Result<Step, Stop> {
        let answers: Vec<Keep> = self.answers().into_iter().map(|(_, a)| a).chain(self.o.files.iter().filter_map(|(_, p)| answer(self.keep, &file_item(self.repo, self.spaces, p)))).collect();
        if answers.iter().all(|a| *a == Keep::Ours) {
            self.carry(!answers.is_empty())?;
            return Ok(Step::Carried);
        }
        if answers.contains(&Keep::Both) {
            let i = self.o.files.iter().find_map(|(_, p)| space_of(self.repo, self.spaces, p).map(|(i, _)| i)).unwrap_or(0);
            let mut files = Vec::new();
            self.both(i, &mut files)?;
            self.save(i, &files.into_iter().map(|(f, t)| (f, Some(t))).collect::<Vec<_>>(), true, None)?;
        }
        Ok(Step::Left { id: None })
    }

    /// The change's files merged onto the folder's, three ways, and saved: a space's YAML through the
    /// save gate, any other file as merged, all as one commit by the change's author. Answers the
    /// commit, `None` when the folder had all of it.
    fn carry(&mut self, mine_wins: bool) -> Result<Option<String>, Stop> {
        let h = history::current();
        let (o, repo, spaces) = (self.o, self.repo, self.spaces);
        // a file a git filter is meant to change is said before any is read as text or written: this
        // asks all `can_commit` does, on both backends, and by this change's own attributes too
        h.can_lay(repo, &o.entry.id, &o.files.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>()).map_err(|e| self.failed(&e))?;
        let mut gated: BTreeMap<usize, Vec<(String, Option<String>)>> = BTreeMap::new();
        let mut plain: Vec<(String, Option<Vec<u8>>)> = Vec::new();
        let same = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| match (a, b) {
            (Some(a), Some(b)) => a == b || matches!((std::str::from_utf8(a), std::str::from_utf8(b)), (Ok(a), Ok(b)) if a.replace("\r\n", "\n") == b.replace("\r\n", "\n")),
            (a, b) => a == b,
        };
        for (st, path) in &o.files {
            if history::is_own_path(path) || through_link(repo, &repo.join(path)) {
                return Err(self.refused(&format!("it changed {}, which sync never writes", path)));
            }
            // a file here that history doesn't hold (rows committed once, then taken out and kept) is the
            // person's own: whatever this change did with it, it is neither written over nor removed
            if std::fs::symlink_metadata(repo.join(path)).is_ok() && file_at(repo, "HEAD", path, false)?.is_none() {
                continue;
            }
            // the grades come last, on the definitions as they are with the rest
            if space_of(repo, spaces, path).is_some_and(|(_, rel)| rel == crate::trust::FILE) {
                continue;
            }
            let old = if *st == 'A' { None } else { file_at(repo, &o.parent, path, true)? };
            let new = if *st == 'D' { None } else { file_at(repo, &o.entry.id, path, true)? };
            let now = file_here(&repo.join(path))?;
            if same(&now, &new) {
                continue;
            }
            let item = file_item(repo, spaces, path);
            let target = if same(&now, &old) {
                new
            } else {
                let text = |b: &Option<Vec<u8>>| b.as_ref().and_then(|b| String::from_utf8(b.clone()).ok());
                let (n, b, m) = (text(&now), text(&old), text(&new));
                let merged = match (&n, &m) {
                    (Some(n), Some(m)) => merge_text(path, n, b.as_deref().unwrap_or(""), m, mine_wins),
                    _ => None,
                };
                match merged {
                    Some(t) => Some(t.into_bytes()),
                    // a person said which side this very file takes
                    None if answer(self.keep, &item) == Some(Keep::Ours) => new,
                    None => {
                        let side = |change: &str, by: String, at: String| Side { change: change.to_string(), by, at, says: "changed the same lines of this file".into() };
                        let note = format!("Keeping the shared copy's side leaves all of \"{}\" out.", o.entry.subject);
                        return Err(Stop::Clash(Box::new(Conflict { item, ours: side(&o.entry.subject, our_by(o), short_at(&o.entry.at)), theirs: side("the shared copy's version", String::new(), String::new()), both: false, can_keep_ours: true, note })));
                    }
                }
            };
            match space_of(repo, spaces, path) {
                Some((i, rel)) if is_yaml(&rel) && edit::safe_rel_path(&rel).is_ok() => {
                    let t = target.map(String::from_utf8).transpose().map_err(|_| self.refused(&format!("{} is not text", path)))?;
                    gated.entry(i).or_default().push((rel, t));
                }
                _ => plain.push((path.clone(), target)),
            }
        }
        for i in 0..spaces.len() {
            let files = gated.get(&i).cloned().unwrap_or_default();
            if let Some(t) = self.grades_with(i, &files, false)? {
                gated.entry(i).or_default().push((crate::trust::FILE.to_string(), Some(t)));
            }
        }
        if gated.is_empty() && plain.is_empty() {
            return Ok(None);
        }
        // one space's YAML alone is committed by the gate; anything more, as one commit after it
        let alone = gated.len() == 1 && plain.is_empty();
        let mut paths: Vec<String> = Vec::new();
        for (i, files) in &gated {
            let out = self.save(*i, files, alone, None)?;
            if alone {
                return Ok(out.commit);
            }
            paths.extend(out.files.iter().map(|rel| spaces[*i].join(rel).to_string_lossy().to_string()));
        }
        self.about_to_save(&gated.iter().flat_map(|(i, files)| files.iter().map(|(f, t)| (self.top_path(*i, f), t.clone().map(String::into_bytes)))).chain(plain.iter().cloned()).collect::<Vec<_>>());
        for (path, target) in &plain {
            let full = repo.join(path);
            set_file(&full, target.as_deref())?;
            paths.push(full.to_string_lossy().to_string());
        }
        let lock = edit::repo_lock(repo);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        let message = format!("{}\n\n{}", o.entry.subject, self.reason);
        let author = history::Ident { name: o.entry.author.clone(), email: o.entry.email.clone(), when: when_of(&o.entry) };
        Ok(h.commit(repo, &history::CommitAsk { paths: &paths, author: Some(author), committer: None, message: &message, skip_same: true })?)
    }
}

// ---------------------------------------------------------------------------------------------
// Open drafts
// ---------------------------------------------------------------------------------------------

/// A person's open draft that began on one of this copy's commits that sync replaces. Left as it is,
/// the replaced commits would count as the draft's own edits: a change left out would come back with
/// Publish, or the draft would clash over a file its author never touched.
struct OpenDraft {
    space: usize,
    /// `drafts/sam`
    short: String,
    tip: String,
    /// Where it left this copy's `main`: its own edits are what came after.
    base: String,
    /// "Sam's draft (drafts/sam)"
    words: String,
}

/// The drafts to move along. One that began before the two copies parted isn't one: what it is
/// measured from stays in the history, so it publishes as it did.
fn drafts_to_move(repo: &Path, spaces: &[PathBuf], head: &str, theirs: &str) -> Result<Vec<OpenDraft>, String> {
    let h = history::current();
    let mut out: Vec<OpenDraft> = Vec::new();
    for (space, dir) in spaces.iter().enumerate() {
        let Some(r) = crate::branch::Repo::of(dir, repo)? else { continue };
        for b in r.list()?.into_iter().filter(|b| b.kind == crate::branch::Kind::Draft) {
            let base = match h.merge_base(repo, head, &b.tip) {
                Ok(base) => base,
                Err(e) if edit::is_silent(&e) => return Err(edit::git_silent_save()),
                // a branch of that name that shares no history with this space is nobody's draft of it
                Err(_) => continue,
            };
            if !h.is_ancestor(repo, &base, theirs)? && !out.iter().any(|d| d.short == b.name) {
                out.push(OpenDraft { space, words: format!("{}'s draft ({})", crate::trust::who_said(&b.author), b.name), short: b.name, tip: b.tip, base });
            }
        }
    }
    Ok(out)
}

/// One file of a draft (`base` → `mine`) on the text `main` has now; an error when the two clash.
fn draft_file(rel: &str, now: Option<&str>, base: Option<&str>, mine: Option<&str>) -> Result<Option<String>, ()> {
    if mine == base || now == mine {
        return Ok(now.map(String::from));
    }
    if now == base {
        return Ok(mine.map(String::from));
    }
    if edit::is_trust_file(rel) {
        return crate::trust::merge_draft(now, base, mine).map_err(|_| ());
    }
    match (now, mine) {
        (Some(n), Some(m)) => merge_text(rel, n, base.unwrap_or(""), m, false).map(Some).ok_or(()),
        _ => Err(()),
    }
}

/// The draft made again on `onto` (where `main` and the folder are now), with only its own edits: each
/// of its saves as a commit by its author, at its time and in its words, so the draft counts as many
/// changes as it did. No branch moves here. An error, naming the draft, when its edits clash with what
/// is on `main` now, or the space would have an error with them.
fn draft_on(repo: &Path, spaces: &[PathBuf], d: &OpenDraft, onto: &str) -> Result<String, String> {
    let h = history::current();
    let dir = &spaces[d.space];
    let clash = |what: String| format!("{} {}. Publish or discard that draft first, then sync", d.words, what);
    let paths: Vec<String> = h.changed(repo, &d.base, &d.tip, ".", false, How::Plumb)?.into_iter().map(|(_, p)| p).collect();
    let rel = |p: &String| space_of(repo, spaces, p).map(|(_, rel)| rel).unwrap_or_else(|| p.clone());
    let texts = |rev: &str| -> Result<Vec<Option<String>>, String> {
        let blobs = if paths.is_empty() { vec![] } else { h.blobs(repo, rev, &paths)? };
        blobs.into_iter().zip(&paths).map(|(b, p)| b.map(String::from_utf8).transpose().map_err(|_| clash(format!("holds {}, which is not text", p)))).collect()
    };
    let (now, base, mine) = (texts(onto)?, texts(&d.base)?, texts(&d.tip)?);
    let mut last = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        last.push(draft_file(&rel(p), now[i].as_deref(), base[i].as_deref(), mine[i].as_deref()).map_err(|_| clash(format!("and what sync brings in changed the same lines of {}", p)))?);
    }
    // the space with the draft laid over it, as its author sees it: no error that main doesn't have
    let over: Overrides = paths.iter().zip(&last).filter_map(|(p, t)| space_of(repo, spaces, p).filter(|(i, rel)| *i == d.space && is_yaml(rel)).map(|(_, rel)| (rel, t.clone()))).collect();
    let said = |e: anyhow::Error| format!("{:#}", e);
    let (before, after) = (edit::check_many(dir, &Overrides::new()).map_err(said)?.1, edit::check_many(dir, &over).map_err(|e| clash(format!("does not load on what sync brings in ({:#})", e)))?.1);
    if let Some(e) = after.diags.iter().find(|x| x.level == crate::validate::Level::Error && !before.diags.iter().any(|y| y.code == x.code && y.file == x.file && y.message == x.message)) {
        return Err(clash(format!("no longer fits what sync brings in ({}: {})", e.code, e.message.trim_end_matches('.'))));
    }
    let mut saves = h.log(repo, &LogAsk { rev: &format!("{}..{}", d.base, d.tip), no_merges: true, ..Default::default() }, How::Plumb)?;
    saves.reverse();
    if saves.is_empty() && last != now {
        // a draft of merges alone (made with git): its edits are in the last of them
        saves = h.log(repo, &LogAsk { rev: &d.tip, limit: Some(1), ..Default::default() }, How::Plumb)?;
    }
    let mut text = now.clone();
    let mut parent = onto.to_string();
    for (n, e) in saves.iter().enumerate() {
        if n + 1 == saves.len() {
            text.clone_from(&last);
        } else if let Some(before) = e.parents.first() {
            // a save on the way: what it changed, where that still lays on; the last one holds it all
            let (was, is) = (texts(before)?, texts(&e.id)?);
            for (i, p) in paths.iter().enumerate() {
                if let Ok(t) = draft_file(&rel(p), text[i].as_deref(), was[i].as_deref(), is[i].as_deref()) {
                    text[i] = t;
                }
            }
        }
        let files: Vec<(String, Option<String>)> = paths.iter().zip(&text).zip(&now).filter(|((_, t), n)| t != n).map(|((p, t), _)| (p.clone(), t.clone())).collect();
        let author = history::Ident { name: e.author.clone(), email: e.email.clone(), when: when_of(e) };
        let message = if e.body.trim().is_empty() { e.subject.clone() } else { format!("{}\n\n{}", e.subject, e.body.trim()) };
        parent = h.commit_tree(repo, onto, &[&parent], &files, &author, None, &message)?;
    }
    Ok(parent)
}

/// Every draft made again first, then every branch moved, each only if its author hasn't saved on it
/// meanwhile: one that clashes stops the sync with no draft moved.
fn move_drafts(repo: &Path, spaces: &[PathBuf], drafts: &[OpenDraft]) -> Result<(), String> {
    let h = history::current();
    let onto = h.resolve(repo, "HEAD", How::Plumb)?;
    let made: Vec<String> = drafts.iter().map(|d| draft_on(repo, spaces, d, &onto)).collect::<Result<_, _>>()?;
    let lock = edit::repo_lock(repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    for (d, new) in drafts.iter().zip(&made) {
        h.update_ref(repo, &format!("{}/now/{}", WORKING_REFS, d.short), new, None, "lorefile: sync, a draft moved along")?;
    }
    for (d, new) in drafts.iter().zip(&made) {
        h.update_ref(repo, &format!("refs/heads/{}", d.short), new, Some(&d.tip), "lorefile: sync, moved along").map_err(|_| format!("{} changed while sync worked: sync again", d.words))?;
        asked_moved(repo, &spaces[d.space..=d.space], &d.short, &d.tip, new);
    }
    Ok(())
}

/// A moved draft that waits for a review (#108) goes on waiting.
fn asked_moved(repo: &Path, spaces: &[PathBuf], short: &str, was: &str, now: &str) {
    for dir in spaces {
        if let Ok(Some(r)) = crate::branch::Repo::of(dir, repo) {
            crate::asks::moved(dir, &r, short, was, now);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Sync
// ---------------------------------------------------------------------------------------------

fn plural(n: usize, word: &str) -> String {
    crate::review::plural(n, word)
}

/// "a; b; c" with the newest few, and how many more.
fn listed(subjects: &[String]) -> String {
    let shown: Vec<&str> = subjects.iter().take(5).map(|s| s.as_str()).collect();
    let more = subjects.len().saturating_sub(shown.len());
    format!("{}{}", shown.join("; "), if more > 0 { format!("; and {} more", more) } else { String::new() })
}

/// Sync moves only what is committed: the spaces' files that are not, in words.
fn all_committed(repo: &Path, spaces: &[PathBuf]) -> Result<(), String> {
    let dirty: Vec<String> = changed_here(repo)?.into_iter().filter(|p| space_of(repo, spaces, p).is_some()).collect();
    if dirty.is_empty() {
        return Ok(());
    }
    Err(format!("Some files here have changes that are not in history yet ({}): commit them first (Settings, Commit), then sync.", listed(&dirty)))
}

/// What sync found to do, decided under the repository's lock.
enum Plan {
    Nothing,
    Forward(Vec<String>),
    Send(usize),
    Rebase(Box<Diverged>),
}

/// Sync this space's history with the address Share names. `root` is the space; `spaces_root`
/// the folder of spaces (the same for a space on its own). Without `include_private`, a private
/// definition's name is in no word of the answer or the refusal.
pub fn run(root: &Path, spaces_root: &Path, ask: &Ask) -> Result<Done, String> {
    if ask.include_private {
        return sync(root, spaces_root, ask);
    }
    let Ok(repo) = edit::own_repo(root, spaces_root) else { return sync(root, spaces_root, ask) };
    let spaces = spaces_in(&repo, root)?;
    let scrubs = || -> Vec<crate::private::Scrub> { spaces.iter().filter_map(|s| edit::compile_many(s, &Overrides::new()).ok()).map(|o| crate::private::Scrub::new(&o, &crate::private::PrivateSet::of(&o))).filter(|s| !s.is_empty()).collect() };
    // private before the sync, or after it: the other copy may have hidden something
    let before = scrubs();
    let done = sync(root, spaces_root, ask);
    let all: Vec<crate::private::Scrub> = before.into_iter().chain(scrubs()).collect();
    if all.is_empty() {
        return done;
    }
    let hide = |t: &mut String| *t = all.iter().fold(t.clone(), |t, s| s.generated(&t));
    let mut done = done.map_err(|mut e| {
        hide(&mut e);
        e
    })?;
    for t in [&mut done.got, &mut done.replayed, &mut done.carried, &mut done.already_there, &mut done.left_out].into_iter().flatten() {
        hide(t);
    }
    let mut held = 0;
    for c in &mut done.conflicts {
        let item = c.item.clone();
        hide(&mut c.item);
        hide(&mut c.note);
        for side in [&mut c.ours, &mut c.theirs] {
            hide(&mut side.change);
            hide(&mut side.says);
            if c.item != item {
                side.says = "(private)".into();
            }
        }
        held += usize::from(c.item != item);
    }
    hide(&mut done.said);
    if held > 0 {
        done.said.push_str(&format!(" {} private: to see and answer {}, sync with private definitions shown (--include-private, the page, or Space::include_private).", if held == 1 { "1 item is".to_string() } else { format!("{} items are", held) }, if held == 1 { "it" } else { "them" }));
    }
    Ok(done)
}

fn sync(root: &Path, spaces_root: &Path, ask: &Ask) -> Result<Done, String> {
    let net_ask = edit::NetAsk { token: ask.token, anyway: None };
    let token = net_ask.token()?;
    let repo = edit::own_repo(root, spaces_root)?;
    let h = history::current();
    let net = history::net(token);
    let url = net.remote_url(&repo, How::Plain).map_err(|_| NO_ADDRESS.to_string())?;
    let (host, label) = edit::remote_label(&url);
    let branch = h.head_name(&repo, How::Plumb)?;
    if branch == "HEAD" {
        return Err("the folder is on no branch, so there is nothing to sync".into());
    }
    let spaces = spaces_in(&repo, root)?;
    // one sync at a time for the repository, whichever space or process asks: only then are the marks of
    // an unfinished one a stopped one's, to put back, and not those of one that is still running
    let _sync;
    if ask.status {
        if h.tip(&repo, &format!("{}/from", WORKING_REFS))?.is_some() {
            return Err("A sync is running here, or one was stopped part way: the next sync first puts everything back as it was, then goes on.".into());
        }
    } else {
        crate::spaces::lorefile_dir(&repo).map_err(|e| e.to_string())?;
        let lock = [SpaceLock::take(&repo, "sync.lock").map_err(|_| "Another sync is running here: wait for it to finish, then sync again.".to_string())?];
        _sync = (edit::Fresh::keep(&lock), lock);
        put_back_stopped(&repo, &spaces)?;
    }
    let plan = {
        let lock = edit::repo_lock(&repo);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        all_committed(&repo, &spaces)?;
        let head = h.resolve(&repo, "HEAD", How::Plumb).map_err(|_| "this history has no change yet, so there is nothing to sync".to_string())?;
        let refs = net.remote_refs(&repo, &url, &host, token)?;
        // each ref the address names, as (its id, its name)
        let Some((shared, _)) = refs.iter().find(|(_, r)| *r == format!("refs/heads/{}", branch)) else {
            let n = h.count(&repo, "HEAD", true, None, How::Plumb)? as usize;
            drop(_one);
            return one_way(root, spaces_root, &label, Plan::Send(n), ask);
        };
        {
            net.fetch(&repo, &url, &host, &branch, token)?;
            let theirs = h.tip(&repo, &format!("refs/remotes/origin/{}", branch))?.ok_or_else(|| format!("{} has no {} after the fetch", label, branch))?;
            // what was fetched is what the address has (or newer), never an older branch kept here
            if !h.is_ancestor(&repo, shared, &theirs).unwrap_or(false) {
                return Err(format!("git fetched {} from {} but this folder still shows an older one: check this folder's git settings for origin, then sync again", branch, label));
            }
            let subjects = |r: &str| -> Result<Vec<String>, String> { Ok(h.log(&repo, &LogAsk { rev: r, first_parent: true, ..Default::default() }, How::Plumb)?.into_iter().rev().map(|e| e.subject).collect()) };
            if theirs == head {
                Plan::Nothing
            } else if h.is_ancestor(&repo, &head, &theirs)? {
                Plan::Forward(subjects(&format!("{}..{}", head, theirs))?)
            } else if h.is_ancestor(&repo, &theirs, &head)? {
                Plan::Send(subjects(&format!("{}..{}", theirs, head))?.len())
            } else {
                Plan::Rebase(Box::new(classify(&repo, &spaces, &head, &theirs).map_err(|e| if edit::is_silent(&e) { edit::git_silent_save() } else { e })?))
            }
        }
    };
    match plan {
        Plan::Rebase(d) => rebase(&repo, root, &spaces, &label, *d, ask, Done::default()),
        plan => one_way(root, spaces_root, &label, plan, ask),
    }
}

/// One copy is ahead, or neither: what Push or Pull does.
fn one_way(root: &Path, spaces_root: &Path, label: &str, plan: Plan, ask: &Ask) -> Result<Done, String> {
    let net_ask = edit::NetAsk { token: ask.token, anyway: None };
    let mut done = Done::default();
    match plan {
        Plan::Forward(got) => {
            done.to_get = got.len();
            if ask.status {
                done.said = format!("0 to send, {} to get, 0 conflicts.", got.len());
                return Ok(done);
            }
            edit::git_pull_with(root, spaces_root, net_ask)?;
            done.line = format!("Synced: got {} from {}", plural(got.len(), "change"), label);
            done.said = format!("Got {} from {} ({}).", plural(got.len(), "change"), label, listed(&got));
            done.got = got;
            done.written = true;
        }
        Plan::Send(n) => {
            done.to_send = n;
            if ask.status {
                done.said = format!("{} to send, 0 to get, 0 conflicts.", n);
                return Ok(done);
            }
            let pushed = edit::git_push_with(root, net_ask).map_err(|e| e.words)?;
            done.line = format!("Synced: sent {}. {}", plural(n, "change"), pushed);
            done.said = format!("Sent {}. {}.", plural(n, "change"), pushed);
            done.pushed = true;
        }
        _ => done.said = format!("Nothing to sync: this space and {} have the same history.", label),
    }
    Ok(done)
}

/// Both changed: the conflicts first, then (with every one answered) the other copy's files, this
/// copy's changes on top, and the push.
fn rebase(repo: &Path, root: &Path, spaces: &[PathBuf], label: &str, d: Diverged, ask: &Ask, mut done: Done) -> Result<Done, String> {
    let h = history::current();
    done.to_send = d.ours.len();
    done.to_get = d.their_commits.len();
    let all = conflicts(&d);
    // an answer counts for what the person was shown: the two copies as they were, and an item asked then
    let seen = format!("{}..{}", d.theirs, d.head);
    let asked: BTreeSet<String> = all.iter().map(|c| c.item.clone()).chain(d.ours.iter().flat_map(|o| o.files.iter().map(|(_, p)| file_item(repo, spaces, p)).chain([change_item(o)]))).collect();
    let keep: Vec<(String, Keep)> = if ask.seen == Some(seen.as_str()) { ask.keep.iter().map(|(i, k)| (i.trim().to_string(), *k)).filter(|(i, _)| asked.contains(i)).collect() } else { vec![] };
    let again = if !ask.keep.is_empty() && ask.seen != Some(seen.as_str()) { "An answer counts for what you were shown, and a copy changed since then (or nothing was shown yet), so here is how it stands now. " } else { "" };
    for c in &all {
        if answer(&keep, &c.item) == Some(Keep::Both) && !c.both {
            return Err(format!("Keep both is for a decided fact with an id; for {} keep ours or theirs", c.item));
        }
    }
    mixed(&d, &all, &keep)?;
    let open: Vec<Conflict> = all.iter().filter(|c| answer(&keep, &c.item).is_none()).cloned().collect();
    if ask.status {
        done.said = format!("{} to send, {} to get, {}.", d.ours.len(), d.their_commits.len(), plural(open.len(), "conflict"));
        done.seen = (!open.is_empty()).then_some(seen);
        done.conflicts = open;
        return Ok(done);
    }
    if !open.is_empty() {
        let mut out = stopped(root, label, done, open, seen);
        out.said = format!("{}{}", again, out.said);
        return Ok(out);
    }
    // the write: no Accept meanwhile (the decision lock), no save while the files are laid (the
    // save gate's own lock, then the repository's, in the order every save takes them)
    let _decide: Vec<SpaceLock> = spaces.iter().map(|s| SpaceLock::take(s, edit::DECIDE_LOCK)).collect::<Result<_, _>>()?;
    let _fresh = edit::Fresh::keep(&_decide);
    // the time, then the commit it keeps: two syncs in one second keep two states, or one, never clash
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let backup = format!("{}/{}-{}", BACKUP_REFS, stamp, &d.head[..d.head.len().min(12)]);
    let drafts: Vec<OpenDraft>;
    {
        let _trust: Vec<SpaceLock> = spaces.iter().map(|s| SpaceLock::take(s, "trust.lock")).collect::<Result<_, _>>()?;
        let lock = edit::repo_lock(repo);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        if h.resolve(repo, "HEAD", How::Plumb)? != d.head {
            return Err("This space changed while sync was looking (a save or an Accept landed): sync again.".into());
        }
        all_committed(repo, spaces)?;
        drafts = drafts_to_move(repo, spaces, &d.head, &d.theirs)?;
        // `from` last: it is what says a sync is under way
        let kept = drafts.iter().flat_map(|x| [(format!("{}-{}", backup, x.short), &x.tip), (format!("{}/was/{}", WORKING_REFS, x.short), &x.tip)]);
        for (name, at) in kept.chain([(backup.clone(), &d.head), (format!("{}/onto", WORKING_REFS), &d.theirs), (format!("{}/from", WORKING_REFS), &d.head)]) {
            if h.tip(repo, &name)?.as_ref() != Some(at) {
                if let Err(e) = h.update_ref(repo, &name, at, None, "lorefile: sync, the state before") {
                    stop_working(repo);
                    return Err(format!("sync could not keep the state before it ({}), so it changed nothing", e));
                }
            }
        }
        let laid = lay(repo, spaces, &d.head, &d.theirs, Lay::Bring, &BTreeSet::new()).map_err(|e| {
            if e == OFF {
                return e;
            }
            stop_working(repo);
            format!("{}. Nothing changed here.", e)
        })?;
        if let Err(e) = h.update_ref(repo, "HEAD", &d.theirs, Some(&d.head), "lorefile: sync, lined up with the shared copy") {
            let back = lay(repo, spaces, &d.theirs, &d.head, Lay::Back, &laid.into_iter().collect());
            stop_working(repo);
            return Err(format!("sync could not move the branch ({}){}", e, if back.is_ok() { "; nothing changed here" } else { "" }));
        }
        moment("the branch moved")?;
        h.reset_paths(repo, &laid);
    }
    // where sync left the branch, and the files its saves may have written
    let (mut tip, mut touched, mut grades) = (d.theirs.clone(), BTreeSet::new(), Vec::new());
    let records = match on_top(repo, spaces, &d, &keep, &drafts, &mut done, &mut tip, &mut touched, &mut grades) {
        Ok(records) => records,
        Err(Stop::Refused(why)) if why == OFF => return Err(why),
        Err(why) => {
            // a read that failed right after a commit of sync's own leaves `tip` behind it: then as the next
            // sync would put it back, which looks at each commit
            let back = match restore(repo, spaces, &d.head, &tip, &touched).or_else(|e| put_back_stopped(repo, spaces).map_err(|_| e)) {
                Ok(()) => "Nothing changed here: the space is as it was before the sync.".to_string(),
                Err(e) => format!("Putting the space back did not finish ({}): its state before the sync is kept at {}.", e, backup),
            };
            // event: space_changed — the files moved and are as they were before the sync; no activity line
            crate::events::emit(root, crate::events::saved("person via sync", &[], "Sync stopped and put this space back as it was", None, &[]));
            return match why {
                Stop::Clash(c) => {
                    let change = !c.can_keep_ours;
                    let mut out = stopped(root, label, Done { to_send: done.to_send, to_get: done.to_get, ..Default::default() }, vec![*c], seen);
                    if change {
                        out.said = format!("\"{}\" {}. Leave it out, or change what it needs, then sync again.", out.conflicts[0].ours.change, out.conflicts[0].ours.says.trim_end_matches('.'));
                    }
                    out.said = format!("{} {}", out.said, back);
                    Ok(out)
                }
                Stop::Refused(why) => Err(format!("{}. {}", why.trim_end_matches('.'), back)),
            };
        }
    };
    // all of it is made: from here on a stopped computer leaves a finished sync that only isn't
    // pushed, and the next one sends it
    stop_working(repo);
    // each record names the commit that now holds it; one that made none names none, and one a
    // person left out says sync replaced it
    for (i, id, commit, left) in records {
        if let Some(mut p) = proposals::get(&spaces[i], &id) {
            p.commit = commit;
            if left {
                p.replaced_by = Some("sync".into());
            }
            let _ = proposals::save(&spaces[i], &p);
        }
    }
    drop(_decide);
    forget_old(repo);
    done.backup = Some(backup);
    let mut said = format!("Got {} from {} ({}).", plural(done.got.len(), "change"), label, listed(&done.got));
    let mut counts = vec![format!("got {}", done.got.len())];
    for (list, words, count) in [
        (&done.replayed, "Replayed N of yours on top", "replayed"),
        (&done.carried, "Carried N of your other changes over", "carried"),
        (&done.already_there, "N of yours the shared copy already had", "already there"),
        (&done.left_out, "Left out N of yours, as you chose", "left out"),
        (&done.drafts, "Open drafts moved along: N", "drafts moved"),
    ] {
        if !list.is_empty() {
            said.push_str(&format!(" {} ({}).", words.replace('N', &list.len().to_string()), listed(list)));
            counts.push(format!("{} {}", count, list.len()));
        }
    }
    if !grades.is_empty() {
        said.push_str(&format!(" Both copies graded {}: the shared copy's grade stays.", grades.join(", ")));
    }
    moment("before the push")?;
    match edit::git_push_with(root, edit::NetAsk { token: ask.token, anyway: None }) {
        Ok(_) => {
            done.pushed = true;
            said.push_str(" Pushed: the history is one line again.");
        }
        Err(e) => said.push_str(&format!(" Not pushed: {} This copy is lined up already; sync again once that is fixed.", e.words)),
    }
    done.line = format!("Synced with {}: {}, {}", label, counts.join(", "), if done.pushed { "pushed" } else { "not pushed" });
    done.said = said;
    Ok(done)
}

/// A proposal's record after a sync: its space, its id, the commit that holds it now, and whether a
/// person left it out.
type Record = (usize, String, Option<String>, bool);

/// The branch and the folder are at the shared copy's: each of this copy's changes made again on top,
/// then each open draft. An error leaves everything where it got to, for `restore`: `tip` is where sync
/// left the branch, `touched` the files its saves may have written.
#[allow(clippy::too_many_arguments)] // the sync so far and what it moves; a struct would only rename them
fn on_top(repo: &Path, spaces: &[PathBuf], d: &Diverged, keep: &[(String, Keep)], drafts: &[OpenDraft], done: &mut Done, tip: &mut String, touched: &mut BTreeSet<String>, grades: &mut Vec<String>) -> Result<Vec<Record>, Stop> {
    let h = history::current();
    moment("the files laid")?;
    // the folder now holds exactly what the shared copy does, or git reads a file here another way
    let laid: BTreeSet<String> = h.changed(repo, &d.head, &d.theirs, ".", false, How::Plumb)?.into_iter().map(|(_, p)| p).collect();
    let other: Vec<String> = changed_here(repo)?.into_iter().filter(|p| laid.contains(p)).collect();
    if !other.is_empty() {
        *touched = laid;
        return Err(Stop::Refused(format!("git reads {} another way in this folder than the shared copy holds it (a file marked as a program, or a git filter), so line the two copies up with git", listed(&other))));
    }
    done.written = true;
    done.got = d.their_commits.iter().map(|e| e.subject.clone()).collect();
    let mut records: Vec<Record> = Vec::new();
    for o in &d.ours {
        let subject = o.entry.subject.clone();
        match make_again(repo, spaces, o, &d.same, keep, touched, grades)? {
            Step::Replayed { space, id, commit, dropped } => {
                done.replayed.push(if dropped { format!("{} (part of it)", subject) } else { subject });
                records.push((space, id, commit, false));
            }
            Step::There { space, id } => {
                done.already_there.push(subject);
                records.push((space, id, None, false));
            }
            Step::Carried => done.carried.push(subject),
            Step::Left { id } => {
                done.left_out.push(subject);
                records.extend(id.map(|(space, id)| (space, id, None, true)));
            }
        }
        // one commit of sync's own on top, or none; anything else is somebody's save, which a later
        // refusal must not take back: `tip` then stays behind, and `restore` sees it
        let now = h.resolve(repo, "HEAD", How::Plumb)?;
        if now != *tip && h.log(repo, &LogAsk { rev: &now, limit: Some(1), ..Default::default() }, How::Plumb)?.first().is_some_and(|e| e.parents.first() == Some(tip) && e.body.contains(&o.entry.id)) {
            *tip = now;
        }
        moment("a change made again")?;
    }
    move_drafts(repo, spaces, drafts)?;
    done.drafts = drafts.iter().map(|d| d.short.clone()).collect();
    moment("the drafts moved")?;
    Ok(records)
}

/// Conflicts wait for a person: kept in `.lorefile/sync/<time>.json`, and said.
fn stopped(root: &Path, label: &str, mut done: Done, open: Vec<Conflict>, seen: String) -> Done {
    if let Some(dir) = crate::spaces::own_path(root, "sync").ok().filter(|d| std::fs::create_dir_all(d).is_ok()) {
        let at = chrono::Utc::now();
        let text = serde_json::to_string_pretty(&json!({ "at": at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true), "with": label, "conflicts": open })).unwrap_or_default();
        let _ = edit::write_beside(&dir.join(format!("{}.json", at.format("%Y%m%d-%H%M%S"))), text.as_bytes(), edit::Perms::New);
    }
    done.said = format!("{} both copies changed: keep one side for each, then sync again. Nothing was written.", if open.len() == 1 { "1 item".to_string() } else { format!("{} items", open.len()) });
    done.conflicts = open;
    done.seen = Some(seen);
    done
}

/// Where the command line keeps what it showed, so `--keep` answers that and nothing newer.
fn shown_file(root: &Path) -> PathBuf {
    root.join(".lorefile").join("sync-shown.json")
}

/// The two copies' commits the command line last showed items of, and every item it showed of them.
fn shown(root: &Path) -> Option<(String, Vec<String>)> {
    serde_json::from_str(&std::fs::read_to_string(shown_file(root)).ok()?).ok()
}

/// The command line showed these items: the next `--keep` may answer them, and the ones it showed before
/// while neither copy moved (a file clash or a refused change is only found once the first answers are
/// in). When either moved it starts again, and with nothing to ask it forgets.
pub fn now_shown(root: &Path, done: &Done) {
    let Some(seen) = &done.seen else {
        let _ = std::fs::remove_file(shown_file(root));
        return;
    };
    let mut items = shown(root).filter(|(s, _)| s == seen).map(|(_, items)| items).unwrap_or_default();
    for c in &done.conflicts {
        if !items.contains(&c.item) {
            items.push(c.item.clone());
        }
    }
    if crate::spaces::lorefile_dir(root).is_err() {
        return;
    }
    let _ = edit::write_beside(&shown_file(root), json!((seen, items)).to_string().as_bytes(), edit::Perms::New);
}

/// What the command line showed, when every item answered was in it. An item is printed on one line, so
/// each answer is given the item's own name again.
pub fn last_shown(root: &Path, keep: &mut [(String, Keep)]) -> Option<String> {
    let (seen, items) = shown(root)?;
    for (item, _) in keep.iter_mut() {
        *item = items.iter().find(|s| one_line(s) == one_line(item))?.clone();
    }
    Some(seen)
}

/// The shells a printed command is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shell {
    /// sh, bash, zsh
    Unix,
    /// cmd.exe and PowerShell, which share no way to quote every character.
    Windows,
}

impl Shell {
    pub fn here() -> Shell {
        if cfg!(windows) { Shell::Windows } else { Shell::Unix }
    }
}

/// A word of a command a person may paste into a shell: it can hold the other copy's text, so nothing in
/// it is the shell's to read. `None` where that can't be promised: on Windows, anything but plain
/// characters in double quotes. A `\` is plain there, except last in a word: the program would read it and
/// the closing quote as a quote in the word.
pub fn shell_word(t: &str, shell: Shell) -> Option<String> {
    let plain = |t: &str, also: &str| t.chars().all(|c| c.is_ascii_alphanumeric() || " ._:/-".contains(c) || also.contains(c));
    if shell == Shell::Windows {
        return (plain(t, "\\") && !t.ends_with('\\')).then(|| format!("\"{}\"", t));
    }
    let t = for_terminal(t);
    Some(if plain(&t, "") { format!("\"{}\"", t) } else { format!("'{}'", t.replace('\'', "'\\''")) })
}

/// The whole command that answers what was just listed, with these options of `lorefile sync` (`--dir` and
/// its folder). Answers are taken all at once, so it repeats the ones `given` that counted and settled
/// their item. Where a word of it can't be written for the shell there is no command, and it says where
/// to answer instead.
pub fn answer_command(options: &[(&str, Option<&str>)], given: &[(String, Keep)], open: &[Conflict], shell: Shell) -> String {
    let side = |k: &Keep| json!(k).as_str().unwrap_or_default().to_string();
    let to_fill = open.iter().any(|c| c.can_keep_ours);
    let given: Vec<_> = given.iter().filter(|(i, _)| open.iter().all(|c| c.item != *i)).collect();
    let options = options.iter().map(|(flag, value)| value.map_or(Some(format!(" {}", flag)), |v| Some(format!(" {} {}", flag, shell_word(v, shell)?))));
    let keeps = given.iter().map(|(i, k)| (i, side(k))).chain(open.iter().map(|c| (&c.item, if c.can_keep_ours { "SIDE".into() } else { side(&Keep::Theirs) }))).map(|(i, k)| Some(format!(" --keep {} {}", k, shell_word(&one_line(i), shell)?)));
    let Some(words) = options.chain(keeps).collect::<Option<String>>() else {
        return "Answer on the page's Share card instead (lorefile serve --allow-edit): a name or a folder here has a character that a command line on Windows could read as its own.".into();
    };
    format!("To answer, run this{}{}:\n  lorefile sync{}", if to_fill { " with a side in place of each SIDE" } else { "" }, if given.is_empty() { "" } else { " (it repeats your answers so far: they are taken all at once)" }, words)
}

/// Drop the backups of syncs over 30 days old.
fn forget_old(repo: &Path) {
    let h = history::current();
    let cut = chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS);
    for r in h.refs(repo, &[BACKUP_REFS.to_string()]).unwrap_or_default() {
        let stamp = r.name.strip_prefix(BACKUP_REFS).unwrap_or("").trim_start_matches('/');
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(stamp.get(..15).unwrap_or(stamp), "%Y%m%d-%H%M%S") {
            if t.and_utc() < cut {
                let _ = h.delete_ref(repo, &r.name, &r.id);
            }
        }
    }
}

/// `lorefile sync --forget`: drop every sync backup now; the old commits then go with git's own
/// clean-up.
pub fn forget(root: &Path, spaces_root: &Path) -> Result<String, String> {
    let repo = edit::own_repo(root, spaces_root)?;
    let h = history::current();
    let rows = h.refs(&repo, &[BACKUP_REFS.to_string()])?;
    for r in &rows {
        h.delete_ref(&repo, &r.name, &r.id)?;
    }
    Ok(if rows.is_empty() { "No sync backups to drop.".into() } else { format!("Dropped {}.", plural(rows.len(), "sync backup")) })
}

/// Text another copy may have written (a commit's subject, a name, a description), for a terminal:
/// without the characters that move its cursor, change its colours or turn its text around. Lines stay
/// lines.
pub fn for_terminal(t: &str) -> String {
    t.chars().filter(|c| *c == '\n' || *c == '\t' || !(c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))).collect()
}

/// `for_terminal`, on one line: what can't pass for another line of what Lorefile says.
pub fn one_line(t: &str) -> String {
    for_terminal(t).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A conflict as the CLI prints it: each side's words on one line of their own, so they can't pass for
/// another line of it. Its last line has the item to paste, where the shell can be given it.
pub fn conflict_text(c: &Conflict, shell: Shell) -> String {
    let clean = |s: &Side| Side { change: one_line(&s.change), by: one_line(&s.by), at: one_line(&s.at), says: one_line(&s.says) };
    let (item, ours, theirs) = (one_line(&c.item), clean(&c.ours), clean(&c.theirs));
    let line = "-".repeat(65);
    let side = |name: &str, s: &Side| {
        let who = [s.by.as_str(), s.at.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(", ");
        format!("{}{}:\n  {}\n  \"{}\"", name, if who.is_empty() { String::new() } else { format!(" ({})", who) }, s.change, s.says)
    };
    let sides: &[&str] = if !c.can_keep_ours {
        &["theirs"]
    } else if c.both { &["ours", "theirs", "both"] } else { &["ours", "theirs"] };
    let choices = match shell_word(&item, shell) {
        Some(word) => format!("{}  {}", sides.iter().map(|s| format!("--keep {}", s)).collect::<Vec<_>>().join(" | "), word),
        None => format!("Keep {} on the Share card.", sides.join(" or ")),
    };
    format!("Conflict: {}\n{}\n{}\n{}\n{}\n{}", item, line, side("Here", &ours), side("Shared copy", &theirs), line, if c.note.is_empty() { choices } else { format!("{}\n{}", one_line(&c.note), choices) })
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
