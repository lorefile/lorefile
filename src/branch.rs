//! Branches, without ever switching the folder (specs/2026-11-28-history-branches-identity.md,
//! Part 2, and the readiness spec's Part 8).
//!
//! A space's folder always has `main` checked out, and that is what agents, the MCP server and
//! every other reader get. A person's unpublished edits live on `drafts/<name>`, an agent's waiting
//! proposal on `proposals/<id>`, a bulk import on `imports/<id>`. They are made with git's own
//! plumbing (a temporary index, `hash-object`, `commit-tree`, `update-ref`), never by checking
//! anything out, so nobody can catch the folder half way through a switch. A branch reaches `main`
//! the way any change does: its files go through the save gate and are written, and the commit is a
//! merge with the branch's tip as its second parent (`merge_into_head`).
//!
//! Every step goes through the history backend (`crate::history`): with the git program, the time
//! limit and back-off of a plumbing step. The ref is moved last, so a
//! branch git stopped answering about is made whole or not at all: what is left behind is objects
//! nobody points at, which git tidies away by itself.
//!
//! Only a space whose history is its own repository gets branches (`Repo::of`); a space inside
//! another project's repository is left alone, as its history is.

use crate::edit;
use crate::history::{self, How};
use crate::loader::Overrides;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a branch holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A person's edits from the page, not published yet.
    Draft,
    /// An agent's proposal waiting for a person.
    Proposal,
    /// A bulk import waiting for a person.
    Import,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Draft, Kind::Proposal, Kind::Import];

    /// The folder of branch names: `drafts`, `proposals`, `imports`.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Draft => "drafts",
            Kind::Proposal => "proposals",
            Kind::Import => "imports",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Draft => "draft",
            Kind::Proposal => "proposal",
            Kind::Import => "import",
        }
    }

    fn of(short: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| short.starts_with(&format!("{}/", k.folder())))
    }
}

/// A space's own repository, with a branch checked out: where its branches live.
#[derive(Debug, Clone)]
pub struct Repo {
    /// The repository's top folder.
    pub top: PathBuf,
    /// The space folder inside it, with a slash: "" when the space is the repository.
    prefix: String,
    /// The space in branch names when several spaces share one repository (the folder of
    /// spaces): `drafts/brand/vinay`. Empty when the space has a repository of its own.
    scope: String,
    /// The branch the folder has checked out: `main` (`master` in an older repository).
    pub main: String,
}

/// The `drafts/<name>` part for a person's name: lower case, dashes ("Vinay K" → `vinay-k`).
pub fn draft_id(name: &str) -> String {
    let who = crate::trust::who_said(name);
    let s = crate::spaces::slug(&who);
    if !s.is_empty() {
        return s;
    }
    // a name with no ASCII letter or digit still gets a stable branch of its own
    let h: u64 = who.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("person-{:08x}", h as u32)
}

/// The draft of somebody the app that runs Lorefile inside it signed in (#113): `host--`, their name's
/// draft, and a mark of their exact name and the sign-in that vouched for it, 64 bits (`host--maya-` and
/// 16 hex digits), so no name is found to match another's by trying names one after another. No
/// typed name's draft can be one (a name's never has two `-` in a row), so nobody types their way onto
/// it, and two people the app names "Maya" and "maya", or two sign-ins' "Maya", have one each.
pub fn host_draft_id(name: &str, verified_by: &str) -> String {
    use sha2::Digest;
    let mark: String = sha2::Sha256::digest(format!("{}\n{}", verified_by, name).as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect();
    format!("host--{}-{}", draft_id(name), mark)
}

/// A branch id as git accepts it in a ref name: letters, digits, `-`, `_`, `.`.
fn safe_id(id: &str) -> Result<String, String> {
    let ok = !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !id.starts_with(['-', '.']) && !id.ends_with(".lock") && !id.contains("..");
    if ok {
        Ok(id.to_string())
    } else {
        Err(format!("`{}` can't be a branch name", id))
    }
}

/// Who made a branch, as History says it: "Vinay", "Claude Code", "an agent".
pub(crate) fn who_words(author: &str) -> String {
    if author.to_ascii_lowercase().starts_with("agent") {
        // the words every screen uses (0.4.21): "ChatGPT for Priya Shah" once the server ties the sign-in (`tie_who`)
        let a = crate::review::who_for(author, &[]);
        if a == "An agent" { "an agent".into() } else { a }
    } else {
        crate::trust::who_said(author)
    }
}

/// The line a merge commit ends with, naming the branch it brought in.
pub fn merged_trailer(branch: &str) -> String {
    format!("Merged {}", branch)
}

/// The branch a merge commit's message names (`merged_trailer`), if any.
pub fn merged_line(body: &str) -> Option<String> {
    body.lines().rev().map(str::trim).find_map(|l| l.strip_prefix("Merged ").filter(|b| Kind::of(b).is_some()).map(|b| b.to_string()))
}

impl Repo {
    /// The space's own repository and the branch its folder has checked out; `Ok(None)` when the
    /// space has no repository of its own (none, another project's, no git) or the folder is on
    /// no branch; `Err(GIT_SILENT)` when git did not answer.
    pub fn of(dir: &Path, spaces_root: &Path) -> Result<Option<Repo>, String> {
        let top = match edit::home(dir, spaces_root) {
            edit::Home::Own(top) => top,
            edit::Home::Unknown => return Err(edit::GIT_SILENT.into()),
            _ => return Ok(None),
        };
        let head = match history::current().symbolic_head(&top) {
            Ok(h) => h,
            Err(e) if edit::is_silent(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        let Some(main) = head.strip_prefix("refs/heads/").map(|m| m.to_string()) else { return Ok(None) };
        let d = edit::canon(dir);
        let rel = d.strip_prefix(&top).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        let (prefix, scope) = if rel.is_empty() {
            (String::new(), String::new())
        } else {
            let name = d.file_name().map(|n| crate::spaces::slug(&n.to_string_lossy())).unwrap_or_default();
            (format!("{}/", rel), format!("{}/", if name.is_empty() { "space".to_string() } else { name }))
        };
        Ok(Some(Repo { top, prefix, scope, main }))
    }

    /// A path relative to the repository's top as the space has it (`types/order.yaml`); `None` for a
    /// file outside the space.
    pub(crate) fn rel(&self, path: &str) -> Option<String> {
        path.strip_prefix(self.prefix.as_str()).map(str::to_string)
    }

    /// The space's folder: where its files are, the repository's top when it is the space.
    pub(crate) fn space_dir(&self) -> PathBuf {
        self.top.join(&self.prefix)
    }

    /// The full ref of a branch: `refs/heads/proposals/p-20261128-1`.
    pub fn refname(&self, kind: Kind, id: &str) -> Result<String, String> {
        Ok(format!("refs/heads/{}/{}{}", kind.folder(), self.scope, safe_id(id)?))
    }

    /// The full ref of a name in a folder that holds no `Kind` of branch (`releases/`, `crate::releases`):
    /// this space's scope included, as `refname` gives it.
    pub(crate) fn ref_in(&self, folder: &str, id: &str) -> Result<String, String> {
        Ok(format!("refs/heads/{}/{}{}", folder, self.scope, safe_id(id)?))
    }

    /// What `refs` is asked for to list such a folder in this space.
    pub(crate) fn pattern_in(&self, folder: &str) -> String {
        format!("refs/heads/{}/{}", folder, self.scope.trim_end_matches('/')).trim_end_matches('/').to_string()
    }

    /// Whether a name read from such a folder (`releases/brand/december`, shortened) is this space's: in a
    /// repository of its own, a name with a slash after the folder belongs to no space of ours.
    pub(crate) fn owns(&self, short: &str) -> bool {
        let rest = short.split_once('/').map(|(_, r)| r).unwrap_or(short);
        match rest.strip_prefix(self.scope.as_str()) {
            Some(id) => !id.is_empty() && !id.contains('/'),
            None => false,
        }
    }

    /// The name people see: `proposals/p-20261128-1`.
    pub fn short(refname: &str) -> String {
        refname.trim_start_matches("refs/heads/").to_string()
    }

    /// The id inside a branch name: `drafts/brand/vinay` → `vinay` (this repo's scope dropped).
    pub(crate) fn id_of(&self, short: &str) -> String {
        let rest = short.split_once('/').map(|(_, r)| r).unwrap_or(short);
        rest.strip_prefix(self.scope.as_str()).unwrap_or(rest).to_string()
    }

    /// Where a branch points now; `Ok(None)` when there is no such branch.
    pub fn tip(&self, refname: &str) -> Result<Option<String>, String> {
        history::current().tip(&self.top, refname)
    }

    /// `main`'s tip: the commit the folder has checked out.
    pub fn head(&self) -> Result<String, String> {
        history::current().resolve(&self.top, "HEAD", How::Plumb)
    }

    fn pathspec(&self) -> String {
        if self.prefix.is_empty() {
            ".".to_string()
        } else {
            self.prefix.trim_end_matches('/').to_string()
        }
    }

    /// The space's files that differ between two commits, relative to the space; `true` when removed.
    pub fn changed(&self, from: &str, to: &str) -> Result<Vec<(String, bool)>, String> {
        let raw = history::current().changed(&self.top, from, to, &self.pathspec(), false, How::Plumb)?;
        let mut out = Vec::new();
        for (status, path) in raw {
            if let Some(rel) = path.strip_prefix(self.prefix.as_str()) {
                out.push((rel.to_string(), status == 'D'));
            }
        }
        Ok(out)
    }

    /// The texts of these files (relative to the space) at a commit, in one git call; `None` for a
    /// file the commit does not have.
    pub fn read(&self, rev: &str, rels: &[String]) -> Result<HashMap<String, Option<String>>, String> {
        let mut out = HashMap::new();
        if rels.is_empty() {
            return Ok(out);
        }
        let paths: Vec<String> = rels.iter().map(|r| format!("{}{}", self.prefix, r)).collect();
        let texts = history::current().blobs(&self.top, rev, &paths)?;
        for (rel, t) in rels.iter().zip(texts) {
            out.insert(rel.clone(), t.map(|b| String::from_utf8_lossy(&b).to_string()));
        }
        Ok(out)
    }

    /// A commit holding `base`'s tree with these files (relative to the space) written or removed,
    /// with these parents, made in a temporary index: the folder, its index and every branch stay
    /// as they are. Returns the new commit's id; no ref points at it yet.
    pub fn commit(&self, base: &str, parents: &[&str], files: &[(String, Option<String>)], author: &str, committer: Option<&str>, message: &str) -> Result<String, String> {
        let files: Vec<(String, Option<String>)> = files.iter().map(|(rel, t)| (format!("{}{}", self.prefix, rel), t.clone())).collect();
        history::current().commit_tree(&self.top, base, parents, &files, &edit::ident(author), committer.map(edit::ident).as_ref(), message)
    }

    /// Point a branch at `new`. `old` is where it must point now (`None`: it must not exist yet),
    /// so two saves at once never lose one.
    pub fn set(&self, refname: &str, new: &str, old: Option<&str>) -> Result<(), String> {
        history::current().update_ref(&self.top, refname, new, old, "lorefile")
    }

    /// Remove a branch that still points at `old`.
    pub fn delete(&self, refname: &str, old: &str) -> Result<(), String> {
        history::current().delete_ref(&self.top, refname, old)
    }

    /// Every draft, proposal and import branch of this space: (short name, kind, id, tip, author, date, subject).
    pub fn list(&self) -> Result<Vec<Branch>, String> {
        let pats: Vec<String> = Kind::ALL.iter().map(|k| format!("refs/heads/{}/{}", k.folder(), self.scope.trim_end_matches('/'))).map(|p| p.trim_end_matches('/').to_string()).collect();
        let rows = history::current().refs(&self.top, &pats)?;
        let mut out = Vec::new();
        for r in rows {
            let short = Repo::short(&r.name);
            let Some(kind) = Kind::of(&short) else { continue };
            let id = self.id_of(&short);
            // in a repository of its own, a name with a slash belongs to no space of ours
            if self.scope.is_empty() && id.contains('/') {
                continue;
            }
            out.push(Branch { name: short, kind, id, tip: r.id, author: r.author, at: r.at, subject: r.subject });
        }
        Ok(out)
    }
}

/// One branch, as `Repo::list` reads it.
#[derive(Debug, Clone)]
pub struct Branch {
    pub name: String,
    pub kind: Kind,
    pub id: String,
    pub tip: String,
    pub author: String,
    pub at: String,
    pub subject: String,
}

/// A new branch from `main`'s tip holding these files: an agent's proposal (`Kind::Proposal`) or a
/// bulk import (`Kind::Import`). `via` is its author. Returns (the name people see, its tip). Fails,
/// leaving no branch, when one by that name exists or git does not answer.
pub fn open(repo: &Repo, kind: Kind, id: &str, files: &[(String, Option<String>)], via: &str, message: &str) -> Result<(String, String), String> {
    let refname = repo.refname(kind, id)?;
    let lock = edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let head = repo.head()?;
    let commit = repo.commit(&head, &[&head], files, via, None, message)?;
    repo.set(&refname, &commit, None)?;
    Ok((Repo::short(&refname), commit))
}

/// Accept by group (readiness spec, Part 8): after a group of an import or proposal branch was
/// merged into `main`, what is left of it, rebased onto the new `main`: one commit on `main`'s tip
/// holding the files still waiting (their proposed texts), by the branch's author. Made in a
/// temporary index like every branch commit, so the folder never leaves `main`; the ref moves
/// last, and only if the branch still points at `old`. Returns the new tip.
pub fn rebase_rest(repo: &Repo, kind: Kind, id: &str, old: &str, files: &[(String, Option<String>)], author: &str, message: &str) -> Result<String, String> {
    let refname = repo.refname(kind, id)?;
    let lock = edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let head = repo.head()?;
    let commit = repo.commit(&head, &[&head], files, author, None, message)?;
    repo.set(&refname, &commit, Some(old))?;
    Ok(commit)
}

/// A person's draft: their unpublished edits, as their branch holds them.
#[derive(Debug, Clone)]
pub struct Draft {
    /// `drafts/vinay`
    pub branch: String,
    /// The person's id it was asked by (`dana`): the same in every space, so a base's branch of theirs is found by it.
    pub id: String,
    pub refname: String,
    pub tip: String,
    /// Where the draft meets `main`: what its changes are measured from.
    pub base: String,
    /// `main`'s tip now; not `base` when main moved since the draft began (or was last updated).
    pub head: String,
    /// What the draft changes, relative to the space: the text it holds, `None` for a removed file.
    pub files: Vec<(String, Option<String>)>,
    /// How many saves it holds.
    pub changes: usize,
    /// When its first and last saves were made (ISO 8601).
    pub since: String,
    pub last: String,
    /// Whose it is, as its commits say ("Vinay via page").
    pub author: String,
}

impl Draft {
    /// main's files with the draft laid over them: what its author sees.
    pub fn overrides(&self) -> Overrides {
        self.files.iter().cloned().collect()
    }

    /// The files it writes, for planning the next edit on top of it.
    pub fn pending(&self) -> HashMap<String, String> {
        self.files.iter().filter_map(|(f, t)| t.clone().map(|t| (f.clone(), t))).collect()
    }

    /// `pending`, with every file the branch deleted as an empty text, so an edit planned on top of it doesn't find main's
    /// again (0.4.38 reviews: a correction asked for an entity another save had moved away).
    pub fn planned(&self) -> HashMap<String, String> {
        self.files.iter().map(|(f, t)| (f.clone(), t.clone().unwrap_or_default())).collect()
    }

    pub fn behind(&self) -> bool {
        self.base != self.head
    }
}

/// The draft of the person `id` (`draft_id`), if there is one.
pub fn draft(repo: &Repo, id: &str) -> Result<Option<Draft>, String> {
    let refname = repo.refname(Kind::Draft, id)?;
    let Some(tip) = repo.tip(&refname)? else { return Ok(None) };
    let head = repo.head()?;
    let base = history::current().merge_base(&repo.top, &head, &tip)?;
    let changed = repo.changed(&base, &tip)?;
    let written: Vec<String> = changed.iter().filter(|(_, gone)| !gone).map(|(f, _)| f.clone()).collect();
    let mut texts = repo.read(&tip, &written)?;
    let mut files: Vec<(String, Option<String>)> = changed.iter().map(|(f, gone)| (f.clone(), if *gone { None } else { texts.remove(f).flatten() })).collect();
    // grades given on main since the draft began (an Accept, a check) stay in what its author sees:
    // the draft's trust.yaml is lined up with main's entry by entry, as Publish will do
    if base != head {
        if let Some(entry) = files.iter_mut().find(|(f, _)| edit::is_trust_file(f)) {
            let f = vec![entry.0.clone()];
            let (b, m) = (repo.read(&base, &f)?.remove(&f[0]).flatten(), repo.read(&head, &f)?.remove(&f[0]).flatten());
            if m != b {
                entry.1 = crate::trust::merge_draft(m.as_deref(), b.as_deref(), entry.1.as_deref())?;
            }
        }
    }
    let range = format!("{}..{}", base, tip);
    let rows = history::current().log(&repo.top, &history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, How::Plumb)?;
    let (last, author) = rows.first().map(|e| (e.at.clone(), e.author.clone())).unwrap_or_default();
    let since = rows.last().map(|e| e.at.clone()).unwrap_or_default();
    Ok(Some(Draft { branch: Repo::short(&refname), id: id.to_string(), refname, tip, base, head, files, changes: rows.len(), since, last, author }))
}

/// The spaces that hold a draft under this name: whoever is given the name is given the draft.
pub fn drafts_of(spaces_root: &Path, spaces: &[(String, PathBuf)], name: &str) -> Vec<String> {
    let there = |dir: &Path| -> Option<bool> {
        let repo = Repo::of(dir, spaces_root).ok()??;
        Some(repo.tip(&repo.refname(Kind::Draft, &draft_id(name)).ok()?).ok()?.is_some())
    };
    spaces.iter().filter(|(_, dir)| there(dir) == Some(true)).map(|(id, _)| id.clone()).collect()
}

/// The files a draft changes that `main` also changed since the draft began, so Publish would
/// overwrite someone else's change: they need Update my draft first. `trust.yaml` is never one:
/// grades are lined up entry by entry.
pub fn conflicts(repo: &Repo, d: &Draft) -> Result<Vec<String>, String> {
    if !d.behind() {
        return Ok(vec![]);
    }
    let on_main: Vec<String> = repo.changed(&d.base, &d.head)?.into_iter().map(|(f, _)| f).collect();
    let both: Vec<String> = d.files.iter().map(|(f, _)| f.clone()).filter(|f| on_main.contains(f) && !edit::is_trust_file(f)).collect();
    if both.is_empty() {
        return Ok(vec![]);
    }
    let now = repo.read(&d.head, &both)?;
    let base = repo.read(&d.base, &both)?;
    let mine = |f: &String| d.files.iter().find(|(g, _)| g == f).and_then(|(_, t)| t.clone());
    Ok(both.into_iter().filter(|f| !already_has(mine(f).as_deref(), base.get(f).cloned().flatten().as_deref(), now.get(f).cloned().flatten().as_deref())).collect())
}

/// The draft's text of a file already holds what main changed in it since the draft began (the
/// person edited it after seeing main's change, or main came to the same text): publishing it
/// overwrites nobody.
fn already_has(mine: Option<&str>, base: Option<&str>, now: Option<&str>) -> bool {
    if now == mine || now == base {
        return true;
    }
    let (Some(m), Some(b), Some(n)) = (mine, base, now) else { return false };
    if edit::merge3(m, b, n).as_deref() == Some(m) {
        return true;
    }
    let value = |t: &str| serde_yaml::from_str::<serde_yaml::Value>(t).ok();
    match crate::lineup::by_value(m, b, n) {
        Ok(merged) => value(&merged).is_some() && value(&merged) == value(m),
        Err(_) => false,
    }
}

/// What Publish writes: the draft's files, with `trust.yaml` lined up entry by entry with main's.
pub fn publish_files(repo: &Repo, d: &Draft, main_trust: Option<String>) -> Result<Vec<(String, Option<String>)>, String> {
    let mut out = Vec::new();
    for (f, t) in &d.files {
        if edit::is_trust_file(f) {
            let base = repo.read(&d.base, std::slice::from_ref(f))?.remove(f).flatten();
            let merged = crate::trust::merge_draft(main_trust.as_deref(), base.as_deref(), t.as_deref())?;
            if merged != main_trust {
                out.push((f.clone(), merged));
            }
        } else {
            out.push((f.clone(), t.clone()));
        }
    }
    Ok(out)
}

/// A draft on top of `main` as it is now: what Update my draft commits and the review of a draft shows.
pub struct LinedUp {
    /// The draft's files, each with what `main` gained in it.
    pub files: Vec<(String, Option<String>)>,
    /// What had to change besides, in words: "Your guardrail HR-003 is now HR-004: …".
    pub said: Vec<String>,
}

/// The draft's files lined up with `main` (`crate::lineup`): a file both changed is merged line by
/// line, else by value. When both changed the same thing, the error names it and its file.
pub fn lined_up(repo: &Repo, d: &Draft) -> Result<LinedUp, String> {
    if !d.behind() {
        return Ok(LinedUp { files: d.files.clone(), said: vec![] });
    }
    let LinedUp { files: drafted, mut said } = renumbered(repo, d)?;
    let mut left: Vec<String> = Vec::new();
    let rels: Vec<String> = drafted.iter().map(|(f, _)| f.clone()).collect();
    let base = repo.read(&d.base, &rels)?;
    let now = repo.read(&d.head, &rels)?;
    let mut files: Vec<(String, Option<String>)> = Vec::new();
    for (f, mine) in &drafted {
        let (b, n) = (base.get(f).cloned().flatten(), now.get(f).cloned().flatten());
        let merged = if n == b || n == *mine {
            mine.clone()
        } else if edit::is_trust_file(f) {
            crate::trust::merge_draft(n.as_deref(), b.as_deref(), mine.as_deref())?
        } else {
            match (&n, &b, mine) {
                // a file both made since (each the first guardrail on one entity) began empty
                (Some(n), b, Some(m)) => match b.as_ref().map(|b| crate::lineup::line_up(n, b, m)).unwrap_or_else(|| crate::lineup::by_value(n, "{}\n", m)) {
                    // the merge read as YAML is written with LF: it keeps main's line ends
                    Ok(t) => {
                        let (mine, mains) = crate::lineup::left_out(n, b.as_deref().unwrap_or(""), m, &t);
                        for (whose, list) in [("of yours".to_string(), mine), (format!("on {}", repo.main), mains)] {
                            if !list.is_empty() {
                                left.push(format!("{} {} left out of {}: {}", if list.len() == 1 { format!("A comment {}", whose) } else { format!("{} comments {}", list.len(), whose) }, if list.len() == 1 { "was" } else { "were" }, f, list.iter().map(|c| format!("\u{201c}{}\u{201d}", c)).collect::<Vec<_>>().join(", ")));
                            }
                        }
                        Some(edit::keep_line_ends(Some(n), &t))
                    }
                    Err(c) if c.0.is_empty() => return Err(format!("{} was changed on {} in the same lines as your branch, so the two can't be lined up by themselves. Put back what {} has there, press Update my branch, then make your change again; or discard your branch.", f, repo.main, repo.main)),
                    Err(c) => {
                        use crate::lineup::Has;
                        // both sides alike there is no clash: what works, with the value to type
                        let how = match &c.1 {
                            Has::Value(v) => format!("Set it to what {} has ({}), press Update my branch, then change it.", repo.main, v),
                            Has::Nothing => format!("{} took it out: take it out of your branch too, press Update my branch, then add it again if it should stay.", repo.main),
                            Has::Much => format!("Make it what {} has, press Update my branch, then change it.", repo.main),
                        };
                        return Err(format!("In {}, {} was changed on {} and in your branch, each in its own way. {} Or discard your branch.", f, c.0, repo.main, how));
                    }
                },
                (None, _, _) => return Err(format!("{} took {} out since your branch began, and your branch changes it. Delete it on your branch too and press Update my branch, then make it again if it should stay; or discard your branch.", repo.main, f)),
                _ => return Err(format!("{} changed {} since your branch began, and your branch takes it out. Open {} and press Save, which puts it back as {} has it, press Update my branch, then delete it again if it should still go; or discard your branch.", repo.main, f, f, repo.main)),
            }
        };
        files.push((f.clone(), merged));
    }
    said.extend(left);
    Ok(LinedUp { files, said })
}

/// The guardrails one text of a `constraints:` list holds, by id.
fn guardrails(text: Option<&str>) -> HashMap<String, serde_yaml::Value> {
    let Some(text) = text.filter(|t| t.contains("constraints") && crate::plainyaml::too_deep("", t).is_none()) else { return HashMap::new() };
    let doc: serde_yaml::Value = serde_yaml::from_str(text).unwrap_or_default();
    doc.get("constraints").and_then(|c| c.as_sequence()).into_iter().flatten().filter_map(|c| Some((c.get("id")?.as_str()?.to_string(), c.clone()))).collect()
}

/// Lorefile numbers a new guardrail after the highest one there is (`HR-004`), so two drafts that each
/// add one give both the same id. They are two guardrails: the draft's takes the next free number,
/// in every file of the draft that names it, its grade included. An id a person chose is left alone.
fn renumbered(repo: &Repo, d: &Draft) -> Result<LinedUp, String> {
    let mut files = d.files.clone();
    let rels: Vec<String> = files.iter().map(|(f, _)| f.clone()).collect();
    let base = repo.read(&d.base, &rels)?;
    let text_at = |f: &String| base.get(f).and_then(|t| t.as_deref());
    let numbered = |id: &str| id.rsplit_once('-').is_some_and(|(p, n)| !p.is_empty() && p.chars().all(|c| c.is_ascii_uppercase()) && n.len() >= 3 && n.chars().all(|c| c.is_ascii_digit()));
    let mut added: Vec<(String, serde_yaml::Value)> = files.iter().flat_map(|(f, t)| {
        let was = guardrails(text_at(f));
        guardrails(t.as_deref()).into_iter().filter(move |(id, _)| numbered(id) && !was.contains_key(id))
    }).collect();
    if added.is_empty() {
        return Ok(LinedUp { files, said: vec![] });
    }
    added.sort_by(|a, b| a.0.cmp(&b.0));
    // `draft` lined the grades up with main's already, where the two share an id: the draft's own here
    for (f, t) in files.iter_mut().filter(|(f, _)| edit::is_trust_file(f)) {
        *t = repo.read(&d.tip, std::slice::from_ref(f))?.remove(f).flatten();
    }
    let root = repo.top.join(&repo.prefix);
    let main = edit::compile_many(&root, &Overrides::new()).map_err(|e| format!("{:#}", e))?;
    let mut taken: std::collections::HashSet<String> = main.constraints.keys().cloned().chain(files.iter().flat_map(|(_, t)| guardrails(t.as_deref()).into_keys())).collect();
    let mut said = Vec::new();
    for (id, mine) in added {
        let Some(theirs) = main.constraints.get(&id).filter(|c| main.layer_of(&c.file).is_none()) else { continue };
        let file = vec![theirs.file.clone()];
        let on = |rev: &str| -> Result<HashMap<String, serde_yaml::Value>, String> { Ok(guardrails(repo.read(rev, &file)?.remove(&file[0]).flatten().as_deref())) };
        // the same one on both sides, or one the draft moved from another file
        if on(&d.head)?.get(&id) == Some(&mine) || on(&d.base)?.contains_key(&id) {
            continue;
        }
        let (prefix, n) = id.rsplit_once('-').unwrap_or((&id, "0"));
        let Some(new) = (n.parse::<usize>().unwrap_or(0) + 1..).take(10_000).map(|i| format!("{}-{:0w$}", prefix, i, w = n.len())).find(|i| !taken.contains(i)) else { continue };
        taken.insert(new.clone());
        // the draft wrote every mention of it, as the id wasn't there before. A file that named it all
        // the same could mean either now, and nobody but its author knows which
        let names = |t: Option<&str>| t.is_some_and(|t| swap_word(t, &id, &new) != t);
        if let Some((f, _)) = files.iter().find(|(f, t)| !edit::is_trust_file(f) && names(t.as_deref()) && names(text_at(f))) {
            return Err(format!("Your branch and {} each have a new guardrail {}, and {} named {} before either was there, so Lorefile can't tell which one it means. Give yours another id on your branch, then try again.", repo.main, id, f, id));
        }
        for (_, t) in files.iter_mut().filter(|(f, _)| !edit::is_trust_file(f)) {
            if let Some(text) = t.as_mut() {
                *text = swap_word(text, &id, &new);
            }
        }
        if let Some((_, Some(text))) = files.iter_mut().find(|(f, _)| edit::is_trust_file(f)) {
            *text = crate::trust::renumber(text, &id, &new, &mine)?;
        }
        said.push(format!("Your guardrail {} is now {}: {} has another {}.", id, new, repo.main, id));
    }
    Ok(LinedUp { files, said })
}

/// `text` with the whole word `old` (not part of a longer id) written `new`.
fn swap_word(text: &str, old: &str, new: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(old) {
        let whole = !rest[..i].chars().next_back().or_else(|| out.chars().next_back()).is_some_and(part) && !rest[i + old.len()..].chars().next().is_some_and(part);
        out.push_str(&rest[..i]);
        out.push_str(if whole { new } else { old });
        rest = &rest[i + old.len()..];
    }
    out + rest
}

/// Update my draft: bring in what `main` gained since the draft began (`lined_up`), as a merge on the
/// draft branch (the draft's own saves keep their count). When the two really overlap, nothing
/// changes and the answer names what both changed.
pub fn update(repo: &Repo, d: &Draft, by: &str) -> Result<String, String> {
    update_saying(repo, d, by, "")
}

/// `update`, with lines added to the merge's message (`crate::mine`: which saves joined main).
pub(crate) fn update_saying(repo: &Repo, d: &Draft, by: &str, trailers: &str) -> Result<String, String> {
    if !d.behind() {
        return Ok("Your branch already has everything on main".into());
    }
    let lock = edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let LinedUp { files, said } = lined_up(repo, d)?;
    let mut message = format!("Update the branch with {}", repo.main);
    if !trailers.is_empty() {
        message = format!("{}\n\n{}", message, trailers);
    }
    let commit = repo.commit(&d.head, &[&d.tip, &d.head], &files, by, None, &message)?;
    repo.set(&d.refname, &commit, Some(&d.tip))?;
    let mut words = vec![format!("Your branch now has everything on {} as well", repo.main)];
    words.extend(said);
    Ok(words.join(". "))
}

/// Discard: the draft branch goes; nothing else changes.
pub fn discard(repo: &Repo, d: &Draft) -> Result<(), String> {
    let lock = edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    repo.delete(&d.refname, &d.tip)
}

/// The draft's state for the page's header and the write answers.
pub fn draft_json(repo: &Repo, d: &Draft) -> Json {
    let conflicts = conflicts(repo, d).unwrap_or_default();
    // whether its author asked for a review, and what came of it (#108)
    let review = crate::asks::get(&repo.top.join(&repo.prefix), &repo.id_of(&d.branch)).filter(|a| crate::asks::about(repo, a, &d.tip)).map(|a| match a.not_now {
        None => json!({ "waiting": true, "at": a.at }),
        Some(n) => json!({ "waiting": false, "at": n.at, "by": crate::trust::who_said(&n.by), "why": n.why }),
    });
    // My branch: its saves, as the header counts and names them ("Your branch · 3 saves not published")
    let saves = crate::mine::saves(repo, d).unwrap_or_default();
    let live: Vec<&crate::mine::Save> = saves.iter().filter(|s| s.live()).collect();
    json!({
        "saves": live.len(),
        // each by its title when it has one (0.4.36), as its card is headed
        "saves_said": live.iter().map(|s| format!("{} ({})", if s.title.is_empty() { &s.summary } else { &s.title }, s.who)).collect::<Vec<_>>(),
        "by_ai": live.iter().any(|s| s.by_agent()),
        "review": review,
        "branch": d.branch,
        "who": crate::trust::who_said(&d.author),
        "main": repo.main,
        "changes": d.changes,
        "files": d.files.iter().map(|(f, t)| json!({ "file": f, "removed": t.is_none() })).collect::<Vec<_>>(),
        "since": d.since,
        "last": d.last,
        "behind": d.behind(),
        "conflicts": conflicts,
    })
}

/// Where an agent's branch (a proposal, an import) began, when that is no longer in `main`'s history: a
/// sync made those commits again, or left them out. `None` for every other branch. A draft is never
/// asked: sync moves it along.
fn began_elsewhere(top: &Path, head: &str, branch: &str, tip: &str) -> Result<Option<String>, String> {
    if !matches!(Kind::of(branch), Some(Kind::Proposal | Kind::Import)) {
        return Ok(None);
    }
    let h = history::current();
    let began = h.log(top, &history::LogAsk { rev: tip, limit: Some(1), ..Default::default() }, How::Plumb)?.into_iter().next().and_then(|e| e.parents.into_iter().next());
    match began {
        Some(p) if !h.is_ancestor(top, &p, head)? => Ok(Some(p)),
        _ => Ok(None),
    }
}

/// The commit for Accept and Publish: `files` (absolute paths, written already by the save gate)
/// committed on the branch the folder has checked out as a merge of `tip`, the branch's, without
/// switching anything. Built in a temporary index from `main`'s tip; `main` moves by `update-ref`
/// only if nobody moved it meanwhile; then the folder's own index is told the files are committed.
/// `Ok(None)` when the files already are as `main` has them. The caller holds the repository's lock.
pub fn merge_into_head(top: &Path, files: &[PathBuf], message: &str, note: &edit::Note, branch: &str, tip: &str) -> Result<Option<String>, String> {
    let top_c = edit::canon(top);
    let rels: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let full = if f.exists() { edit::canon(f) } else { f.parent().map(|p| edit::canon(p).join(f.file_name().unwrap_or_default())).unwrap_or_else(|| f.clone()) };
            full.strip_prefix(&top_c).ok().map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    let repo = Repo { top: top_c.clone(), prefix: String::new(), scope: String::new(), main: String::new() };
    let message = format!("{}\n\n{}", message.trim_end(), merged_trailer(branch));
    let committer = note.accepted_by;
    for _ in 0..3 {
        let head = repo.head()?;
        let set: Vec<(String, Option<String>)> = rels.iter().map(|r| (r.clone(), std::fs::read_to_string(top_c.join(r)).ok())).collect();
        // a branch that began on commits a sync replaced is not joined: they would come back with it. Its
        // files are committed alone, and the message still names it
        let parents = if began_elsewhere(&top_c, &head, branch, tip)?.is_some() { vec![head.as_str()] } else { vec![head.as_str(), tip] };
        let new = repo.commit(&head, &parents, &set, note.via, committer, &message)?;
        let h = history::current();
        if h.tree_of(&top_c, &new)? == h.tree_of(&top_c, &head)? {
            return Ok(None);
        }
        match h.update_ref(&top_c, "HEAD", &new, Some(&head), "lorefile: merge") {
            Ok(_) => {
                // the folder's own index: these files are committed as they are now
                h.reset_paths(&top_c, &rels);
                return h.short(&top_c, &new, How::Plumb).map(Some);
            }
            // main moved under us (another process committed): build it again on the new tip
            Err(e) if edit::is_silent(&e) => return Err(e),
            Err(_) => continue,
        }
    }
    Err(format!("{} kept moving while this was merged; the files are saved but not committed. Commit them from Settings.", repo.main_words()))
}

impl Repo {
    fn main_words(&self) -> String {
        if self.main.is_empty() { "main".into() } else { self.main.clone() }
    }
}

/// History › Branches: `main`, then every open draft (whose, how many changes, since when) and
/// proposal or import branch (by whom, what, open or set aside), each with what opens it.
/// What the branches listing says of a history with no commit yet (#54, the second review's item 9).
pub const NO_CHANGE_YET: &str = "this history has no change yet";

pub fn listing(repo: &Repo, proposals: &[crate::proposals::Proposal], me: Option<&str>) -> Result<Json, String> {
    // a history with no commit yet: one plain sentence, whichever history answers (the git
    // program's "Needed a single revision" and libgit2's "revspec 'HEAD' not found" said nothing)
    if history::current().verify(&repo.top, "HEAD", How::Plumb) == Some(false) {
        return Err(NO_CHANGE_YET.into());
    }
    let head = repo.head()?;
    let main_line = history::current().log(&repo.top, &history::LogAsk { rev: &head, limit: Some(1), ..Default::default() }, How::Plumb)?.into_iter().next().unwrap_or_default();
    let m = [main_line.short, main_line.subject, main_line.author, main_line.at];
    let at = |i: usize| m[i].clone();
    let mine = me.map(draft_id);
    let mut rows = Vec::new();
    for b in repo.list()? {
        let mut j = json!({ "name": b.name, "kind": b.kind.word(), "id": b.id, "tip": &b.tip[..b.tip.len().min(7)], "author": b.author, "at": b.at, "subject": b.subject });
        match b.kind {
            Kind::Proposal => {
                let p = proposals.iter().find(|p| p.id == b.id);
                // a branch whose proposal was decided (merged, replaced) is history, not a branch to look at
                match p.map(|p| p.status.as_str()) {
                    Some("pending") => j["state"] = json!("open"),
                    Some("set_aside") => j["state"] = json!("set aside"),
                    _ => continue,
                }
                if let Some(p) = p {
                    j["who"] = json!(crate::review::agent_label(&p.via));
                    j["via"] = json!(p.via);
                    j["headline"] = json!(p.headline.clone().filter(|h| !h.trim().is_empty()).unwrap_or_else(|| if p.summary.trim().is_empty() { format!("a change to {}", p.file) } else { p.summary.clone() }));
                    j["files"] = json!(p.parts().len());
                }
            }
            Kind::Draft | Kind::Import => {
                // an import queued as a proposal (`crate::bundle`) reads its state from the proposal:
                // set aside shows as such, and one that was decided is history, not a branch
                if b.kind == Kind::Import {
                    if let Some(p) = proposals.iter().find(|p| p.id == b.id) {
                        match p.status.as_str() {
                            "pending" => {}
                            "set_aside" => j["set_aside"] = json!(true),
                            _ => continue,
                        }
                        j["via"] = json!(p.via);
                        j["headline"] = json!(p.headline.clone().filter(|h| !h.trim().is_empty()).unwrap_or_else(|| if p.summary.trim().is_empty() { format!("{} files", p.parts().len()) } else { p.summary.clone() }));
                    }
                }
                let elsewhere = began_elsewhere(&repo.top, &head, &b.name, &b.tip)?;
                let behind = elsewhere.is_some();
                let base = elsewhere.map(Ok).unwrap_or_else(|| history::current().merge_base(&repo.top, &head, &b.tip))?;
                let files = repo.changed(&base, &b.tip)?.len();
                let range = format!("{}..{}", base, b.tip);
                let log = history::current().log(&repo.top, &history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, How::Plumb)?;
                let dates: Vec<&str> = log.iter().map(|e| e.at.as_str()).collect();
                j["files"] = json!(files);
                j["changes"] = json!(dates.len());
                j["since"] = json!(dates.last().copied().unwrap_or(""));
                j["behind"] = json!(behind || base != head);
                j["who"] = json!(who_words(&b.author));
                let aside = j.get("set_aside").and_then(|v| v.as_bool()).unwrap_or(false);
                j["state"] = json!(if aside { "set aside" } else { "open" });
                if let Some(o) = j.as_object_mut() {
                    o.remove("set_aside");
                }
                if b.kind == Kind::Draft {
                    j["mine"] = json!(mine.as_deref() == Some(b.id.as_str()));
                }
            }
        }
        rows.push(j);
    }
    let count = |k: &str| rows.iter().filter(|r| r["kind"] == k).count();
    let counts = json!({ "drafts": count("draft"), "proposals": count("proposal"), "imports": count("import") });
    Ok(json!({
        "main": { "name": repo.main, "tip": at(0), "message": at(1), "author": at(2), "at": at(3) },
        "branches": rows,
        "counts": counts,
    }))
}

/// An agent's own line without the count its tool put first ("15 changes: added …"): the review counts another way
/// (a change is one thing it lists, rows inside an entity are not), so History says no number that disagrees.
fn without_count(said: &str) -> &str {
    said.split_once(" changes: ").filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == ',')).map(|(_, rest)| rest).unwrap_or(said)
}

/// The changes a lane shows before it says how many more it has.
pub const LANE_STEPS: usize = 20;

/// History as lanes (0.4.14): beside `main`'s changes (`commits`, as `edit::git_log` lists them, newest first, each
/// with its `parents`), every suggestion, import and draft as a lane: the change on `main` it started from, its own
/// changes (newest first, `LANE_STEPS` at most, `steps_total` all of them), and how it ended: it joined `main` (an
/// Accept or a Publish, whose second parent is the lane's last change, so history keeps the agent's own step), it
/// waits, or it was set aside. A suggestion's record says who sent it, who set it aside and why. Nothing is
/// written. An Accept whose lane history doesn't hold (a suggestion made again on today's files, or one that began
/// on changes a sync replaced) is drawn from its record: who suggested it and when, and where it joined.
/// At most this many lanes still open (waiting or set aside) are worked out, the newest first; the rest
/// are counted (`lanes_more`), so a flood of suggestions never makes History slow (0.4.14 review).
pub const OPEN_LANES: usize = 40;

/// History's lanes and how many open ones were left out. `mine`: the draft id of the person asking
/// (their own draft's lane offers Publish).
pub fn lanes(repo: &Repo, commits: &[Json], proposals: &[crate::proposals::Proposal], mine: Option<&str>) -> Result<(Vec<Json>, usize), String> {
    let h = history::current();
    let listed: std::collections::HashSet<&str> = commits.iter().filter_map(|c| c["hash"].as_str()).collect();
    let rel = |files: &[String]| -> (Vec<String>, usize) {
        let mine: Vec<String> = files.iter().filter_map(|f| f.strip_prefix(repo.prefix.as_str()).map(str::to_string)).collect();
        let n = mine.len();
        (mine.into_iter().take(3).collect(), n)
    };
    let step = |e: &history::Entry| -> Json {
        let (files, n) = rel(&e.files);
        let said = without_count(e.subject.strip_prefix("An agent learned: ").unwrap_or(&e.subject));
        let mut j = json!({ "hash": e.id, "short": e.short, "author": e.author, "who": who_words(&e.author), "at": e.at, "message": said, "files": files, "files_total": n });
        // the save's own title (0.4.36), which heads its step (0.4.38)
        let title = crate::mine::Said::read(&e.body).title;
        if !title.is_empty() {
            j["title"] = json!(title);
        }
        j
    };
    // a lane's own changes between where it started and its tip, newest first, and how many there are
    let steps = |base: &str, tip: &str| -> Result<(Vec<Json>, usize), String> {
        let range = format!("{}..{}", base, tip);
        let side = h.log(&repo.top, &history::LogAsk { rev: &range, no_merges: true, names: true, limit: Some(LANE_STEPS + 1), ..Default::default() }, How::Asked)?;
        let total = if side.len() > LANE_STEPS { h.log(&repo.top, &history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, How::Asked).map(|l| l.len()).unwrap_or(side.len()) } else { side.len() };
        Ok((side.iter().take(LANE_STEPS).map(step).collect(), total))
    };
    // where a lane started, with its time when `main`'s list doesn't show that change (older, or another space's)
    let from_at = |base: &str| -> Json {
        if listed.contains(base) {
            return Json::Null;
        }
        h.log(&repo.top, &history::LogAsk { rev: base, limit: Some(1), ..Default::default() }, How::Asked).ok().and_then(|l| l.into_iter().next()).map(|e| json!(e.at)).unwrap_or(Json::Null)
    };
    // an agent's bundle rides on an import branch, and is a suggestion all the same (0.4.14 review)
    let kind_words = |k: Kind, p: Option<&crate::proposals::Proposal>| match k {
        Kind::Proposal => "suggestion",
        Kind::Import if p.is_some_and(|p| p.kind == crate::bundle::BUNDLE || p.via.to_ascii_lowercase().starts_with("agent")) => "suggestion",
        Kind::Import => "import",
        Kind::Draft => "draft",
    };
    // what else is true of a suggestion that joined: part of it only (one area at a time), or taken back
    // since, so it waits again (0.4.14 review)
    let more_of = |j: &mut Json, p: Option<&crate::proposals::Proposal>| {
        let Some(p) = p else { return };
        if !p.accepted_groups.is_empty() {
            j["partly"] = json!(true);
        }
        if let (Some(by), "pending") = (p.taken_back_by.as_deref(), p.status.as_str()) {
            j["taken_back_by"] = json!(crate::trust::who_said(by));
        }
        // the title its card and review give it, kept when it was sent (0.4.16): the lane says it too
        if let Some(h) = p.headline.as_deref().filter(|h| !h.trim().is_empty()) {
            j["title"] = json!(h);
        }
    };
    let record = |id: &str| proposals.iter().find(|p| p.id == id);
    let sender = |p: &crate::proposals::Proposal| crate::review::who_for(&p.via, &[]);
    let mut out = Vec::new();
    // --- the lanes that joined main ---
    for c in commits {
        let hash = c["hash"].as_str().unwrap_or("");
        let parents: Vec<&str> = c["parents"].as_array().map(|a| a.iter().filter_map(|p| p.as_str()).collect()).unwrap_or_default();
        if parents.len() < 2 {
            // an Accept made of its files alone: the record still says who suggested it and when
            // a short record never pins a lane to the wrong change (0.4.14 review): 7 characters at least
            let Some(p) = proposals.iter().find(|p| (p.status == "accepted" || p.taken_back_by.is_some()) && p.commit.as_deref().is_some_and(|k| k.len() >= 7 && hash.starts_with(k))) else { continue };
            let kind = if p.branch.as_deref().is_some_and(|b| b.starts_with("imports/")) { Kind::Import } else { Kind::Proposal };
            let said = if p.summary.trim().is_empty() { format!("a change to {}", p.file) } else { without_count(p.summary.trim()).to_string() };
            let mut j = json!({ "kind": kind_words(kind, Some(p)), "id": p.id, "proposal": p.id, "who": sender(p), "state": "joined", "joined": hash, "from": Json::Null, "from_at": p.created_at,
                "steps": [{ "hash": Json::Null, "author": p.via, "who": sender(p), "at": p.created_at, "message": said, "files": [], "files_total": p.parts().len() }], "steps_total": 1 });
            more_of(&mut j, Some(p));
            out.push(j);
            continue;
        }
        let Some(name) = c["merged"].as_str() else { continue };
        let Some(kind) = Kind::of(name) else { continue };
        let id = repo.id_of(name);
        // one lane git can't read (a shallow fetch, an unrelated merge) is left out, never all of them
        let Ok(base) = h.merge_base(&repo.top, parents[0], parents[1]) else { continue };
        let Ok((list, total)) = steps(&base, parents[1]) else { continue };
        if list.is_empty() {
            continue;
        }
        let p = if kind == Kind::Draft { None } else { record(&id) };
        let who = p.map(sender).unwrap_or_else(|| list[0]["who"].as_str().unwrap_or("").to_string());
        let mut j = json!({ "kind": kind_words(kind, p), "id": id, "proposal": p.map(|p| p.id.clone()), "who": who, "state": "joined", "joined": hash, "from": base, "from_at": from_at(&base), "steps": list, "steps_total": total });
        more_of(&mut j, p);
        out.push(j);
    }
    // --- the lanes still open: waiting, or set aside ---
    // a history with no change yet has no lane open beside it
    let Ok(head) = repo.head() else { return Ok((out, 0)) };
    let mut open: Vec<Branch> = repo.list()?;
    // the newest first, at most OPEN_LANES of them
    open.sort_by(|a, b| b.at.cmp(&a.at));
    let mut more = 0;
    let mut kept = 0;
    for b in open {
        let p = if b.kind == Kind::Draft { None } else { record(&b.id) };
        let (state, ended, by, why) = match (b.kind, p) {
            (Kind::Draft, _) => ("waiting", Json::Null, Json::Null, Json::Null),
            (_, Some(p)) if p.status == "pending" => ("waiting", Json::Null, Json::Null, Json::Null),
            (_, Some(p)) if p.status == "set_aside" => ("set aside", json!(p.resolved_at), json!(p.decided_by.as_deref().map(crate::trust::who_said)), json!(p.why)),
            // decided another way: it is history now, joined or replaced
            (_, Some(_)) => continue,
            // a suggestion with no record left says nothing; an import without one waits, as Branches listed it
            (Kind::Proposal, None) => continue,
            (Kind::Import, None) => ("waiting", Json::Null, Json::Null, Json::Null),
        };
        if kept >= OPEN_LANES {
            more += 1;
            continue;
        }
        let Ok(base) = began_elsewhere(&repo.top, &head, &b.name, &b.tip).and_then(|b2| b2.map(Ok).unwrap_or_else(|| h.merge_base(&repo.top, &head, &b.tip))) else { continue };
        let Ok((list, total)) = steps(&base, &b.tip) else { continue };
        if list.is_empty() {
            continue;
        }
        kept += 1;
        let who = p.map(sender).unwrap_or_else(|| who_words(&b.author));
        let mut j = json!({ "kind": kind_words(b.kind, p), "id": b.id, "proposal": p.map(|p| p.id.clone()), "who": who, "state": state, "joined": Json::Null, "from": base, "from_at": from_at(&base), "ended": ended, "ended_by": by, "why": why, "show": b.name, "steps": list, "steps_total": total });
        if p.is_some_and(|p| !p.accepted_groups.is_empty()) {
            j["partly"] = json!(true);
        }
        if let Some(h) = p.and_then(|p| p.headline.as_deref()).filter(|h| !h.trim().is_empty()) {
            j["title"] = json!(h);
        }
        if b.kind == Kind::Draft {
            j["mine"] = json!(mine == Some(b.id.as_str()));
        }
        out.push(j);
    }
    Ok((out, more))
}

/// One branch's changes against where it meets `main`, as a unified diff of the space's files.
pub fn diff(repo: &Repo, short: &str) -> Result<Json, String> {
    let Some(kind) = Kind::of(short) else { return Err(format!("`{}` is not a draft, proposal or import branch", short)) };
    let id = repo.id_of(short);
    let refname = repo.refname(kind, &id)?;
    let Some(tip) = repo.tip(&refname)? else { return Err(format!("there is no branch {}", short)) };
    let head = repo.head()?;
    let base = began_elsewhere(&repo.top, &head, short, &tip)?.map(Ok).unwrap_or_else(|| history::current().merge_base(&repo.top, &head, &tip))?;
    // no program the folder's settings name runs while a person reads the branch
    let rel = repo.prefix.trim_end_matches('/');
    let ask = history::DiffAsk { from: Some(&base), to: &tip, relative: (!rel.is_empty()).then_some(rel), spec: &[repo.pathspec()] };
    let mut text = history::current().diff(&repo.top, &ask, How::Plumb)?;
    const MAX: usize = 400 * 1024;
    if text.len() > MAX {
        let mut cut = MAX;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n… (the rest is cut off here)\n");
    }
    Ok(json!({ "branch": short, "kind": kind.word(), "tip": &tip[..tip.len().min(7)], "diff": text }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git").args(args).current_dir(dir).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn space(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lorefile-branch-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::spaces::write_starter(&dir).unwrap();
        assert_eq!(edit::init_space(&dir, &dir, "person via CLI"), "on");
        dir
    }

    /// #54, the second review's item 9: a history with no commit yet lists no branch and says so in
    /// one plain sentence, the same under the git program and the built-in (CI's history job runs
    /// this file under both).
    #[test]
    fn a_history_with_no_change_yet_says_so_in_one_sentence() {
        if !edit::git_available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lorefile-branch-unborn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::spaces::write_starter(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        let repo = Repo::of(&dir, &dir).unwrap().expect("its own repository");
        assert_eq!(listing(&repo, &[], None).unwrap_err(), NO_CHANGE_YET);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_is_a_branch_and_main_is_untouched_until_it_is_merged() {
        if !edit::git_available() {
            return;
        }
        let dir = space("import");
        let repo = Repo::of(&dir, &dir).unwrap().expect("its own repository");
        assert_eq!(repo.main, "main");
        let head = sh(&dir, &["rev-parse", "HEAD"]);
        let glossary = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let files = vec![
            ("types/gate.yaml".to_string(), Some("entity: Gate\ndescription: Where a plane parks.\nproperties:\n  gate_id: { type: string, key: true }\n".to_string())),
            ("types/stand.yaml".to_string(), Some("entity: Stand\nproperties:\n  stand_id: { type: string, key: true }\n".to_string())),
        ];
        let (name, tip) = open(&repo, Kind::Import, "airside-2", &files, "agent via MCP (Claude Code)", "Import airside draft 2").unwrap();
        assert_eq!(name, "imports/airside-2");
        // main, the folder and its index: as they were
        assert_eq!(sh(&dir, &["rev-parse", "HEAD"]), head, "main did not move");
        assert_eq!(sh(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the folder never left main");
        assert!(!dir.join("types/gate.yaml").exists(), "nothing was written into the folder");
        assert_eq!(sh(&dir, &["status", "--porcelain"]), "", "the folder's index is untouched");
        assert_eq!(std::fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary);
        assert!(sh(&dir, &["branch", "--list"]).contains("imports/airside-2"));
        assert_eq!(sh(&dir, &["log", "-1", "--format=%an|%s", &tip]), "agent via MCP (Claude Code)|Import airside draft 2");
        // History › Branches lists it with its size and who made it
        let l = listing(&repo, &[], None).unwrap();
        let b = &l["branches"][0];
        assert_eq!((b["name"].as_str(), b["kind"].as_str(), b["files"].as_u64(), b["who"].as_str(), b["state"].as_str()), (Some("imports/airside-2"), Some("import"), Some(2), Some("Claude Code"), Some("open")), "{}", l);
        assert_eq!(l["counts"]["imports"], 1);
        assert!(diff(&repo, "imports/airside-2").unwrap()["diff"].as_str().unwrap().contains("+entity: Gate"));
        // a second branch by the same name is refused, and the first stays whole
        assert!(open(&repo, Kind::Import, "airside-2", &files, "agent", "again").is_err());
        assert_eq!(repo.tip(&repo.refname(Kind::Import, "airside-2").unwrap()).unwrap().as_deref(), Some(tip.as_str()));
        // Accept: the files through the save gate, then a merge commit on main
        let cfg = edit::EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let (_, before) = crate::load_ontology(&dir).unwrap();
        let set: Vec<(String, String)> = files.iter().map(|(f, t)| (f.clone(), t.clone().unwrap())).collect();
        let out = edit::apply_many(&dir, cfg, &before, &set, &edit::Note { via: "Priya via page", summary: "Accept: an import", accepted_by: Some("Priya via page"), merge: Some((&name, &tip)), ..Default::default() }, None);
        assert!(out.written && out.commit.is_some(), "{:?}", out);
        assert_eq!(sh(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(sh(&dir, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");
        assert_eq!(sh(&dir, &["log", "-1", "--format=%an|%cn|%s"]), "Priya via page|Priya via page|Accept: an import");
        assert_eq!(sh(&dir, &["status", "--porcelain"]), "", "the folder's index knows the files are committed");
        assert!(sh(&dir, &["branch", "--merged", "main"]).contains("imports/airside-2"));
        let log = edit::git_log(&dir, 10, None).unwrap();
        assert_eq!(log["commits"][0]["merged"], "imports/airside-2", "{}", log);
        // trust.yaml too: an import grades the entities it brings in (format 5, D5)
        assert_eq!(log["commits"][0]["files"], json!(["trust.yaml", "types/gate.yaml", "types/stand.yaml"]), "the merge lists what it brought in");
        assert_eq!(log["commits"].as_array().unwrap().len(), 2, "main's own line: the merge and the start, not the branch's commit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #108: Dana and Sam each add a word and a guardrail on drafts of their own. Once Dana's are on
    /// main, Update lines Sam's up: both words, the comments, and Sam's guardrail under the next number.
    #[test]
    fn two_drafts_that_add_to_the_same_lists_both_reach_main() {
        if !edit::git_available() {
            return;
        }
        let dir = space("two-drafts");
        let words = "# what the team says\nterms:\n  - term: client\n    means: Customer   # since 2019\n";
        let cfg = edit::EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let (_, before) = crate::load_ontology(&dir).unwrap();
        assert!(edit::apply_many(&dir, cfg, &before, &[("glossary.yaml".into(), words.into())], &edit::Note::via("Dana via page"), None).written);
        let repo = Repo::of(&dir, &dir).unwrap().unwrap();
        let edits = |who: &str, term: &str, rule: &str| {
            let by = format!("{} via page", who);
            for op in [json!({ "op": "add_term", "term": term, "means": "Customer" }), json!({ "op": "add_constraint", "applies_to": "Customer", "name": rule, "rule": "customer_id != ''" })] {
                let d = draft(&repo, &draft_id(who)).unwrap();
                let base = d.as_ref().map(|d| d.overrides()).unwrap_or_default();
                let (ont, report) = edit::check_many(&dir, &base).unwrap();
                let pending = d.as_ref().map(|d| d.pending()).unwrap_or_default();
                let p = crate::patch::plan_in(&crate::patch::Workspace { ont: &ont, pending: &pending }, &op).unwrap();
                let out = edit::apply_draft(&dir, cfg, &repo, &draft_id(who), d.as_ref(), &report, &[(p.file, Some(p.text))], &edit::Note { via: &by, summary: &p.summary, loaded: Some(&ont), ..Default::default() }, None);
                assert!(out.written, "{:?}", out);
            }
        };
        edits("Dana", "guest", "dana_rule");
        edits("Sam", "patron", "sam_rule");
        let publish = |who: &str| {
            let (ont, report) = crate::load_ontology(&dir).unwrap();
            edit::publish_draft(&dir, cfg, &repo, &draft(&repo, &draft_id(who)).unwrap().unwrap(), &report, &format!("{} via page", who), &ont, 0, "")
        };
        assert!(publish("Dana").written);
        assert!(!publish("Sam").written, "main moved in the same files");
        let said = update(&repo, &draft(&repo, "sam").unwrap().unwrap(), "Sam via page").unwrap();
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let first = ont.constraints.values().find(|c| c.name == "dana_rule").unwrap().id.clone();
        assert!(said.contains(&format!("Your guardrail {} is now ", first)), "{}", said);
        let out = publish("Sam");
        assert!(out.written, "{:?}", out);
        let (ont, report) = crate::load_ontology(&dir).unwrap();
        assert!(report.ok(), "{:?}", report.diags);
        let sams = ont.constraints.values().find(|c| c.name == "sam_rule").unwrap();
        assert_ne!(sams.id, first);
        assert_eq!(ont.grade_of(crate::trust::Kind::Guardrail, &sams.id).grade, Some(crate::schema::Grade::Accepted), "its grade came along");
        assert!(!ont.grade_of(crate::trust::Kind::Guardrail, &sams.id).changed);
        let text = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        assert_eq!(text, format!("{}  - term: guest\n    means: Customer\n  - term: patron\n    means: Customer\n", words));
        // both give one word another meaning: the second is told which
        let reword = |who: &str, d: &str| {
            let (ont, report) = crate::load_ontology(&dir).unwrap();
            let t = text.replace("means: Customer   # since 2019", &format!("means: Customer   # since 2019\n    description: {}", d));
            assert!(edit::apply_draft(&dir, cfg, &repo, &draft_id(who), None, &report, &[("glossary.yaml".into(), Some(t))], &edit::Note { via: &format!("{} via page", who), loaded: Some(&ont), ..Default::default() }, None).written);
        };
        reword("Dana", "Who pays.");
        reword("Sam", "Who eats.");
        assert!(publish("Dana").written);
        let e = update(&repo, &draft(&repo, "sam").unwrap().unwrap(), "Sam via page").unwrap_err();
        assert!(e.starts_with("In glossary.yaml, the word \"client\" (its description) was changed on main and in your branch"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_whole_id_is_swapped() {
        assert_eq!(swap_word("HR-003 HR-0031 XHR-003 (HR-003), HR-003-b", "HR-003", "HR-004"), "HR-004 HR-0031 XHR-003 (HR-004), HR-003-b");
    }

    #[test]
    fn branch_names_are_safe_and_a_space_sharing_a_repository_is_scoped() {
        assert_eq!(draft_id("Vinay K"), "vinay-k");
        assert_eq!(draft_id("Vinay via page"), "vinay");
        assert!(draft_id("李").starts_with("person-"));
        // an app person's draft: 64 bits of mark, a draft of their own for each exact name and sign-in
        let maya = host_draft_id("Maya", "acme-sign-in");
        assert!(maya.starts_with("host--maya-") && maya.len() == "host--maya-".len() + 16 && safe_id(&maya).is_ok(), "{}", maya);
        assert_ne!(maya, host_draft_id("maya", "acme-sign-in"));
        assert_ne!(maya, host_draft_id("Maya", "other-sign-in"));
        assert_eq!(maya, host_draft_id("Maya", "acme-sign-in"));
        assert!(safe_id("p-20261128-120000-1").is_ok());
        assert!(safe_id("../x").is_err() && safe_id("-x").is_err() && safe_id("x.lock").is_err() && safe_id("a b").is_err());
        assert_eq!(merged_line("Why.\n\nMerged proposals/p-1"), Some("proposals/p-1".into()));
        assert_eq!(merged_line("Merged something else"), None);
        if !edit::git_available() {
            return;
        }
        let root = std::env::temp_dir().join(format!("lorefile-branch-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        sh(&root, &["init", "-q", "-b", "main"]);
        let dir = root.join("brand");
        crate::spaces::write_starter(&dir).unwrap();
        assert_eq!(edit::init_space(&dir, &root, "person via CLI"), "on");
        let repo = Repo::of(&dir, &root).unwrap().expect("the folder of spaces' repository");
        assert_eq!(repo.refname(Kind::Draft, "vinay").unwrap(), "refs/heads/drafts/brand/vinay");
        let (name, _) = open(&repo, Kind::Proposal, "p-1", &[("types/x.yaml".into(), Some("entity: X\n".into()))], "agent via MCP", "x").unwrap();
        assert_eq!(name, "proposals/brand/p-1");
        assert_eq!(repo.changed(&repo.head().unwrap(), &name).unwrap(), vec![("types/x.yaml".to_string(), false)], "paths are the space's own");
        let l = listing(&repo, &[], None).unwrap();
        assert_eq!(l["branches"].as_array().unwrap().len(), 0, "a proposal branch with no proposal file is not shown");
        let _ = std::fs::remove_dir_all(&root);
    }
}
