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
//! Every step runs with the time limit and back-off of `edit::plumb`. The ref is moved last, so a
//! branch git stopped answering about is made whole or not at all: what is left behind is objects
//! nobody points at, which git tidies away by itself.
//!
//! Only a space whose history is its own repository gets branches (`Repo::of`); a space inside
//! another project's repository is left alone, as its history is.

use crate::edit::{self, plumb, plumb_bytes};
use crate::loader::Overrides;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// "No such ref yet" for `update-ref`'s old value.
const ZERO: &str = "0000000000000000000000000000000000000000";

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

/// A branch id as git accepts it in a ref name: letters, digits, `-`, `_`, `.`.
fn safe_id(id: &str) -> Result<String, String> {
    let ok = !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !id.starts_with(['-', '.']) && !id.ends_with(".lock") && !id.contains("..");
    if ok {
        Ok(id.to_string())
    } else {
        Err(format!("`{}` can't be a branch name", id))
    }
}

/// Removes a file when dropped: the temporary index, the temporary texts.
struct Scratch(Vec<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            let _ = std::fs::remove_file(p.with_extension("lock"));
        }
    }
}

fn scratch_path(what: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::env::temp_dir().join(format!("lorefile-{}-{}-{}", what, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))
}

/// Author (and committer) for `commit-tree`, as the commit paths in `edit` set them: whoever made
/// the change is the author; the committer is `committer` when given, else the repository's own
/// identity, else Lorefile's.
fn identity_env(top: &Path, author: &str, committer: Option<&str>) -> Vec<(&'static str, String)> {
    let (an, ae) = edit::identity(author);
    let mut env = vec![("GIT_AUTHOR_NAME", an), ("GIT_AUTHOR_EMAIL", ae)];
    let (cn, ce) = match committer {
        Some(c) => edit::identity(c),
        None => match plumb(top, &["config", "user.email"], None, &[]) {
            Ok(e) if !e.trim().is_empty() => return env,
            _ => (edit::LOREFILE_NAME.to_string(), edit::LOREFILE_EMAIL.to_string()),
        },
    };
    env.push(("GIT_COMMITTER_NAME", cn));
    env.push(("GIT_COMMITTER_EMAIL", ce));
    env
}

/// Who made a branch, as History says it: "Vinay", "Claude Code", "an agent".
fn who_words(author: &str) -> String {
    if author.to_ascii_lowercase().starts_with("agent") {
        let a = crate::review::agent_label(author);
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
        let head = match plumb(&top, &["symbolic-ref", "-q", "HEAD"], None, &[]) {
            Ok(h) => h.trim().to_string(),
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

    fn git(&self, args: &[&str]) -> Result<String, String> {
        plumb(&self.top, args, None, &[])
    }

    /// The full ref of a branch: `refs/heads/proposals/p-20261128-1`.
    pub fn refname(&self, kind: Kind, id: &str) -> Result<String, String> {
        Ok(format!("refs/heads/{}/{}{}", kind.folder(), self.scope, safe_id(id)?))
    }

    /// The name people see: `proposals/p-20261128-1`.
    pub fn short(refname: &str) -> String {
        refname.trim_start_matches("refs/heads/").to_string()
    }

    /// The id inside a branch name: `drafts/brand/vinay` → `vinay` (this repo's scope dropped).
    fn id_of(&self, short: &str) -> String {
        let rest = short.split_once('/').map(|(_, r)| r).unwrap_or(short);
        rest.strip_prefix(self.scope.as_str()).unwrap_or(rest).to_string()
    }

    /// Where a branch points now; `Ok(None)` when there is no such branch.
    pub fn tip(&self, refname: &str) -> Result<Option<String>, String> {
        match self.git(&["rev-parse", "-q", "--verify", &format!("{}^{{commit}}", refname)]) {
            Ok(t) if !t.trim().is_empty() => Ok(Some(t.trim().to_string())),
            Ok(_) => Ok(None),
            Err(e) if edit::is_silent(&e) => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// `main`'s tip: the commit the folder has checked out.
    pub fn head(&self) -> Result<String, String> {
        self.git(&["rev-parse", "--verify", "HEAD^{commit}"]).map(|s| s.trim().to_string())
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
        let raw = self.git(&["-c", "core.quotePath=false", "diff-tree", "-r", "--no-renames", "--name-status", "-z", from, to, "--", &self.pathspec()])?;
        let parts: Vec<&str> = raw.split('\0').filter(|p| !p.is_empty()).collect();
        let mut out = Vec::new();
        for pair in parts.chunks(2) {
            let [status, path] = pair else { continue };
            if let Some(rel) = path.strip_prefix(self.prefix.as_str()) {
                out.push((rel.to_string(), status.starts_with('D')));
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
        let input: String = rels.iter().map(|r| format!("{}:{}{}\n", rev, self.prefix, r)).collect();
        let raw = plumb_bytes(&self.top, &["cat-file", "--batch"], Some(input.into_bytes()))?;
        let mut at = 0usize;
        for rel in rels {
            let nl = raw[at..].iter().position(|b| *b == b'\n').map(|i| at + i).ok_or("git cat-file stopped early")?;
            let head = String::from_utf8_lossy(&raw[at..nl]).to_string();
            at = nl + 1;
            let f: Vec<&str> = head.split_whitespace().collect();
            if f.len() == 3 && f[1] == "blob" {
                let n: usize = f[2].parse().map_err(|_| "git cat-file: a size that is not a number")?;
                let end = (at + n).min(raw.len());
                out.insert(rel.clone(), Some(String::from_utf8_lossy(&raw[at..end]).to_string()));
                at = end + 1;
            } else {
                out.insert(rel.clone(), None);
            }
        }
        Ok(out)
    }

    /// A commit holding `base`'s tree with these files (relative to the space) written or removed,
    /// with these parents, made in a temporary index: the folder, its index and every branch stay
    /// as they are. Returns the new commit's id; no ref points at it yet.
    pub fn commit(&self, base: &str, parents: &[&str], files: &[(String, Option<String>)], author: &str, committer: Option<&str>, message: &str) -> Result<String, String> {
        let index = scratch_path("index");
        let texts = scratch_path("texts");
        let _clean = Scratch(vec![index.clone(), texts.clone()]);
        let env = vec![("GIT_INDEX_FILE", index.to_string_lossy().to_string())];
        plumb(&self.top, &["read-tree", base], None, &env)?;
        let mut lines = String::new();
        let written: Vec<&(String, Option<String>)> = files.iter().filter(|(_, t)| t.is_some()).collect();
        if !written.is_empty() {
            std::fs::create_dir_all(&texts).map_err(|e| format!("could not write a temporary file: {}", e))?;
            let mut paths = String::new();
            for (i, (_, t)) in written.iter().enumerate() {
                let p = texts.join(i.to_string());
                std::fs::write(&p, t.as_deref().unwrap_or("")).map_err(|e| format!("could not write a temporary file: {}", e))?;
                paths.push_str(&p.to_string_lossy());
                paths.push('\n');
            }
            let shas = plumb(&self.top, &["hash-object", "-w", "--no-filters", "--stdin-paths"], Some(paths.into_bytes()), &[])?;
            let shas: Vec<&str> = shas.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            if shas.len() != written.len() {
                return Err("git hash-object gave fewer ids than files".into());
            }
            for ((rel, _), sha) in written.iter().zip(shas) {
                lines.push_str(&format!("100644 {}\t{}{}\n", sha, self.prefix, rel));
            }
        }
        for (rel, _) in files.iter().filter(|(_, t)| t.is_none()) {
            lines.push_str(&format!("0 {}\t{}{}\n", ZERO, self.prefix, rel));
        }
        if !lines.is_empty() {
            plumb(&self.top, &["update-index", "--index-info"], Some(lines.into_bytes()), &env)?;
        }
        let tree = plumb(&self.top, &["write-tree"], None, &env)?.trim().to_string();
        let mut args: Vec<String> = vec!["commit-tree".into(), tree];
        for p in parents {
            args.extend(["-p".to_string(), p.to_string()]);
        }
        args.extend(["-m".to_string(), message.to_string()]);
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        plumb(&self.top, &a, None, &identity_env(&self.top, author, committer)).map(|s| s.trim().to_string())
    }

    /// Point a branch at `new`. `old` is where it must point now (`None`: it must not exist yet),
    /// so two saves at once never lose one.
    pub fn set(&self, refname: &str, new: &str, old: Option<&str>) -> Result<(), String> {
        self.git(&["update-ref", "-m", "lorefile", refname, new, old.unwrap_or(ZERO)]).map(|_| ())
    }

    /// Remove a branch that still points at `old`.
    pub fn delete(&self, refname: &str, old: &str) -> Result<(), String> {
        self.git(&["update-ref", "-d", refname, old]).map(|_| ())
    }

    /// Every draft, proposal and import branch of this space: (short name, kind, id, tip, author, date, subject).
    pub fn list(&self) -> Result<Vec<Branch>, String> {
        let pats: Vec<String> = Kind::ALL.iter().map(|k| format!("refs/heads/{}/{}", k.folder(), self.scope.trim_end_matches('/'))).map(|p| p.trim_end_matches('/').to_string()).collect();
        let mut args = vec!["for-each-ref", "--format=%(refname)%1f%(objectname)%1f%(authorname)%1f%(authordate:iso-strict)%1f%(contents:subject)"];
        args.extend(pats.iter().map(|p| p.as_str()));
        let raw = self.git(&args)?;
        let mut out = Vec::new();
        for line in raw.lines() {
            let f: Vec<&str> = line.split('\u{1f}').collect();
            if f.len() < 5 {
                continue;
            }
            let short = Repo::short(f[0]);
            let Some(kind) = Kind::of(&short) else { continue };
            let id = self.id_of(&short);
            // in a repository of its own, a name with a slash belongs to no space of ours
            if self.scope.is_empty() && id.contains('/') {
                continue;
            }
            out.push(Branch { name: short, kind, id, tip: f[1].to_string(), author: f[2].to_string(), at: f[3].to_string(), subject: f[4].to_string() });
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

    pub fn behind(&self) -> bool {
        self.base != self.head
    }
}

/// The draft of the person `id` (`draft_id`), if there is one.
pub fn draft(repo: &Repo, id: &str) -> Result<Option<Draft>, String> {
    let refname = repo.refname(Kind::Draft, id)?;
    let Some(tip) = repo.tip(&refname)? else { return Ok(None) };
    let head = repo.head()?;
    let base = repo.git(&["merge-base", &head, &tip])?.trim().to_string();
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
    let log = repo.git(&["log", "--no-merges", "--format=%aI%x1f%an", &format!("{}..{}", base, tip)])?;
    let rows: Vec<(&str, &str)> = log.lines().filter_map(|l| l.split_once('\u{1f}')).collect();
    let (last, author) = rows.first().map(|(a, n)| (a.to_string(), n.to_string())).unwrap_or_default();
    let since = rows.last().map(|(a, _)| a.to_string()).unwrap_or_default();
    Ok(Some(Draft { branch: Repo::short(&refname), refname, tip, base, head, files, changes: rows.len(), since, last, author }))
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
    // a text nested past what the parser reads in fair time is never parsed (0.4.0 review, S7)
    if [m, b, n].iter().any(|t| crate::plainyaml::too_deep("", t).is_some()) {
        return false;
    }
    let value = |t: &str| serde_yaml::from_str::<serde_yaml::Value>(t).ok();
    match edit::merge_yaml(m, b, n) {
        Some(merged) => value(&merged).is_some() && value(&merged) == value(m),
        None => false,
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

/// Update my draft: bring in what `main` gained since the draft began, as a merge on the draft
/// branch (the draft's own saves keep their count). A file both changed is merged line by line,
/// else key by key; when the two really overlap, nothing changes and the answer names the file.
pub fn update(repo: &Repo, d: &Draft, by: &str) -> Result<String, String> {
    if !d.behind() {
        return Ok("Your draft already has everything on main".into());
    }
    let lock = edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let rels: Vec<String> = d.files.iter().map(|(f, _)| f.clone()).collect();
    let base = repo.read(&d.base, &rels)?;
    let now = repo.read(&d.head, &rels)?;
    let mut files: Vec<(String, Option<String>)> = Vec::new();
    for (f, mine) in &d.files {
        let (b, n) = (base.get(f).cloned().flatten(), now.get(f).cloned().flatten());
        let merged = if n == b || n == *mine {
            mine.clone()
        } else if edit::is_trust_file(f) {
            crate::trust::merge_draft(n.as_deref(), b.as_deref(), mine.as_deref())?
        } else {
            match (&n, &b, mine) {
                (Some(n), Some(b), Some(m)) => match edit::merge3(n, b, m).or_else(|| edit::merge_yaml(n, b, m)) {
                    // the merge read as YAML is written with LF: it keeps main's line ends
                    Some(t) => Some(edit::keep_line_ends(Some(n), &t)),
                    None => return Err(format!("{} was changed on main in the same lines as your draft, so the two can't be lined up by themselves. Discard your draft, or open {} and make your change again.", f, f)),
                },
                _ => return Err(format!("{} was created or removed on one side and changed on the other since your draft began. Discard your draft, or make your change again.", f)),
            }
        };
        files.push((f.clone(), merged));
    }
    let message = format!("Update the draft with {}", repo.main);
    let commit = repo.commit(&d.head, &[&d.tip, &d.head], &files, by, None, &message)?;
    repo.set(&d.refname, &commit, Some(&d.tip))?;
    Ok(format!("Your draft now has everything on {} as well", repo.main))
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
    json!({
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
        let new = repo.commit(&head, &[&head, tip], &set, note.via, committer, &message)?;
        let tree_of = |c: &str| plumb(&top_c, &["rev-parse", &format!("{}^{{tree}}", c)], None, &[]).map(|t| t.trim().to_string());
        if tree_of(&new)? == tree_of(&head)? {
            return Ok(None);
        }
        match plumb(&top_c, &["update-ref", "-m", "lorefile: merge", "HEAD", &new, &head], None, &[]) {
            Ok(_) => {
                // the folder's own index: these files are committed as they are now
                let mut reset: Vec<&str> = vec!["reset", "-q", "--"];
                reset.extend(rels.iter().map(|r| r.as_str()));
                let _ = edit::git(&top_c, &reset);
                return plumb(&top_c, &["rev-parse", "--short", &new], None, &[]).map(|s| Some(s.trim().to_string()));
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
pub fn listing(repo: &Repo, proposals: &[crate::proposals::Proposal], me: Option<&str>) -> Result<Json, String> {
    let head = repo.head()?;
    let main_line = repo.git(&["log", "-1", "--format=%h%x1f%s%x1f%an%x1f%aI", &head])?;
    let m: Vec<&str> = main_line.trim().split('\u{1f}').collect();
    let at = |i: usize| m.get(i).copied().unwrap_or("").to_string();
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
                    j["headline"] = json!(if p.summary.trim().is_empty() { format!("a change to {}", p.file) } else { p.summary.clone() });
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
                        j["headline"] = json!(if p.summary.trim().is_empty() { format!("{} files", p.parts().len()) } else { p.summary.clone() });
                    }
                }
                let base = repo.git(&["merge-base", &head, &b.tip])?.trim().to_string();
                let files = repo.changed(&base, &b.tip)?.len();
                let log = repo.git(&["log", "--no-merges", "--format=%aI", &format!("{}..{}", base, b.tip)])?;
                let dates: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
                j["files"] = json!(files);
                j["changes"] = json!(dates.len());
                j["since"] = json!(dates.last().copied().unwrap_or(""));
                j["behind"] = json!(base != head);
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

/// One branch's changes against where it meets `main`, as a unified diff of the space's files.
pub fn diff(repo: &Repo, short: &str) -> Result<Json, String> {
    let Some(kind) = Kind::of(short) else { return Err(format!("`{}` is not a draft, proposal or import branch", short)) };
    let id = repo.id_of(short);
    let refname = repo.refname(kind, &id)?;
    let Some(tip) = repo.tip(&refname)? else { return Err(format!("there is no branch {}", short)) };
    let head = repo.head()?;
    let base = repo.git(&["merge-base", &head, &tip])?.trim().to_string();
    // PLAIN_DIFF: the folder's settings start no program while a person reads the branch
    let mut args: Vec<String> = ["-c", "core.quotePath=false", "diff"].into_iter().chain(edit::PLAIN_DIFF).map(String::from).collect();
    if !repo.prefix.is_empty() {
        args.push(format!("--relative={}", repo.prefix.trim_end_matches('/')));
    }
    args.extend([base, tip.clone(), "--".into(), repo.pathspec()]);
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let mut text = repo.git(&a)?;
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

    #[test]
    fn branch_names_are_safe_and_a_space_sharing_a_repository_is_scoped() {
        assert_eq!(draft_id("Vinay K"), "vinay-k");
        assert_eq!(draft_id("Vinay via page"), "vinay");
        assert!(draft_id("李").starts_with("person-"));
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
