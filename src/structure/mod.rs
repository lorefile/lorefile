//! Changing a workspace's spaces on your branch (specs/2026-12-18-changing-spaces-on-your-branch.md).
//!
//! A person makes a space, moves definitions between spaces, merges one space into another or splits one, all on
//! their branch: their branch in each space it touches (`drafts/<id>`, as My branch keeps it) plus one record at
//! the workspace's level that ties them together ([`Record`], kept through [`records::Records`]). Their own AIs
//! read the new shape at once, through the per-space view My branch already lays over `main`; everyone else
//! reads `main` until one Publish puts it all live, in an order that never loses a definition (`publish`).
//!
//! - `moves`: a move, its stub and its pointers, committed on both branches.
//! - `publish`: the five steps, the "publish in progress" record, and finishing one somebody began.
//! - `update`: Update my branch, following moves.
//! - `undo`: a move, a merge or all of it taken back, in every space or in none.
//! - `card`: the one review card for the whole branch.
//!
//! Who opens a space on a branch is said by [`hidden`], which every list and route asks through `Reach`.

pub mod card;
pub mod moves;
pub mod publish;
pub mod records;
pub mod shape;
pub mod suggest;
pub mod undo;
pub mod update;
#[cfg(test)]
mod tests;

use crate::api::{Access, Role};
use crate::branch::{self, Repo};
use crate::spaces::Registry;
use records::{Records, Swap};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The record's layout this Lorefile writes and reads.
pub const VERSION: u32 = 1;

/// A person's branch's structure, at the workspace's level: `branch-<draft>.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u32,
    /// The id in `drafts/<id>`, in every space the branch touches.
    pub draft: String,
    /// The person, as their page writes by ("Priya").
    pub person: String,
    /// When the first structure change was made (ISO 8601).
    pub began: String,
    /// Spaces made on this branch.
    #[serde(default)]
    pub spaces: Vec<NewSpace>,
    /// Definitions moved, one entry each.
    #[serde(default)]
    pub moves: Vec<Move>,
    /// Spaces merged into another.
    #[serde(default)]
    pub merges: Vec<Merge>,
    /// Rules in other spaces pointed at a moved definition's new home.
    #[serde(default)]
    pub pointed: Vec<Pointed>,
    /// Update my branch found a change on main and on the branch to one moved definition: waits for a choice.
    #[serde(default)]
    pub clashes: Vec<Clash>,
    /// Asked for a review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<Asked>,
    /// A reviewer's "Not now", with the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_now: Option<Asked>,
}

/// A space made on a branch: its folder is there; it goes live at Publish.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewSpace {
    pub id: String,
    pub name: String,
    /// Who opens it once live, besides its maker, the owner and everybody set to every space.
    #[serde(default)]
    pub open: Vec<Open>,
    /// Publish's first step made it live.
    #[serde(default)]
    pub live: bool,
}

/// One person's role in a new space.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub name: String,
    pub role: Role,
}

/// One definition moved.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Move {
    /// The change it was made in (`m-…`): several definitions moved at once share it.
    pub id: String,
    /// entity, term, metric, action, guardrail, function
    pub kind: String,
    /// Its name where it came from.
    pub name: String,
    pub from: String,
    pub to: String,
    /// The file it was in, in `from`.
    pub file: String,
    /// The file it is in, in `to`.
    pub to_file: String,
    /// Its name at the new home, when a merge kept both and renamed this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed: Option<String>,
    /// It replaces the new home's own definition of the same name (a merge's "take theirs").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaces: bool,
    /// A retired stub stays in `from`, pointing here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stub: bool,
    /// Part of the merge of `from` (nothing is taken out of `from`: it is archived whole).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merge: bool,
    pub by: String,
    pub at: String,
    /// The save that brought it in, on the branch in `to` (`s-…`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub in_save: String,
    /// The save that took it out of `from`; empty in a merge.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub out_save: String,
    /// `from`'s main when it was moved, or when Update my branch last followed it: what a change on main is
    /// measured from.
    #[serde(default)]
    pub base: String,
    /// What it came with: the entity a guardrail, a word or a link belongs to, which was moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// The sources copied into `to` for this change, kept in `from` too (on the change's first entry).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copied: Vec<String>,
    /// The area it is in at the new home (an entity keeps its area's name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    /// It was checked against `from`'s data: at the new home it is graded again at Publish, and checked there again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// The new home had an entity of this name, and this one's rows were added to it (0.4.38).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    /// The rows a joined move brought, by key: what taking main's, or a second look at main, tells from the new home's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<String>,
    /// What a joined move left behind, in words: the new home keeps its own descriptions ("acme-internal keeps its own
    /// words for Contact and role"). Empty when the two said the same.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kept: String,
}

impl Move {
    /// Its name at the new home.
    pub fn new_name(&self) -> &str {
        self.renamed.as_deref().unwrap_or(&self.name)
    }
}

/// A space merged into another: everything of its own moves, then it is archived at Publish.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Merge {
    pub from: String,
    pub into: String,
    /// The same name on both sides: what to do with each.
    #[serde(default)]
    pub same: Vec<Same>,
    /// The people who open `from` and not `into`, by name: whether to give them the same role there.
    #[serde(default)]
    pub people: Vec<String>,
    /// The answer to that: `None` while not asked yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_people: Option<bool>,
    /// What stays in the archived space (kinds a merge doesn't move), in words.
    #[serde(default)]
    pub stays: Vec<String>,
    /// `from`'s main when it was merged, or at the last Update my branch: what is new since is measured from it.
    #[serde(default)]
    pub base: String,
}

/// One name in both spaces of a merge.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Same {
    pub kind: String,
    pub name: String,
    /// `keep` (the space's own stays), `take` (the merged one's replaces it), `both` (it moves as `rename`);
    /// `None` until a person chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename: Option<String>,
    /// The move the choice made (`take`, `both`), so a changed choice takes it back out first.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "move")]
    pub move_id: Option<String>,
}

/// A rule in another space pointed at a moved definition's new home.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pointed {
    pub space: String,
    pub file: String,
    /// The guardrail's id.
    pub rule: String,
    pub was: String,
    pub now: String,
    /// The move it follows.
    #[serde(rename = "move")]
    pub move_id: String,
    /// The save that changed it, on the branch in `space`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub save: String,
}

/// A moved definition changed on main and on the branch since the branch began; or one whose rows the branch put into
/// another entity changed on main since (`Move.joined`): then `mine` is it as the branch took it, with its rows as they
/// are at the new home, and `main` is empty when main took it out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Clash {
    pub kind: String,
    pub name: String,
    /// The space where main changed it (its old home).
    pub from: String,
    /// Where it is on the branch.
    pub to: String,
    /// Main's text of it, as YAML.
    pub main: String,
    /// The branch's, as YAML.
    pub mine: String,
}

/// An ask for review, or a "Not now".
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    pub by: String,
    pub at: String,
    #[serde(default)]
    pub says: String,
    /// What the branch was when asked (`publish::seen`): an Accept of a branch changed since must have looked again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub seen: String,
}

impl Record {
    pub fn new(draft: &str, person: &str) -> Record {
        Record { version: VERSION, draft: draft.to_string(), person: person.to_string(), began: crate::proposals::now(), ..Default::default() }
    }

    /// Nothing on it any more: the record can go.
    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty() && self.moves.is_empty() && self.merges.is_empty() && self.pointed.is_empty()
    }

    /// The spaces it touches, in the order of Publish: new ones, where things go, where they leave, the rest.
    pub fn touched(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |s: &str| {
            if !out.iter().any(|x| x == s) {
                out.push(s.to_string());
            }
        };
        self.spaces.iter().for_each(|s| add(&s.id));
        self.moves.iter().for_each(|m| add(&m.to));
        self.merges.iter().for_each(|m| add(&m.into));
        self.moves.iter().for_each(|m| add(&m.from));
        self.merges.iter().for_each(|m| add(&m.from));
        self.pointed.iter().for_each(|p| add(&p.space));
        out
    }

    /// Whether `id` was made on this branch and is not live yet.
    pub fn makes(&self, id: &str) -> bool {
        self.spaces.iter().any(|s| s.id == id && !s.live)
    }
}

/// The record's name for a branch: `branch-<draft>.json`, or `branch-h<16 hex>.json` for a draft whose id a
/// workspace file can't carry (an app's person's `host--…` id is long): the record says the draft inside.
pub fn name_of(draft: &str) -> String {
    let plain = format!("branch-{}.json", draft);
    if records::ok_name(&plain) {
        return plain;
    }
    use sha2::Digest;
    let h: String = sha2::Sha256::digest(draft.as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect();
    format!("branch-h{}.json", h)
}

/// A person's record and its version; `None` when their branch changes no space's structure.
pub fn load(records: &dyn Records, draft: &str) -> Result<Option<(Record, String)>, String> {
    let Some((text, v)) = records.read(&name_of(draft))? else { return Ok(None) };
    let r: Record = serde_json::from_str(&text).map_err(|e| format!("the record of {}'s branch could not be read: {}", draft, e))?;
    if r.version != VERSION {
        return Err(format!("the record of {}'s branch is version {}, and this Lorefile reads version {}", draft, r.version, VERSION));
    }
    Ok(Some((r, v)))
}

/// Every branch's record, with its version.
pub fn all(records: &dyn Records) -> Vec<(Record, String)> {
    let read = |n: &str| -> Option<(Record, String)> {
        let (text, v) = records.read(n).ok()??;
        let r: Record = serde_json::from_str(&text).ok()?;
        (r.version == VERSION).then_some((r, v))
    };
    records.list("branch-").unwrap_or_default().iter().filter_map(|n| read(n)).collect()
}

/// Change a person's record: read it (or start it), let `f` change it, write it if nobody else did meanwhile,
/// trying again a few times. An empty record is removed. Returns what `f` returned and the record as written.
pub fn change<T>(records: &dyn Records, draft: &str, person: &str, mut f: impl FnMut(&mut Record) -> Result<T, String>) -> Result<(T, Record), String> {
    let name = name_of(draft);
    for _ in 0..8 {
        let (mut r, was) = match load(records, draft)? {
            Some((r, v)) => (r, Some(v)),
            None => (Record::new(draft, person), None),
        };
        let out = f(&mut r)?;
        let done = if r.is_empty() {
            match &was {
                Some(v) => records.remove(&name, v),
                None => Ok(()),
            }
        } else {
            let text = serde_json::to_string_pretty(&r).map_err(|e| e.to_string())? + "\n";
            records.write(&name, &text, was.as_deref()).map(|_| ())
        };
        match done {
            Ok(()) => return Ok((out, r)),
            Err(Swap::Moved) => continue,
            Err(Swap::Failed(e)) => return Err(e),
        }
    }
    Err("others are changing this branch's record right now, so this was not saved; try again".into())
}

/// Who is looking, for [`hidden`].
pub enum Viewer<'a> {
    /// The workspace's owner on the page: sees every space on a branch.
    Owner,
    /// A person on the page, by their draft's id, with what they open.
    Person { draft: &'a str, access: &'a Access },
    /// An AI: sees a space on a branch only when it is its own person's (`draft`).
    Ai { draft: Option<&'a str> },
}

/// The spaces on somebody's branch that `who` must not see (Part 2): every space made on a branch and not live
/// yet, unless it is `who`'s own branch's, `who` is the owner, or `who` could accept that branch (an Editor or
/// Owner in every space it touches). A record that can't be read hides nothing it can't name.
pub fn hidden(records: &dyn Records, who: Viewer) -> Vec<String> {
    let mut out = Vec::new();
    if matches!(who, Viewer::Owner) {
        return out;
    }
    for (r, _) in all(records) {
        let made: Vec<&NewSpace> = r.spaces.iter().filter(|s| !s.live).collect();
        if made.is_empty() {
            continue;
        }
        let sees = match &who {
            Viewer::Owner => true,
            Viewer::Person { draft, access } => *draft == r.draft || r.touched().iter().all(|id| access.role_in(id).is_some_and(|role| role >= Role::Editor)),
            Viewer::Ai { draft } => *draft == Some(r.draft.as_str()),
        };
        if !sees {
            out.extend(made.iter().map(|s| s.id.clone()));
        }
    }
    out
}

/// A plain folder's list of spaces: `id` marked as made on `by`'s branch, or (`None`) its entry gone, as a live
/// space has none there. A space published with the internal mark (customer keys, Part 4.1) keeps it: its entry stays,
/// live, marked, so publishing never takes the mark off (the 0.4.29 security review, S1). One whose folder is gone
/// (taken back) leaves the list whole. A bucket's list is changed by `bucket::relist` instead.
pub fn list_branch(root: &Path, id: &str, by: Option<&str>) -> Result<(), String> {
    let still_there = crate::spaces::has_manifest(&root.join(id));
    crate::space_list::change(root, |l| {
        match by {
            Some(b) => {
                let e = l.spaces.entry(id.to_string()).or_default();
                e.state = crate::space_list::State::Branch;
                e.by = Some(b.to_string());
            }
            None => match l.spaces.get_mut(id).filter(|e| e.state == crate::space_list::State::Branch) {
                Some(e) if e.internal && still_there => *e = crate::space_list::Entry { internal: true, ..Default::default() },
                Some(_) => {
                    l.spaces.remove(id);
                }
                None => {}
            },
        }
        Ok(())
    })
}

/// [`hidden`], failing closed (engineering review S3, security review S7): a space the workspace's list says is on a
/// branch, which no record this Lorefile can read accounts for (a record that can't be read, or of a newer
/// Lorefile), is hidden from everybody but the owner.
pub fn hidden_listed(records: &dyn Records, who: Viewer, on_branch: &[String]) -> Vec<String> {
    if matches!(who, Viewer::Owner) {
        return Vec::new();
    }
    let known: Vec<String> = all(records).into_iter().flat_map(|(r, _)| r.spaces.into_iter().filter(|s| !s.live).map(|s| s.id)).collect();
    let mut out = hidden(records, who);
    for id in on_branch {
        if !known.contains(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// What a person who couldn't accept a branch's space is told about it: nothing (it isn't there).
/// The sentence a per-space Publish, Discard or Take out gets when the branch changes structure there
/// (decision 9); `None` when it may go ahead.
pub fn guard(records: &dyn Records, draft: &str, space: &str) -> Option<String> {
    // a record that can't be read refuses, never lets a per-space Publish leave something in neither place
    let (r, _) = match load(records, draft) {
        Ok(Some(x)) => x,
        Ok(None) => return None,
        Err(e) => return Some(format!("{}: nothing is published in one space until it can be read again", e)),
    };
    r.touched().iter().any(|s| s == space).then(|| format!("Your branch changes spaces ({}), and {} is one of them: publish it as one, from the banner at the top (Publish, or Ask for review), so nothing is in neither place.", card::headline_short(&r), space))
}

/// One save of one space, or of the workspace's own files (its lists, its `workspace-*.json`): what a workspace kept
/// in a bucket keeps whole (slice B, its decision 12: a request saves one space). Every change of structure is a run of
/// these, each touching one space's branch or the records only, so the same code works on a plain folder and a bucket.
pub trait Saves {
    /// Do `f` as one save. A bucket may do it again after another server saved first: `f` reads what is there each
    /// time. An error from `f` is the save's.
    fn save(&self, f: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String>;
}

/// A plain folder: a save is just doing it.
pub struct Plain;

impl Saves for Plain {
    fn save(&self, f: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        f()
    }
}

/// What a structure change needs from the server it runs on.
pub struct Ws<'a> {
    /// The workspace's folder.
    pub root: &'a Path,
    pub reg: &'a Mutex<Registry>,
    pub records: &'a dyn Records,
    /// How one save is made: `Plain`, or a bucket's `home.write` (the server's).
    pub saves: &'a dyn Saves,
}

impl Ws<'_> {
    fn reg(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.reg.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Do `f` as one save (`Saves`).
    pub fn save(&self, mut f: impl FnMut() -> Result<(), String>) -> Result<(), String> {
        self.saves.save(&mut f)
    }

    /// Change a person's record (`change`) as one save of the workspace's own files.
    pub fn record<T>(&self, draft: &str, person: &str, mut f: impl FnMut(&mut Record) -> Result<T, String>) -> Result<(T, Record), String> {
        let mut out: Option<(T, Record)> = None;
        self.save(|| {
            out = Some(change(self.records, draft, person, &mut f)?);
            Ok(())
        })?;
        out.ok_or_else(|| "the record was not saved".to_string())
    }

    /// Whether this workspace is kept in a bucket that lists its spaces (slice B): its list says which space is on a
    /// branch, live or archived.
    pub fn listed(&self) -> bool {
        crate::space_list::in_bucket(self.root)
    }

    /// A space of the workspace's own (never a shipped one), by id: its folder.
    pub fn dir_of(&self, id: &str) -> Result<PathBuf, String> {
        let r = self.reg();
        match r.info(id) {
            Some(s) if s.builtin => Err(format!("{} ships with Lorefile and stays as it is: nothing moves into or out of it", id)),
            Some(s) => Ok(s.dir.clone()),
            None => Err(format!("no space named '{}'", id)),
        }
    }

    /// A space's own history, where branches are: refused for one that has none.
    pub fn repo_of(&self, id: &str) -> Result<(PathBuf, Repo), String> {
        let dir = self.dir_of(id)?;
        match Repo::of(&dir, self.root) {
            Ok(Some(r)) => Ok((dir, r)),
            Ok(None) => Err(format!("{} has no history of its own, so it has no branches: a change of structure needs one in every space it touches", id)),
            Err(e) => Err(if crate::edit::is_silent(&e) { crate::edit::git_silent_save() } else { e }),
        }
    }

    /// The workspace's own spaces, by id, with their folders.
    pub fn own(&self) -> Vec<(String, PathBuf)> {
        self.reg().user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect()
    }
}

/// A space as a person's branch has it: main with their draft laid over it.
pub struct View {
    pub id: String,
    pub dir: PathBuf,
    pub repo: Repo,
    pub draft: Option<branch::Draft>,
    pub ont: crate::ontology::Ontology,
}

impl View {
    pub fn of(ws: &Ws, id: &str, draft: &str) -> Result<View, String> {
        let (dir, repo) = ws.repo_of(id)?;
        let d = branch::draft(&repo, draft).map_err(|e| if crate::edit::is_silent(&e) { crate::edit::git_silent_save() } else { e })?;
        let ov = d.as_ref().map(|d| d.overrides()).unwrap_or_default();
        // as the person reads it: each base with their branch of it (0.4.33)
        let ont = crate::compose::on_branch(draft, || crate::edit::compile_many(&dir, &ov)).map_err(|e| format!("{} does not load: {:#}", id, e))?;
        Ok(View { id: id.to_string(), dir, repo, draft: d, ont })
    }

    /// A file's text as the branch has it.
    pub fn text(&self, rel: &str) -> Option<String> {
        if let Some(d) = &self.draft {
            if let Some((_, t)) = d.files.iter().find(|(f, _)| f == rel) {
                return t.clone();
            }
        }
        crate::store::read(&self.dir, rel).ok()
    }

    /// What the branch's files are over main, with `more` laid on top.
    pub fn with(&self, more: &[(String, Option<String>)]) -> crate::loader::Overrides {
        let mut ov = self.draft.as_ref().map(|d| d.overrides()).unwrap_or_default();
        for (f, t) in more {
            ov.insert(f.clone(), t.clone());
        }
        ov
    }
}

/// The errors a space has with these files laid over it: (code, message, file).
pub fn errors(dir: &Path, ov: &crate::loader::Overrides) -> Result<Vec<(String, String, String)>, String> {
    let (_, report) = crate::edit::check_many(dir, ov).map_err(|e| format!("{:#}", e))?;
    let mut out: Vec<(String, String, String)> = report.diags.iter().filter(|x| x.level == crate::validate::Level::Error).map(|x| (x.code.to_string(), x.message.clone(), x.file.clone())).collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// The errors `after` has that `before` hadn't.
pub fn new_errors(before: &[(String, String, String)], after: &[(String, String, String)]) -> Vec<(String, String, String)> {
    after.iter().filter(|e| !before.contains(e)).cloned().collect()
}

/// Commit `files` on the person's branch in a space (making it from main's tip when there is none), with this
/// message: the folder stays on main. Returns (the branch's tip before, the new tip).
pub fn commit_on(v: &View, draft: &str, files: &[(String, Option<String>)], by: &str, message: &str) -> Result<(Option<String>, String), String> {
    commit_in(&v.repo, draft, files, by, message)
}

/// `commit_on`, with the space's history alone.
pub fn commit_in(repo: &Repo, draft: &str, files: &[(String, Option<String>)], by: &str, message: &str) -> Result<(Option<String>, String), String> {
    let refname = repo.refname(branch::Kind::Draft, draft)?;
    let lock = crate::edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let was = repo.tip(&refname)?;
    let parent = match &was {
        Some(t) => t.clone(),
        None => repo.head()?,
    };
    // a commit's first line is one line (0.4.36 security re-check): these messages are a subject and, last, one
    // line of Lorefile's own (`Lorefile-Move: …`), so a definition's name with line breaks never reaches the body
    let message = match message.trim_end().rsplit_once("\n\n") {
        Some((subject, last)) if !last.contains('\n') && last.contains(": ") => format!("{}\n\n{}", crate::edit::one_line(subject), last),
        _ => crate::edit::one_line(message),
    };
    let c = repo.commit(&parent, &[&parent], files, by, None, &message)?;
    repo.set(&refname, &c, was.as_deref())?;
    Ok((was, c))
}

/// The commit on a person's branch in a space that a step of a structure change made already: its subject starts
/// `subject` and it ends `Lorefile-Move: <id>`. What makes each step safe to run again (a bucket's retry, a server
/// finishing what another began).
pub fn committed(repo: &Repo, draft: &str, id: &str, subject: &str) -> Result<Option<String>, String> {
    let Some(d) = branch::draft(repo, draft)? else { return Ok(None) };
    let range = format!("{}..{}", d.base, d.tip);
    let rows = crate::history::current().log(&repo.top, &crate::history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, crate::history::How::Plumb)?;
    let mark = format!("{}: {}", TRAILER, id);
    // the subject as `commit_in` wrote it: on one line
    let subject = crate::edit::one_line(subject);
    Ok(rows.into_iter().find(|e| e.subject.starts_with(&subject) && e.body.lines().any(|l| l.trim() == mark)).map(|e| e.id))
}

/// A short random id: `m-` and 8 hex digits.
pub fn new_id(prefix: &str) -> String {
    use sha2::Digest;
    let seed = format!("{}-{}-{:?}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0), std::thread::current().id());
    let h: String = sha2::Sha256::digest(seed.as_bytes()).iter().take(4).map(|b| format!("{:02x}", b)).collect();
    format!("{}-{}", prefix, h)
}

/// The trailer every commit of a structure change ends with.
pub const TRAILER: &str = "Lorefile-Move";

/// The words for a kind, as a person reads them.
pub fn kind_words(kind: &str) -> &'static str {
    match kind {
        "term" => "word",
        "entity" => "entity",
        "metric" => "metric",
        "action" => "action",
        "guardrail" => "guardrail",
        "function" => "function",
        _ => "definition",
    }
}

/// "2 definitions", "1 definition".
pub fn count(n: usize, one: &str) -> String {
    format!("{} {}{}", n, one, if n == 1 { "" } else { "s" })
}
