//! The built-in history backend (#54, feature `git-builtin`): libgit2, linked into the program, does
//! everything the git program did, and never starts a process. No hook, filter program, textconv,
//! ssh program, password helper, askpass or proxy command runs: libgit2 has no code path that starts
//! one. The folder stays an ordinary git repository, so any git tool reads it as before.
//!
//! Every file is written into a commit as the bytes Lorefile wrote (no crlf or ident filter on the
//! way in), so a Windows file round-trips unchanged. Errors are libgit2's, in words; none is
//! `GIT_SILENT`, since nothing here waits on a program.
//!
//! A file `.gitattributes` sends through a filter program (git-crypt encrypts, Git LFS swaps in a
//! pointer) is never committed, nor checked out by a Pull: the filter can't run here, so the file
//! would go into history in plain text, or onto disk still encrypted. Each commit and Pull refuses
//! it first, in words (0.4.6 lane F). A `.git` libgit2 can't open (a SHA-256 repository) is said
//! too, never taken for no repository.

use super::{canon_or, CommitAsk, DiffAsk, Entry, History, How, Ident, LogAsk, RefRow};
use crate::edit::{canon, Carried, LOREFILE_EMAIL, LOREFILE_NAME};
use git2::{AttrCheckFlags, AttrValue, Commit, Delta, DiffOptions, ErrorCode, Index, IndexEntry, IndexTime, Oid, Repository, Signature, Sort, Status, StatusOptions, Tree};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// libgit2, in this process.
pub(crate) struct Builtin;

/// git's tree with nothing in it: what a first commit is compared with.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// libgit2's error as a sentence. A lock another program holds says so, as git's own words would.
pub(crate) fn words(e: git2::Error) -> String {
    let m = e.message().trim().to_string();
    if e.code() == ErrorCode::Locked || m.contains(".lock") && m.contains("exists") {
        return format!("another program is saving to this history right now (git's lock file is there), so nothing was committed; try again in a moment ({})", m);
    }
    m
}

pub(super) fn open(at: &Path) -> Result<Repository, String> {
    Repository::discover(at).map_err(words)
}

/// Why history is off for a folder whose path has a `.git` libgit2 can't open, in plain words: a
/// SHA-256 or reftable repository by name (libgit2 1.9 reads neither), anything else in libgit2's.
fn unreadable(e: &git2::Error) -> String {
    let m = e.message().trim();
    let (why, git_can) = if m.contains("object format") && m.contains("sha256") {
        ("this space's repository uses git's SHA-256 format, which Lorefile can't read yet".to_string(), true)
    } else if m.contains("extensions.refstorage") {
        ("this space's repository keeps its branches in git's reftable format, which Lorefile can't read yet".to_string(), true)
    } else {
        // an extension libgit2 doesn't know (a partial clone) is one the git that wrote it does;
        // another user's folder, or a newer repository version, git refuses too
        (format!("Lorefile can't open this space's repository ({})", m), m.contains("unsupported extension name"))
    };
    format!("History is off: {}. Saves still write the files{}", why, if git_can { "; commit them with git." } else { ". Run git status in this folder to see what git says." })
}

/// The filter driver git attributes name for `path` (from the top), read as `flags` say: none when
/// the attribute is unset, `-filter`, or a bare `filter`, none of which names a driver.
fn filter_of(r: &Repository, path: &str, flags: AttrCheckFlags) -> Result<Option<String>, String> {
    let v = r.get_attr_bytes(Path::new(path), "filter", flags).map_err(words)?;
    Ok(match AttrValue::from_bytes(v) {
        AttrValue::String(s) if !s.is_empty() => Some(s.to_string()),
        AttrValue::Bytes(b) if !b.is_empty() => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    })
}

/// The first of `paths` (from the top) a git filter is meant to change, with its filter: as `git
/// add` reads the attributes (the folder's `.gitattributes`, then the index's, then git's own
/// attribute files), and, with `tree`, as that tree's own `.gitattributes` say (what a branch
/// commit is built on, or what a Pull brings). The built-in runs no filter, so such a file would
/// go into history, or onto disk, as it is (0.4.6 lane F).
pub(super) fn first_filtered(r: &Repository, tree: Option<&Tree>, paths: &[String]) -> Result<Option<(String, String)>, String> {
    for p in paths {
        if let Some(f) = filter_of(r, p, AttrCheckFlags::FILE_THEN_INDEX)? {
            return Ok(Some((p.clone(), f)));
        }
    }
    if let Some(t) = tree {
        // a second handle whose index is the tree, in memory only (never written): its attributes
        // are read from the tree's own .gitattributes
        let other = Repository::open(r.path()).map_err(words)?;
        let mut idx = Index::new().map_err(words)?;
        idx.read_tree(t).map_err(words)?;
        other.set_index(&mut idx).map_err(words)?;
        for p in paths {
            if let Some(f) = filter_of(&other, p, AttrCheckFlags::INDEX_ONLY)? {
                return Ok(Some((p.clone(), f)));
            }
        }
    }
    Ok(None)
}

/// `Err` in words when one of `paths` is a file a git filter is meant to change; `end` says what did
/// not happen and what to do instead.
fn refuse_filtered(r: &Repository, tree: Option<&Tree>, paths: &[String], end: (&str, &str)) -> Result<(), String> {
    match first_filtered(r, tree, paths)? {
        Some((path, filter)) => Err(super::filtered_words(&path, &filter, super::CANT_RUN, end)),
        None => Ok(()),
    }
}

/// The repository's working folder, made whole.
pub(super) fn work(repo: &Repository) -> Result<PathBuf, String> {
    repo.workdir().map(canon).ok_or_else(|| "this repository has no working folder".to_string())
}

/// `path` (absolute, or relative to `here`) as a path from the top of the repository, with `/`.
/// `None` when it lies outside it.
fn from_top(work: &Path, here: &Path, path: &str) -> Option<String> {
    let p = Path::new(path);
    let full = if p.is_absolute() { canon_or(p) } else if path == "." || path.is_empty() { here.to_path_buf() } else { canon_or(&here.join(p)) };
    full.strip_prefix(work).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
}

/// What a commit (or ref) `spec` names. `@{u}` is the upstream of the branch `HEAD` names.
fn object<'r>(repo: &'r Repository, spec: &str) -> Result<git2::Object<'r>, git2::Error> {
    if spec == "@{u}" || spec == "@{upstream}" {
        let head = repo.head()?;
        let name = head.shorthand().unwrap_or("HEAD").to_string();
        let up = repo.find_branch(&name, git2::BranchType::Local)?.upstream()?;
        return up.get().peel(git2::ObjectType::Commit);
    }
    repo.revparse_single(spec)
}

fn commit_of<'r>(repo: &'r Repository, spec: &str) -> Result<Commit<'r>, git2::Error> {
    object(repo, spec)?.peel_to_commit()
}

/// The tree of the commit `rev` names; `None` when it names none (a history with no commit yet). A commit
/// or a tree that is there and can't be read is an error.
fn tree_if_any<'r>(repo: &'r Repository, rev: &str) -> Result<Option<Tree<'r>>, String> {
    match commit_of(repo, rev) {
        Ok(c) => c.tree().map(Some).map_err(words),
        Err(e) if matches!(e.code(), ErrorCode::NotFound | ErrorCode::UnbornBranch | ErrorCode::InvalidSpec | ErrorCode::Ambiguous) => Ok(None),
        Err(e) => Err(words(e)),
    }
}

fn tree_at<'r>(repo: &'r Repository, spec: &str) -> Result<Option<Tree<'r>>, git2::Error> {
    if spec == EMPTY_TREE {
        return Ok(None);
    }
    object(repo, spec)?.peel_to_tree().map(Some)
}

/// The committer when the caller names none: the repository's own identity (any git config says
/// it), else Lorefile's.
fn own_identity(repo: &Repository) -> Signature<'static> {
    let has_email = repo.config().ok().and_then(|c| c.get_string("user.email").ok()).is_some_and(|e| !e.trim().is_empty());
    if has_email {
        if let Ok(s) = repo.signature() {
            return s.to_owned();
        }
    }
    Signature::now(LOREFILE_NAME, LOREFILE_EMAIL).expect("Lorefile's identity is a valid signature")
}

fn sig(who: &Ident) -> Result<Signature<'static>, String> {
    match who.when {
        Some((secs, off)) => Signature::new(&who.name, &who.email, &git2::Time::new(secs, off)).map_err(words),
        None => Signature::now(&who.name, &who.email).map_err(words),
    }
}

/// `git commit -m`'s cleanup: whitespace trimmed at the line ends and the edges, one newline last.
fn tidy(message: &str) -> String {
    git2::message_prettify(message, None).unwrap_or_else(|_| format!("{}\n", message.trim_end()))
}

/// An index entry for a file of the folder, its stat data read from disk so git's own `status`
/// takes it as unchanged without reading it again.
fn entry_for(path: &str, meta: &std::fs::Metadata, mode: u32) -> IndexEntry {
    #[cfg(unix)]
    let (ctime, mtime, dev, ino, uid, gid) = {
        use std::os::unix::fs::MetadataExt;
        (IndexTime::new(meta.ctime() as i32, meta.ctime_nsec() as u32), IndexTime::new(meta.mtime() as i32, meta.mtime_nsec() as u32), meta.dev() as u32, meta.ino() as u32, meta.uid(), meta.gid())
    };
    #[cfg(not(unix))]
    let (ctime, mtime, dev, ino, uid, gid) = {
        let secs = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| IndexTime::new(d.as_secs() as i32, d.subsec_nanos())).unwrap_or(IndexTime::new(0, 0));
        (secs(meta.created()), secs(meta.modified()), 0u32, 0u32, 0u32, 0u32)
    };
    IndexEntry { ctime, mtime, dev, ino, mode, uid, gid, file_size: meta.len() as u32, id: Oid::ZERO_SHA1, flags: path.len().min(0xfff) as u16, flags_extended: 0, path: path.as_bytes().to_vec() }
}

/// The file's mode as git records it: a symbolic link, an executable or a plain file.
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    if meta.file_type().is_symlink() {
        return 0o120000;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            return 0o100755;
        }
    }
    0o100644
}

/// Bring `path` (from the top) in the index up to the folder: its bytes as they are, or gone.
fn stage(index: &mut Index, work: &Path, path: &str) -> Result<(), String> {
    let full = work.join(path);
    match std::fs::symlink_metadata(&full) {
        Ok(meta) if !meta.is_dir() => {
            let mode = mode_of(&meta);
            let bytes = if mode == 0o120000 {
                std::fs::read_link(&full).map(|t| t.to_string_lossy().as_bytes().to_vec())
            } else {
                std::fs::read(&full)
            }
            .map_err(|e| format!("could not read {}: {}", path, e))?;
            index.add_frombuffer(&entry_for(path, &meta, mode), &bytes).map_err(words)
        }
        _ => match index.remove_path(Path::new(path)) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ErrorCode::NotFound => Ok(()),
            Err(e) => Err(words(e)),
        },
    }
}

/// The paths (from the top) under `specs` that are new, changed or gone, staged or not, ignored
/// files and this computer's own (`stays_here`) left out and submodules never looked into.
pub(super) fn changed_paths(repo: &Repository, specs: &[String]) -> Result<Vec<(String, Status)>, String> {
    let mut so = StatusOptions::new();
    so.include_untracked(true).recurse_untracked_dirs(true).exclude_submodules(true).include_ignored(false).disable_pathspec_match(true);
    for s in specs.iter().filter(|s| !s.is_empty()) {
        so.pathspec(s);
    }
    let work = work(repo)?;
    let st = repo.statuses(Some(&mut so)).map_err(words)?;
    Ok(st.iter().filter(|e| !e.status().is_ignored() && e.status() != Status::CURRENT).filter_map(|e| e.path().ok().map(|p| (p.to_string(), e.status()))).filter(|(p, _)| !super::stays_here(&work, p)).collect())
}

/// The commit of `specs` (from the top; none: everything): the folder's files there staged as they
/// are, then committed alone, as `git commit -- <paths>` does (other staged paths stay staged).
/// A file a git filter is meant to change refuses the whole commit before anything is staged;
/// `end` says what did not happen and what to do instead (0.4.6 lane F).
#[allow(clippy::too_many_arguments)]
fn commit_specs(repo: &Repository, specs: &[String], author: Option<&Ident>, committer: Option<&Ident>, message: &str, skip_same: bool, allow_empty: bool, end: (&str, &str)) -> Result<Option<String>, String> {
    let work = work(repo)?;
    let changed = changed_paths(repo, specs)?;
    // a file that is there carries its bytes into the commit; one that is gone carries none
    let carried: Vec<String> = changed.iter().filter(|(p, _)| std::fs::symlink_metadata(work.join(p)).is_ok_and(|m| m.is_file())).map(|(p, _)| p.clone()).collect();
    refuse_filtered(repo, None, &carried, end)?;
    let mut index = repo.index().map_err(words)?;
    for (path, _) in changed {
        stage(&mut index, &work, &path)?;
    }
    let head = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
    let head_tree = head.as_ref().and_then(|c| c.tree().ok());
    let mut opts = DiffOptions::new();
    opts.disable_pathspec_match(true).ignore_submodules(true);
    for s in specs.iter().filter(|s| !s.is_empty()) {
        opts.pathspec(s);
    }
    let diff = repo.diff_tree_to_index(head_tree.as_ref(), Some(&index), Some(&mut opts)).map_err(words)?;
    let touched: Vec<String> = diff.deltas().filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/"))).filter(|p| !super::stays_here(&work, p)).collect();
    index.write().map_err(words)?;
    if touched.is_empty() && !allow_empty {
        return if skip_same { Ok(None) } else { Err("nothing to commit, working tree clean".into()) };
    }
    // the commit's tree: HEAD's, with only these paths taken from the index
    let mut only = Index::new().map_err(words)?;
    if let Some(t) = &head_tree {
        only.read_tree(t).map_err(words)?;
    }
    for path in &touched {
        match index.get_path(Path::new(path), 0) {
            Some(e) => only.add(&e).map_err(words)?,
            None => {
                let _ = only.remove_path(Path::new(path));
            }
        }
    }
    let tree = repo.find_tree(only.write_tree_to(repo).map_err(words)?).map_err(words)?;
    let committer = match committer {
        Some(c) => sig(c)?,
        None => own_identity(repo),
    };
    let author = match author {
        Some(a) => sig(a)?,
        None => committer.clone(),
    };
    let parents: Vec<&Commit> = head.iter().collect();
    let id = repo.commit(Some("HEAD"), &author, &committer, &tidy(message), &tree, &parents).map_err(words)?;
    short_of(repo, id).map(Some)
}

fn short_of(repo: &Repository, id: Oid) -> Result<String, String> {
    let obj = repo.find_object(id, None).map_err(words)?;
    let buf = obj.short_id().map_err(words)?;
    Ok(buf.as_str().unwrap_or_default().to_string())
}

/// A time as `%aI` writes it: `2026-12-07T09:30:00+05:30`.
fn iso(t: git2::Time) -> String {
    let off = chrono::FixedOffset::east_opt(t.offset_minutes() * 60).unwrap_or_else(|| chrono::FixedOffset::east_opt(0).expect("zero offset"));
    chrono::DateTime::from_timestamp(t.seconds(), 0).map(|d| d.with_timezone(&off).format("%Y-%m-%dT%H:%M:%S%:z").to_string()).unwrap_or_default()
}

/// How long ago, as git's `%ar` says it (`show_date_relative`).
pub(crate) fn ago(then: i64, now: i64) -> String {
    let plural = |n: i64, one: &str| format!("{} {}{} ago", n, one, if n == 1 { "" } else { "s" });
    if then > now {
        return "in the future".into();
    }
    let mut diff = now - then;
    if diff < 90 {
        return plural(diff, "second");
    }
    diff = (diff + 30) / 60;
    if diff < 90 {
        return plural(diff, "minute");
    }
    diff = (diff + 30) / 60;
    if diff < 36 {
        return plural(diff, "hour");
    }
    diff = (diff + 12) / 24;
    if diff < 14 {
        return plural(diff, "day");
    }
    if diff < 70 {
        return plural((diff + 3) / 7, "week");
    }
    if diff < 365 {
        return plural((diff + 15) / 30, "month");
    }
    if diff < 1825 {
        let total = (diff * 12 * 2 + 365) / (365 * 2);
        let (years, months) = (total / 12, total % 12);
        if months > 0 {
            return format!("{} year{}, {}", years, if years == 1 { "" } else { "s" }, plural(months, "month"));
        }
        return plural(years, "year");
    }
    plural((diff + 183) / 365, "year")
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The files that differ between two trees, limited to `specs` (from the top; none: all). A
/// submodule is listed by its commit, as `git diff-tree` lists it; nothing inside it is read.
fn delta_paths(repo: &Repository, from: Option<&Tree>, to: Option<&Tree>, specs: &[String]) -> Result<Vec<(char, String)>, String> {
    let mut opts = DiffOptions::new();
    opts.disable_pathspec_match(true);
    for s in specs.iter().filter(|s| !s.is_empty()) {
        opts.pathspec(s);
    }
    let diff = repo.diff_tree_to_tree(from, to, Some(&mut opts)).map_err(words)?;
    Ok(diff
        .deltas()
        .filter_map(|d| {
            let st = match d.status() {
                Delta::Added => 'A',
                Delta::Deleted => 'D',
                _ => 'M',
            };
            let p = if st == 'D' { d.old_file().path() } else { d.new_file().path() };
            p.map(|p| (st, p.to_string_lossy().replace('\\', "/")))
        })
        .collect())
}

/// A commit's parent's tree to compare it with (`None` for a first commit: the empty tree).
fn parent_tree<'r>(c: &Commit<'r>) -> Option<Tree<'r>> {
    c.parent(0).ok().and_then(|p| p.tree().ok())
}

/// Whether `c` changes anything under `specs`: against its first parent, or for a merge on the
/// whole graph, against every parent (git's default history simplification).
fn touches(repo: &Repository, c: &Commit, specs: &[String], first_parent: bool) -> Result<bool, String> {
    let tree = c.tree().map_err(words)?;
    if c.parent_count() <= 1 || first_parent {
        return Ok(!delta_paths(repo, parent_tree(c).as_ref(), Some(&tree), specs)?.is_empty());
    }
    for p in c.parents() {
        if delta_paths(repo, p.tree().ok().as_ref(), Some(&tree), specs)?.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A walk over `range` (`a`, `a..b`), newest first.
fn walk<'r>(repo: &'r Repository, range: &str, first_parent: bool) -> Result<git2::Revwalk<'r>, git2::Error> {
    let mut w = repo.revwalk()?;
    // as git's own walk: newest first, and never a parent before its child
    w.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    match range.split_once("..") {
        Some((a, b)) => {
            let b = if b.is_empty() { "HEAD" } else { b };
            w.push(commit_of(repo, b)?.id())?;
            w.hide(commit_of(repo, a)?.id())?;
        }
        None => w.push(commit_of(repo, if range.is_empty() { "HEAD" } else { range })?.id())?,
    }
    if first_parent {
        w.simplify_first_parent()?;
    }
    Ok(w)
}

/// The path of `here` from the top (empty for the top itself).
fn here_from_top(work: &Path, here: &Path) -> String {
    canon(here).strip_prefix(work).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

/// A pathspec as the shell passes one (`:(literal)x`, `.`, a relative or absolute path) from the top.
fn spec_from_top(work: &Path, here: &Path, spec: &str) -> String {
    let s = spec.strip_prefix(":(literal)").unwrap_or(spec);
    from_top(work, here, s).unwrap_or_default()
}

impl History for Builtin {
    fn name(&self) -> &'static str {
        "builtin"
    }

    fn available(&self) -> Option<bool> {
        Some(true)
    }

    fn root(&self, dir: &Path) -> Result<Option<PathBuf>, String> {
        match Repository::discover(dir) {
            Ok(r) => Ok(r.workdir().map(canon)),
            // a `.git` on the path that libgit2 can't open (a SHA-256 repository) is said, never
            // taken for no repository: history would start over it, or saves go uncommitted with no
            // reason given (0.4.6 lane F)
            Err(e) if e.code() != ErrorCode::NotFound && canon(dir).ancestors().any(|a| std::fs::symlink_metadata(a.join(".git")).is_ok()) => Err(unreadable(&e)),
            Err(_) => Ok(None),
        }
    }

    fn ignored(&self, repo: &Path, path: &Path) -> Option<bool> {
        let r = open(repo).ok()?;
        let w = work(&r).ok()?;
        let rel = canon(path).strip_prefix(&w).ok()?.to_string_lossy().replace('\\', "/");
        if rel.is_empty() {
            return Some(false);
        }
        let rel = if path.is_dir() { format!("{}/", rel) } else { rel };
        r.is_path_ignored(Path::new(&rel)).ok()
    }

    fn init(&self, dir: &Path, author: &Ident, first: &str) -> Result<String, String> {
        // never over a `.git` that is there, readable or not (0.4.6 lane F): the caller checks
        // first, and libgit2 refuses to start again over a repository it finds
        let git = dir.join(".git");
        if std::fs::symlink_metadata(&git).is_ok() {
            return Err(format!("{} is there already, so no new history was started over it", git.display()));
        }
        let mut o = git2::RepositoryInitOptions::new();
        o.initial_head("main").no_reinit(true);
        let repo = Repository::init_opts(dir, &o).map_err(words)?;
        let mut cfg = repo.config().and_then(|c| c.open_level(git2::ConfigLevel::Local)).map_err(words)?;
        cfg.set_str("user.name", LOREFILE_NAME).map_err(words)?;
        cfg.set_str("user.email", LOREFILE_EMAIL).map_err(words)?;
        match commit_specs(&repo, &[], Some(author), None, first, false, true, ("history was not started", "Start it with git instead (git init, git add, git commit)")) {
            Ok(made) => made.ok_or_else(|| "the first commit was not made".to_string()),
            // a filtered file in the folder: the `.git` this call made a moment ago (none was there)
            // goes again, so the folder is left with no history, as it was
            Err(e) if super::is_filtered(&e) => {
                drop(cfg);
                drop(repo);
                let _ = std::fs::remove_dir_all(&git);
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    fn commit(&self, repo: &Path, ask: &CommitAsk) -> Result<Option<String>, String> {
        let r = open(repo)?;
        let w = work(&r)?;
        let mut specs = Vec::new();
        for p in ask.paths {
            match from_top(&w, &w, p) {
                Some(s) => specs.push(s),
                None => return Err(format!("{} is outside the repository at {}", p, w.display())),
            }
        }
        // a path that is the top itself is everything
        if specs.iter().any(|s| s.is_empty()) {
            specs.clear();
        }
        // a new file named here that `.gitignore` ignores: refused with the git program's words, as
        // its `git add` refuses, instead of a commit that leaves the file out (engineer review 5)
        let index = r.index().map_err(words)?;
        let ignored: Vec<&str> = specs
            .iter()
            .filter(|s| std::fs::symlink_metadata(w.join(s.as_str())).is_ok_and(|m| !m.is_dir()) && index.get_path(Path::new(s.as_str()), 0).is_none() && r.is_path_ignored(Path::new(s.as_str())).unwrap_or(false))
            .map(String::as_str)
            .collect();
        if !ignored.is_empty() {
            return Err(format!("The following paths are ignored by one of your .gitignore files:\n{}\nhint: Use -f if you really want to add them.", ignored.join("\n")));
        }
        commit_specs(&r, &specs, ask.author.as_ref(), ask.committer.as_ref(), ask.message, ask.skip_same, false, ("nothing was committed", "Commit it with git"))
    }

    fn can_lay(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<(), String> {
        let r = open(repo)?;
        let tree = tree_at(&r, rev).map_err(words)?;
        match first_filtered(&r, tree.as_ref(), paths)? {
            Some((path, filter)) => Err(super::filtered_words(&path, &filter, super::NOT_IN_A_SYNC, super::NOT_SYNCED)),
            None => Ok(()),
        }
    }

    fn can_commit(&self, repo: &Path, paths: &[String], merge: bool) -> Result<(), String> {
        let r = open(repo)?;
        let head = if merge { tree_at(&r, "HEAD").map_err(words)? } else { None };
        refuse_filtered(&r, head.as_ref(), paths, super::NOT_SAVED)
    }

    fn head_name(&self, repo: &Path, _how: How) -> Result<String, String> {
        let r = open(repo)?;
        let head = r.head().map_err(words)?;
        Ok(if r.head_detached().unwrap_or(false) { "HEAD".into() } else { head.shorthand().unwrap_or("HEAD").to_string() })
    }

    fn symbolic_head(&self, repo: &Path) -> Result<String, String> {
        let r = open(repo)?;
        let head = r.find_reference("HEAD").map_err(words)?;
        head.symbolic_target().ok().flatten().map(String::from).ok_or_else(|| "HEAD is not a branch".to_string())
    }

    fn status(&self, repo: &Path, scope: &Path) -> Option<Vec<String>> {
        let r = open(repo).ok()?;
        let w = work(&r).ok()?;
        let rel = canon(scope).strip_prefix(&w).ok()?.to_string_lossy().replace('\\', "/");
        let list = changed_paths(&r, std::slice::from_ref(&rel)).ok()?;
        let mut out: Vec<String> = list.into_iter().filter_map(|(p, _)| w.join(&p).strip_prefix(scope).ok().map(|x| x.to_string_lossy().to_string())).collect();
        out.sort();
        out.dedup();
        Some(out)
    }

    fn count(&self, repo: &Path, range: &str, first_parent: bool, scope: Option<&Path>, _how: How) -> Result<u64, String> {
        let r = open(repo)?;
        let w = work(&r)?;
        let specs: Vec<String> = scope.map(|s| vec![from_top(&w, &w, &s.to_string_lossy()).unwrap_or_default()]).unwrap_or_default();
        let mut n = 0;
        for id in walk(&r, range, first_parent).map_err(words)? {
            let c = r.find_commit(id.map_err(words)?).map_err(words)?;
            if scope.is_none() || touches(&r, &c, &specs, first_parent)? {
                n += 1;
            }
        }
        Ok(n)
    }

    fn remote_url(&self, repo: &Path, _how: How) -> Result<String, String> {
        // the address as written (`remote.origin.url`): libgit2's remote lookup would rewrite it by
        // any `url.<x>.insteadOf` line, a sent folder's too, and the built-in pushes, with a token, to
        // the address Share shows and nowhere else (#54, security review of item 3)
        open(repo)?.config().and_then(|c| c.get_string("remote.origin.url")).map_err(words)
    }

    fn set_remote(&self, repo: &Path, url: &str) -> Result<(), String> {
        let r = open(repo)?;
        if r.find_remote("origin").is_ok() {
            r.remote_set_url("origin", url).map_err(words)?;
        } else {
            r.remote("origin", url).map_err(words)?;
        }
        // a push address of its own would send the git program's Push elsewhere: the new address is
        // where Push goes
        let mut cfg = r.config().and_then(|c| c.open_level(git2::ConfigLevel::Local)).map_err(words)?;
        match cfg.remove_multivar("remote.origin.pushurl", ".*") {
            Err(e) if e.code() != ErrorCode::NotFound => Err(words(e)),
            _ => Ok(()),
        }
    }

    fn set_upstream(&self, repo: &Path, branch: &str) -> Result<(), String> {
        let r = open(repo)?;
        let mut cfg = r.config().and_then(|c| c.open_level(git2::ConfigLevel::Local)).map_err(words)?;
        cfg.set_str(&format!("branch.{}.remote", branch), "origin").map_err(words)?;
        cfg.set_str(&format!("branch.{}.merge", branch), &format!("refs/heads/{}", branch)).map_err(words)
    }

    fn verify(&self, repo: &Path, rev: &str, _how: How) -> Option<bool> {
        let r = open(repo).ok()?;
        let ok = object(&r, rev).is_ok();
        Some(ok)
    }

    fn resolve(&self, repo: &Path, rev: &str, _how: How) -> Result<String, String> {
        let r = open(repo)?;
        commit_of(&r, rev).map(|c| c.id().to_string()).map_err(words)
    }

    fn tip(&self, repo: &Path, refname: &str) -> Result<Option<String>, String> {
        let r = open(repo)?;
        let found = match r.find_reference(refname) {
            Ok(x) => x.peel_to_commit().map(|c| Some(c.id().to_string())),
            Err(e) if matches!(e.code(), ErrorCode::NotFound | ErrorCode::InvalidSpec) => Ok(None),
            Err(e) => Err(e),
        };
        found.map_err(words)
    }

    fn short(&self, repo: &Path, id: &str, _how: How) -> Result<String, String> {
        let r = open(repo)?;
        let obj = object(&r, id).map_err(words)?;
        short_of(&r, obj.id())
    }

    fn log(&self, repo: &Path, ask: &LogAsk, _how: How) -> Result<Vec<Entry>, String> {
        let r = open(repo)?;
        let w = work(&r)?;
        let here = here_from_top(&w, repo);
        let scope: Vec<String> = ask.scope.map(|s| vec![from_top(&w, &w, &s.to_string_lossy()).unwrap_or_default()]).unwrap_or_default();
        let rev = if ask.rev.is_empty() { "HEAD" } else { ask.rev };
        let steps = match walk(&r, rev, ask.first_parent) {
            Ok(s) => s,
            // a branch with no commit yet has no log
            Err(e) if rev == "HEAD" && matches!(e.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => return Ok(Vec::new()),
            Err(e) => return Err(words(e)),
        };
        let now = now_secs();
        let cut = ask.since_days.map(|d| now - i64::from(d) * 86_400);
        let mut out = Vec::new();
        for id in steps {
            if ask.limit.is_some_and(|n| out.len() >= n) {
                break;
            }
            let c = r.find_commit(id.map_err(words)?).map_err(words)?;
            if cut.is_some_and(|cut| c.time().seconds() < cut) {
                continue;
            }
            let merge = c.parent_count() > 1;
            if ask.no_merges && merge {
                continue;
            }
            if !scope.is_empty() && !touches(&r, &c, &scope, ask.first_parent)? {
                continue;
            }
            let mut files = Vec::new();
            if ask.names && (!merge || ask.merge_files) {
                let mut specs = scope.clone();
                if ask.relative && !here.is_empty() {
                    specs = vec![here.clone()];
                }
                for (_, p) in delta_paths(&r, parent_tree(&c).as_ref(), c.tree().ok().as_ref(), &specs)? {
                    if ask.relative && !here.is_empty() {
                        if let Some(rest) = p.strip_prefix(&format!("{}/", here)) {
                            files.push(rest.to_string());
                        }
                    } else {
                        files.push(p);
                    }
                }
            }
            let a = c.author();
            let msg = String::from_utf8_lossy(c.message_bytes()).to_string();
            let (subject, body) = split_message(&msg);
            out.push(Entry {
                id: c.id().to_string(),
                short: short_of(&r, c.id())?,
                author: String::from_utf8_lossy(a.name_bytes()).to_string(),
                email: String::from_utf8_lossy(a.email_bytes()).to_string(),
                committer: String::from_utf8_lossy(c.committer().name_bytes()).to_string(),
                at: iso(a.when()),
                ago: ago(a.when().seconds(), now),
                committed_ago: ago(c.committer().when().seconds(), now),
                time: c.time().seconds(),
                parents: c.parent_ids().map(|p| p.to_string()).collect(),
                subject,
                body,
                files,
            });
        }
        Ok(out)
    }

    fn changed(&self, repo: &Path, from: &str, to: &str, spec: &str, relative: bool, _how: How) -> Result<Vec<(char, String)>, String> {
        let r = open(repo)?;
        let w = work(&r)?;
        let here = here_from_top(&w, repo);
        let spec = spec_from_top(&w, &canon(repo), spec);
        let a = tree_at(&r, from).map_err(words)?;
        let b = tree_at(&r, to).map_err(words)?;
        let list = delta_paths(&r, a.as_ref(), b.as_ref(), &[spec])?;
        Ok(if relative && !here.is_empty() { list.into_iter().filter_map(|(s, p)| p.strip_prefix(&format!("{}/", here)).map(|x| (s, x.to_string()))).collect() } else { list })
    }

    fn numstat(&self, here: &Path, from: &str, to: &str, paths: &[String]) -> HashMap<String, (Option<u64>, Option<u64>)> {
        let mut out = HashMap::new();
        let Ok(r) = open(here) else { return out };
        let Ok(w) = work(&r) else { return out };
        let h = here_from_top(&w, here);
        let (Ok(a), Ok(b)) = (tree_at(&r, from), tree_at(&r, to)) else { return out };
        let mut opts = DiffOptions::new();
        opts.disable_pathspec_match(true);
        for p in paths {
            opts.pathspec(spec_from_top(&w, &canon(here), p));
        }
        let Ok(diff) = r.diff_tree_to_tree(a.as_ref(), b.as_ref(), Some(&mut opts)) else { return out };
        for i in 0..diff.deltas().len() {
            let Some(d) = diff.get_delta(i) else { continue };
            let p = d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let rel = if h.is_empty() { p } else { p.strip_prefix(&format!("{}/", h)).unwrap_or(&p).to_string() };
            let counts = match git2::Patch::from_diff(&diff, i) {
                Ok(Some(patch)) if !d.flags().is_binary() => patch.line_stats().map(|(_, add, del)| (Some(add as u64), Some(del as u64))).unwrap_or((None, None)),
                _ => (None, None),
            };
            out.insert(rel, counts);
        }
        out
    }

    fn diff(&self, here: &Path, ask: &DiffAsk, _how: How) -> Result<String, String> {
        let r = open(here)?;
        let w = work(&r)?;
        let here_c = canon(here);
        let to = commit_of(&r, ask.to).map_err(words)?;
        let to_tree = to.tree().map_err(words)?;
        let from_tree = match ask.from {
            Some(f) => tree_at(&r, f).map_err(words)?,
            None => parent_tree(&to),
        };
        // a submodule shows as its commit ("Subproject commit …"), as `--submodule=short` does
        let mut opts = DiffOptions::new();
        opts.disable_pathspec_match(true);
        for s in ask.spec {
            let s = spec_from_top(&w, &here_c, s);
            if !s.is_empty() {
                opts.pathspec(s);
            }
        }
        let diff = r.diff_tree_to_tree(from_tree.as_ref(), Some(&to_tree), Some(&mut opts)).map_err(words)?;
        let strip = match ask.relative {
            Some("") => here_from_top(&w, here),
            Some(p) => p.trim_end_matches('/').to_string(),
            None => String::new(),
        };
        let mut text = String::new();
        diff.print(git2::DiffFormat::Patch, |_, _, line| {
            let content = String::from_utf8_lossy(line.content());
            match line.origin() {
                '+' | '-' | ' ' => {
                    text.push(line.origin());
                    text.push_str(&content);
                }
                'F' if !strip.is_empty() => text.push_str(&content.replace(&format!("a/{}/", strip), "a/").replace(&format!("b/{}/", strip), "b/")),
                _ => text.push_str(&content),
            }
            true
        })
        .map_err(words)?;
        Ok(text)
    }

    fn blob(&self, repo: &Path, rev: &str, path: &str, _how: How) -> Result<Option<Vec<u8>>, String> {
        Ok(self.blobs(repo, rev, &[path.to_string()])?.pop().flatten())
    }

    fn tracked(&self, repo: &Path, way: &[String]) -> Result<bool, String> {
        let r = open(repo)?;
        // any stage: a file two sides of a merge changed has no stage 0. (An index has no folders.)
        let index = r.index().map_err(words)?;
        if way.iter().any(|p| (0..=3).any(|stage| index.get_path(Path::new(p), stage).is_some())) {
            return Ok(true);
        }
        // down HEAD's tree a folder at a time: `get_path` says the same of no such path and of a folder it
        // can't read. The first part that is no folder ends it
        let Some(mut tree) = tree_if_any(&r, "HEAD")? else { return Ok(false) };
        let Some(file) = way.iter().max_by_key(|p| p.len()) else { return Ok(false) };
        for (end, _) in file.match_indices('/').chain([(file.len(), "")]) {
            let (at, name) = (&file[..end], file[..end].rsplit('/').next().unwrap_or(""));
            let next = match tree.get_name(name) {
                None => return Ok(false),
                Some(e) if e.kind() == Some(git2::ObjectType::Tree) => r.find_tree(e.id()).map_err(words)?,
                Some(_) => return Ok(way.iter().any(|p| p == at)),
            };
            tree = next;
        }
        Ok(false)
    }

    fn has_text(&self, repo: &Path, bytes: &[u8]) -> Result<bool, String> {
        let r = open(repo)?;
        let odb = r.odb().map_err(words)?;
        for b in super::as_git_has_it(bytes) {
            match odb.read_header(git2::Oid::hash_object(git2::ObjectType::Blob, &b).map_err(words)?) {
                Ok(_) => return Ok(true),
                Err(e) if e.code() == ErrorCode::NotFound => {}
                Err(e) => return Err(words(e)),
            }
        }
        Ok(false)
    }

    fn blobs(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
        let r = open(repo)?;
        let tree = tree_if_any(&r, rev)?;
        // no such path is `None`; a path that is there and can't be read is an error
        let held = |p: &String| -> Result<Option<Vec<u8>>, String> {
            let Some(t) = &tree else { return Ok(None) };
            match t.get_path(Path::new(p)) {
                Ok(e) if e.kind() == Some(git2::ObjectType::Blob) => e.to_object(&r).map(|o| o.into_blob().ok().map(|b| b.content().to_vec())).map_err(words),
                Ok(_) => Ok(None),
                Err(e) if e.code() == ErrorCode::NotFound => Ok(None),
                Err(e) => Err(words(e)),
            }
        };
        paths.iter().map(held).collect()
    }

    fn merge3(&self, ours: &str, base: &str, theirs: &str) -> Option<String> {
        let (o, b, t) = (ours.as_bytes(), base.as_bytes(), theirs.as_bytes());
        let mut oi = git2::MergeFileInput::new();
        oi.content(o);
        let mut bi = git2::MergeFileInput::new();
        bi.content(b);
        let mut ti = git2::MergeFileInput::new();
        ti.content(t);
        // `git2::merge_file` doesn't start libgit2 the way its other calls do, and a thread that
        // only merged then fails as it ends: `Config::new` starts it (once per process)
        let _ = git2::Config::new();
        // as `git merge-file`: conflicts simplified alphanumerically
        let mut opts = git2::MergeFileOptions::new();
        opts.simplify_alnum(true);
        let res = git2::merge_file(&bi, &oi, &ti, Some(&mut opts)).ok()?;
        res.is_automergeable().then(|| String::from_utf8_lossy(res.content()).to_string())
    }

    fn carried(&self, root: &Path) -> Carried {
        let mut c = Carried::default();
        let Ok(r) = open(root) else { return c };
        let Ok(w) = work(&r) else { return c };
        let at = here_from_top(&w, root);
        let prefix = if at.is_empty() { "private/".to_string() } else { format!("{}/private/", at) };
        let strip = |p: &str| p.strip_prefix(&if at.is_empty() { String::new() } else { format!("{}/", at) }).unwrap_or(p).to_string();
        if let Ok(index) = r.index() {
            for e in index.iter() {
                let p = String::from_utf8_lossy(&e.path).to_string();
                if p.starts_with(&prefix) {
                    c.tracked.push(strip(&p));
                }
            }
        }
        if let Ok(list) = changed_paths(&r, &[prefix.trim_end_matches('/').to_string()]) {
            for (p, st) in list {
                if st.contains(Status::WT_NEW) && !st.intersects(Status::INDEX_NEW | Status::INDEX_MODIFIED) {
                    c.untracked.push(strip(&p));
                }
            }
        }
        for list in [&mut c.tracked, &mut c.untracked] {
            list.sort();
            list.dedup();
        }
        c
    }

    fn commit_tree(&self, repo: &Path, base: &str, parents: &[&str], files: &[(String, Option<String>)], author: &Ident, committer: Option<&Ident>, message: &str) -> Result<String, String> {
        let r = open(repo)?;
        let base_tree = tree_at(&r, base).map_err(words)?;
        // a file a git filter is meant to change, by the folder's attributes or the base's: refused
        // before any of the texts is written into the repository (0.4.6 lane F)
        let written: Vec<String> = files.iter().filter(|(_, t)| t.is_some()).map(|(p, _)| p.clone()).collect();
        refuse_filtered(&r, base_tree.as_ref(), &written, super::NOT_SAVED)?;
        let mut idx = Index::new().map_err(words)?;
        if let Some(t) = &base_tree {
            idx.read_tree(t).map_err(words)?;
        }
        for (path, text) in files {
            match text {
                Some(t) => {
                    let id = r.blob(t.as_bytes()).map_err(words)?;
                    let e = IndexEntry { ctime: IndexTime::new(0, 0), mtime: IndexTime::new(0, 0), dev: 0, ino: 0, mode: 0o100644, uid: 0, gid: 0, file_size: t.len() as u32, id, flags: path.len().min(0xfff) as u16, flags_extended: 0, path: path.as_bytes().to_vec() };
                    idx.add(&e).map_err(words)?;
                }
                None => {
                    let _ = idx.remove_path(Path::new(path));
                }
            }
        }
        let tree = r.find_tree(idx.write_tree_to(&r).map_err(words)?).map_err(words)?;
        let mut ps = Vec::new();
        for p in parents {
            ps.push(commit_of(&r, p).map_err(words)?);
        }
        let ps_ref: Vec<&Commit> = ps.iter().collect();
        let committer = match committer {
            Some(c) => sig(c)?,
            None => own_identity(&r),
        };
        // `commit-tree -m` ends the message with a newline
        let msg = if message.ends_with('\n') { message.to_string() } else { format!("{}\n", message) };
        r.commit(None, &sig(author)?, &committer, &msg, &tree, &ps_ref).map(|id| id.to_string()).map_err(words)
    }

    fn tree_of(&self, repo: &Path, commit: &str) -> Result<String, String> {
        let r = open(repo)?;
        commit_of(&r, commit).map(|c| c.tree_id().to_string()).map_err(words)
    }

    fn update_ref(&self, repo: &Path, refname: &str, new: &str, old: Option<&str>, message: &str) -> Result<(), String> {
        let r = open(repo)?;
        let name = if refname == "HEAD" { r.find_reference("HEAD").ok().and_then(|h| h.symbolic_target().ok().flatten().map(String::from)).unwrap_or_else(|| "HEAD".into()) } else { refname.to_string() };
        let new_id = Oid::from_str(new).map_err(words)?;
        let lock_words = |what: &str| format!("cannot lock ref '{}': {}", name, what);
        match old {
            None => r.reference(&name, new_id, false, message).map(|_| ()).map_err(|e| if e.code() == ErrorCode::Exists { lock_words("reference already exists") } else { words(e) }),
            Some(old) => {
                let old_id = Oid::from_str(old).map_err(words)?;
                let now = r.find_reference(&name).ok().and_then(|x| x.target());
                if now != Some(old_id) {
                    return Err(lock_words(&format!("is at {} but expected {}", now.map(|i| i.to_string()).unwrap_or_else(|| "nothing".into()), old)));
                }
                r.reference_matching(&name, new_id, true, old_id, message).map(|_| ()).map_err(|e| if e.code() == ErrorCode::Modified { lock_words(&format!("is not at {} any more but expected it", old)) } else { words(e) })
            }
        }
    }

    fn delete_ref(&self, repo: &Path, refname: &str, old: &str) -> Result<(), String> {
        let r = open(repo)?;
        let mut x = r.find_reference(refname).map_err(words)?;
        let now = x.target().map(|i| i.to_string()).unwrap_or_default();
        if now != old {
            return Err(format!("cannot lock ref '{}': is at {} but expected {}", refname, now, old));
        }
        x.delete().map_err(words)
    }

    fn refs(&self, repo: &Path, patterns: &[String]) -> Result<Vec<RefRow>, String> {
        let r = open(repo)?;
        let mut out = Vec::new();
        for x in r.references().map_err(words)?.flatten() {
            let Some(name) = x.name().ok().map(String::from) else { continue };
            if !patterns.iter().any(|p| name == *p || name.starts_with(&format!("{}/", p))) {
                continue;
            }
            let Ok(c) = x.peel_to_commit() else { continue };
            let a = c.author();
            let msg = String::from_utf8_lossy(c.message_bytes()).to_string();
            out.push(RefRow { name, id: c.id().to_string(), author: String::from_utf8_lossy(a.name_bytes()).to_string(), at: iso(a.when()), subject: split_message(&msg).0 });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn merge_base(&self, repo: &Path, a: &str, b: &str) -> Result<String, String> {
        let r = open(repo)?;
        let (a, b) = (commit_of(&r, a).map_err(words)?.id(), commit_of(&r, b).map_err(words)?.id());
        r.merge_base(a, b).map(|id| id.to_string()).map_err(words)
    }

    fn reset_paths(&self, repo: &Path, paths: &[String]) {
        let Ok(r) = open(repo) else { return };
        let Ok(head) = r.head().and_then(|h| h.peel(git2::ObjectType::Commit)) else { return };
        let _ = r.reset_default(Some(&head), paths.iter().map(|p| p.as_str()));
    }

    fn push(&self, repo: &Path, url: &str, host: &str, token: Option<&str>) -> Result<(), String> {
        let url = &far(repo, url);
        let r = open(repo)?;
        let branch = current_branch(&r)?;
        let head = r.head().and_then(|h| h.peel_to_commit()).map_err(words)?.id();
        reachable(repo, url, Some(&branch), token.is_some())?;
        // to the address Share shows and nowhere else: the folder's `pushurl` and `pushInsteadOf`
        // lines (#54, security review 5) are not read
        let plain = no_settings(repo)?;
        // one call, through the built-in's own transport: the token for the shown address only,
        // one time limit for the whole push (lane L); the remote, and the token, go before it ends
        let _call = super::wire::Within::new(url, token)?;
        let mut remote = plain.remote_anonymous(&super::wire::address(url)).map_err(words)?;
        let rejected = std::cell::RefCell::new(None::<String>);
        let mut cb = git2::RemoteCallbacks::new();
        cb.push_update_reference(|_, status| {
            if let Some(s) = status {
                *rejected.borrow_mut() = Some(s.to_string());
            }
            Ok(())
        });
        let mut opts = git2::PushOptions::new();
        opts.remote_callbacks(cb);
        let spec = format!("refs/heads/{0}:refs/heads/{0}", branch);
        remote.push(&[spec.as_str()], Some(&mut opts)).map_err(|e| net_words(&e, host, token.is_some()))?;
        let why = rejected.borrow_mut().take();
        if let Some(why) = why {
            return Err(net_said(&why, host, token.is_some()));
        }
        // what `git push -u` records: the remote-tracking branch, then the branch's upstream
        r.reference(&format!("refs/remotes/origin/{}", branch), head, true, "update by push").map_err(words)?;
        self.set_upstream(repo, &branch)
    }

    fn fetch(&self, repo: &Path, url: &str, host: &str, branch: &str, token: Option<&str>) -> Result<(), String> {
        let url = &far(repo, url);
        reachable(repo, url, None, token.is_some())?;
        let plain = no_settings(repo)?;
        let _call = super::wire::Within::new(url, token)?;
        let mut remote = plain.remote_anonymous(&super::wire::address(url)).map_err(words)?;
        let spec = format!("+refs/heads/{0}:refs/remotes/origin/{0}", branch);
        remote.fetch(&[spec.as_str()], Some(&mut git2::FetchOptions::new()), Some("lorefile: fetch")).map_err(|e| net_words(&e, host, token.is_some()))?;
        // `.git/FETCH_HEAD` names where it came from as libgit2 was told it (`lorefile-https://…`,
        // the transport's own scheme, and with no user name, which libgit2 leaves out): each line
        // names the address as the person wrote it instead, with no user name or password, for a
        // git tool that shows it (the engineer review of lane L, N1; the re-check, item 2)
        let fetch_head = plain.path().join("FETCH_HEAD");
        if let Ok(text) = std::fs::read_to_string(&fetch_head) {
            if text.contains(" of lorefile-") {
                let shown = crate::edit::without_sign_in(url);
                let fixed: String = text
                    .lines()
                    .map(|l| match l.find(" of lorefile-") {
                        Some(i) => format!("{} of {}\n", &l[..i], shown),
                        None => format!("{}\n", l),
                    })
                    .collect();
                let _ = std::fs::write(&fetch_head, fixed);
            }
        }
        Ok(())
    }

    // Push's look (#60): lane P's questions, answered in this process. The remote is asked as
    // `push` sends: the shown address only, the token for that host only, one 90 s limit for the
    // whole question (lane L).

    fn push_urls(&self, _repo: &Path, url: &str, _how: How) -> Vec<String> {
        vec![url.to_string()]
    }

    fn push_ready(&self, repo: &Path, url: &str, token: Option<&str>) -> Result<(), String> {
        let url = &far(repo, url);
        let r = open(repo)?;
        let branch = current_branch(&r)?;
        reachable(repo, url, Some(&branch), token.is_some())
    }

    fn remote_refs(&self, repo: &Path, url: &str, host: &str, token: Option<&str>) -> Result<Vec<(String, String)>, String> {
        let url = &far(repo, url);
        reachable(repo, url, None, token.is_some())?;
        let plain = no_settings(repo)?;
        let _call = super::wire::Within::new(url, token)?;
        let mut remote = plain.remote_anonymous(&super::wire::address(url)).map_err(words)?;
        let conn = remote.connect_auth(git2::Direction::Fetch, None, None).map_err(|e| net_words(&e, host, token.is_some()))?;
        let heads = conn.list().map_err(|e| net_words(&e, host, token.is_some()))?;
        // an empty repository's one line names no commit (`capabilities^{}`)
        Ok(heads.iter().filter(|h| !h.oid().is_zero()).map(|h| (h.oid().to_string(), h.name().to_string())).collect())
    }

    fn commits_held(&self, repo: &Path, ids: &[String], until: std::time::Instant) -> Result<HashMap<String, String>, super::Unanswered> {
        super::past(until)?;
        let r = open(repo).map_err(super::Unanswered::Failed)?;
        let mut held = HashMap::new();
        for id in ids {
            let Ok(oid) = Oid::from_str(id) else { continue };
            if let Ok(c) = r.find_object(oid, None).and_then(|o| o.peel_to_commit()) {
                held.insert(id.clone(), c.id().to_string());
            }
        }
        Ok(held)
    }

    fn tree_blobs(&self, repo: &Path, rev: &str, until: std::time::Instant) -> Result<Vec<(String, String)>, super::Unanswered> {
        super::past(until)?;
        let failed = |e: git2::Error| super::Unanswered::Failed(words(e));
        let r = open(repo).map_err(super::Unanswered::Failed)?;
        let tree = r.revparse_single(rev).and_then(|o| o.peel_to_tree()).map_err(failed)?;
        let mut out = Vec::new();
        // in the tree's own order, as `ls-tree -r` lists it; links and submodules left out
        tree.walk(git2::TreeWalkMode::PreOrder, |dir, e| {
            if e.kind() == Some(git2::ObjectType::Blob) && e.filemode() != 0o120000 {
                out.push((e.id().to_string(), format!("{}{}", dir, String::from_utf8_lossy(e.name_bytes()))));
            }
            git2::TreeWalkResult::Ok
        })
        .map_err(failed)?;
        Ok(out)
    }

    fn walk_minus(&self, repo: &Path, tip: &str, not: &[String], until: std::time::Instant) -> Result<Vec<String>, super::Unanswered> {
        super::past(until)?;
        let failed = |e: git2::Error| super::Unanswered::Failed(words(e));
        let r = open(repo).map_err(super::Unanswered::Failed)?;
        let mut walk = r.revwalk().map_err(failed)?;
        walk.push(commit_of(&r, tip).map_err(failed)?.id()).map_err(failed)?;
        for n in not {
            walk.hide(Oid::from_str(n).map_err(failed)?).map_err(failed)?;
        }
        walk.map(|c| c.map(|c| c.to_string()).map_err(failed)).collect()
    }

    fn added_blobs(&self, repo: &Path, commits: &[String], scopes: &[String], until: std::time::Instant) -> Result<Vec<(String, String)>, super::Unanswered> {
        super::past(until)?;
        let failed = |e: git2::Error| super::Unanswered::Failed(words(e));
        let r = open(repo).map_err(super::Unanswered::Failed)?;
        let whole = scopes.iter().any(|s| s == "." || s.is_empty());
        let mut out = Vec::new();
        for c in commits {
            let commit = r.find_commit(Oid::from_str(c).map_err(failed)?).map_err(failed)?;
            // the first commit against nothing; a merge against each of its parents, in order, the
            // union, as `git log -m --raw` lists it: what a merge resolution itself added is listed
            // too (lane L, S3)
            let befores: Vec<Option<Tree>> = if commit.parent_count() == 0 { vec![None] } else { commit.parents().map(|p| p.tree().map(Some)).collect::<Result<_, _>>().map_err(failed)? };
            let after = commit.tree().map_err(failed)?;
            for before in &befores {
                let mut opts = DiffOptions::new();
                // the scopes as folders, never as patterns (`--literal-pathspecs`); a type change is
                // one entry, as git shows it
                opts.disable_pathspec_match(true).include_typechange(true);
                if !whole {
                    for s in scopes {
                        opts.pathspec(s);
                    }
                }
                let diff = r.diff_tree_to_tree(before.as_ref(), Some(&after), Some(&mut opts)).map_err(failed)?;
                for d in diff.deltas() {
                    let new = d.new_file();
                    if d.status() == Delta::Deleted || new.id().is_zero() || matches!(new.mode(), git2::FileMode::Link | git2::FileMode::Commit) {
                        continue;
                    }
                    let Some(path) = new.path_bytes() else { continue };
                    out.push((new.id().to_string(), String::from_utf8_lossy(path).to_string()));
                }
            }
        }
        Ok(out)
    }

    fn blob_texts(&self, repo: &Path, ids: &[String], until: std::time::Instant) -> Result<HashMap<String, String>, super::Unanswered> {
        super::past(until)?;
        let r = open(repo).map_err(super::Unanswered::Failed)?;
        let mut texts = HashMap::new();
        for id in ids {
            let blob = Oid::from_str(id).and_then(|o| r.find_blob(o)).map_err(|_| super::Unanswered::Failed(format!("git could not read {}", id)))?;
            texts.insert(id.clone(), String::from_utf8_lossy(blob.content()).to_string());
        }
        Ok(texts)
    }

    fn merge_base_any(&self, repo: &Path, a: &str, others: &[String], until: std::time::Instant) -> Option<String> {
        super::past(until).ok()?;
        let r = open(repo).ok()?;
        let mut all = vec![commit_of(&r, a).ok()?.id()];
        for o in others {
            all.push(Oid::from_str(o).ok()?);
        }
        r.merge_base_many(&all).ok().map(|b| b.to_string())
    }

    fn is_ancestor(&self, repo: &Path, a: &str, b: &str) -> Result<bool, String> {
        let r = open(repo)?;
        let (a, b) = (commit_of(&r, a).map_err(words)?.id(), commit_of(&r, b).map_err(words)?.id());
        Ok(a == b || r.graph_descendant_of(b, a).map_err(words)?)
    }

    fn pull(&self, repo: &Path, url: &str, host: &str, branch: &str, token: Option<&str>) -> Result<(), String> {
        self.fetch(repo, url, host, branch, token)?;
        let r = open(repo)?;
        let tracking = format!("refs/remotes/origin/{}", branch);
        let Ok(theirs) = r.find_reference(&tracking).and_then(|x| x.peel_to_commit()) else {
            return Err("The shared copy is still empty: Push first.".into());
        };
        let head = r.head().and_then(|h| h.peel_to_commit()).map_err(words)?;
        let (t, h) = (theirs.id().to_string(), head.id().to_string());
        if self.is_ancestor(repo, &t, &h)? {
            return Ok(());
        }
        if !self.is_ancestor(repo, &h, &t)? {
            // the one step only a git program does: say so to a person who has none
            return Err(if super::shell::git_present() == Some(true) {
                "This space and the shared copy have both changed, so Pull cannot line them up by itself. Press Sync (or run lorefile sync): it makes your accepted changes again on top of the shared copy's and asks you only where both changed the same thing. Or merge them in a terminal (git pull), then come back."
            } else {
                "This space and the shared copy have both changed, so Pull cannot line them up by itself. Press Sync (or run lorefile sync): it makes your accepted changes again on top of the shared copy's and asks you only where both changed the same thing. Or line them up with git, which needs a git program, which this computer doesn't have (or a tool such as GitHub Desktop): merge them there, then come back."
            }
            .into());
        }
        // nothing in `.lorefile` or `.git`, no link and no submodule, before any file changes
        super::brought(self, repo, &h, &t).map_err(super::not_pulled)?;
        // a file a git filter is meant to change, by this folder's attributes or the shared copy's:
        // libgit2 would write it as the history holds it (still encrypted, or an LFS pointer), so the
        // Pull stops before any file changes (0.4.6 lane F)
        let theirs_tree = theirs.tree().map_err(words)?;
        let diff = r.diff_tree_to_tree(head.tree().ok().as_ref(), Some(&theirs_tree), None).map_err(words)?;
        let brought: Vec<String> = diff.deltas().filter(|d| d.status() != Delta::Deleted).filter_map(|d| d.new_file().path().map(|p| p.to_string_lossy().replace('\\', "/"))).collect();
        // the person's own `git pull` runs the filter. Lorefile's Pull through the git program runs
        // none the folder's own settings name (`pull_runs_no_filter_a_sent_folder_names`), where
        // git-crypt keeps its filter
        if let Some((path, filter)) = first_filtered(&r, Some(&theirs_tree), &brought)? {
            return Err(super::filtered_words(&path, &filter, super::CANT_RUN, ("nothing was pulled into this folder", "Pull with a git program instead (git pull in a terminal)")));
        }
        // a fast-forward: the files first, never over a file changed here or one the history
        // ignores (a person's own rows in data/), then the branch, only if it has not moved
        let mut co = git2::build::CheckoutBuilder::new();
        co.safe().overwrite_ignored(false);
        r.checkout_tree(theirs.as_object(), Some(&mut co)).map_err(|e| if e.code() == ErrorCode::Conflict || e.message().contains("conflict") { "Some files here have changes that are not in history yet; commit them first, then pull.".to_string() } else { words(e) })?;
        let name = format!("refs/heads/{}", branch);
        r.reference_matching(&name, theirs.id(), true, head.id(), "lorefile: pull, fast-forward").map(|_| ()).map_err(words)
    }
}

/// The branch the folder has checked out.
fn current_branch(r: &Repository) -> Result<String, String> {
    let head = r.head().map_err(words)?;
    if !head.is_branch() {
        return Err("the folder is on no branch, so there is nothing to push".into());
    }
    head.shorthand().map(String::from).map_err(|_| "the branch name is not UTF-8".to_string())
}

/// The repository opened again with no git settings at all (#54, security review 5): a remote made
/// on it from an address goes to exactly that address. Neither the folder's own settings (which
/// arrive with a sent folder) nor the computer's are read, so no `pushurl`, `insteadOf` or
/// `pushInsteadOf` line can send a Push or Pull, or its token, to a host Share never showed, and no
/// `http.*` line applies.
fn no_settings(repo: &Path) -> Result<Repository, String> {
    let r = open(repo)?;
    r.set_config(&git2::Config::new().map_err(words)?).map_err(words)?;
    Ok(r)
}

/// `host:port` of an address (the scheme's port when none is written), lower case; `None` for a
/// folder. What a token is offered to is compared by this.
pub(super) fn authority(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let at = rest.split(['/', '?', '#']).next().unwrap_or("");
    let at = at.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    let (host, port) = match at.rfind(':') {
        Some(i) if !at[i..].contains(']') => (at[..i].to_string(), at[i + 1..].to_string()),
        _ => (at.clone(), String::new()),
    };
    let port = if port.is_empty() {
        match scheme.to_ascii_lowercase().as_str() {
            "https" => "443".to_string(),
            "http" => "80".to_string(),
            _ => String::new(),
        }
    } else {
        port
    };
    Some(format!("{}:{}", host, port))
}

/// Whether a token for `shown` may answer a sign-in asked at `asking` with the user name `user` read
/// there, beyond the same host and port: no user name the shown address doesn't carry, and no `?`,
/// `#` or backslash before the path. libgit2's own http put a user name it decoded back into the
/// address raw, so a redirect to `https://a.example%2F@b.example/` asked as
/// `https://a.example/@b.example/`, whose host reads as `a.example` here and was `b.example` to
/// libgit2 (security review of item 3). The built-in's own transport (`wire`, lane L) asks it before
/// each sign-in, with the address it sends to, besides reading the host as its HTTP client does.
pub(super) fn offer_to(asking: &str, user: Option<&str>, shown: &str) -> bool {
    let raw = |u: &str| u.split_once("://").map(|(_, r)| r.split('/').next().unwrap_or("").to_string()).unwrap_or_default();
    let (here, there) = (raw(asking), raw(shown));
    if here.contains(['?', '#', '\\']) {
        return false;
    }
    let shown_user = there.rsplit_once('@').map(|(u, _)| u);
    match user {
        None => true,
        Some(u) => shown_user == Some(u),
    }
}

/// What the built-in's transport (`wire`) says when a redirect would have taken the token elsewhere.
pub(super) const REDIRECTED: &str = "sent on to another host: ";

/// The 0.4.3 refusals, for the built-in transport: an address that is a command (`ext::` and every
/// other `<helper>::`), an ssh address (the built-in has no ssh, and runs no ssh program), and a
/// folder address inside the space or holding a partial clone. A folder address is reached in this
/// process: no `git-upload-pack` or `git-receive-pack` starts, and no hook of the far repository runs.
/// A folder address as the git program reads it under `git -C <repo>`: a relative one
/// (`../shared.git`) from the repository's top, never from this process's folder (#54, the second
/// review's item 4). Every other address (with a scheme, `host:path`, absolute) is as written.
fn far(repo: &Path, url: &str) -> String {
    let scp = url.split_once(':').is_some_and(|(before, _)| before.len() > 1 && !before.contains('/'));
    if url.is_empty() || url.contains("://") || url.contains("::") || scp || Path::new(url).is_absolute() {
        return url.to_string();
    }
    let joined = repo.join(url);
    std::fs::canonicalize(&joined).unwrap_or(joined).to_string_lossy().to_string()
}

fn reachable(repo: &Path, url: &str, pushing: Option<&str>, token: bool) -> Result<(), String> {
    let lower = url.to_ascii_lowercase();
    let scheme = lower.split_once("://").map(|(s, _)| s);
    if let Some((helper, _)) = url.split_once("::") {
        if !helper.contains('/') && scheme.is_none() {
            return Err("This space's own git settings give an address that is a command (ext::), and Lorefile doesn't run a command a folder's settings name. Check the address under Share.".into());
        }
    }
    let ssh = matches!(scheme, Some("ssh" | "git+ssh" | "ssh+git")) || (scheme.is_none() && !super::shell::runs_here(url));
    if ssh {
        return Err("Push and Pull over ssh need a git program on this computer, and a token can't sign in to an ssh address: use the https address with a token, or install git.".into());
    }
    // libgit2's own git:// has no time limit on a whole call nor a cap on the list of refs, and the
    // built-in's transport (`wire`) takes https and http only (lane L)
    if matches!(scheme, Some("git")) {
        return Err("A git:// address has no encryption and no sign-in, and the built-in git doesn't use one: use the https address, or install git.".into());
    }
    if token && matches!(scheme, Some("http")) && !is_loopback(url) {
        return Err("That address is plain http, which would send the token unencrypted: use the https address.".into());
    }
    if !super::shell::runs_here(url) {
        return Ok(());
    }
    let at = super::shell::far_path(repo, url);
    if at.starts_with(canon_or(repo)) {
        return Err(format!("the address under Share ({}) is a folder inside this space's own folder. Lorefile doesn't push to or pull from a repository inside the space, since a folder someone sent can carry one with settings of its own: point Share at a repository outside this folder", url));
    }
    let Ok(far) = Repository::open_bare(&at).or_else(|_| Repository::open(&at)) else { return Ok(()) };
    if let Ok(cfg) = git2::Config::open(&far.path().join("config")) {
        if let Ok(mut entries) = cfg.entries(None) {
            while let Some(Ok(e)) = entries.next() {
                let key = e.name().unwrap_or("").to_ascii_lowercase();
                let value = e.value().unwrap_or("").trim().to_ascii_lowercase();
                let partial = key == "extensions.partialclone" && !value.is_empty() || key.starts_with("remote.") && (key.ends_with(".partialclonefilter") || key.ends_with(".promisor") && !matches!(value.as_str(), "false" | "no" | "off" | "0"));
                if partial {
                    return Err(format!("the repository at that address says it is a partial clone (`{}`), and git fetches what such a copy lacks through programs its settings name, so Lorefile doesn't push or pull there; use git in a terminal", key));
                }
            }
        }
    }
    // as `receive.denyCurrentBranch=refuse`: never move the branch another folder has checked out
    if let Some(branch) = pushing {
        let checked_out = far.find_reference("HEAD").ok().and_then(|h| h.symbolic_target().ok().flatten().map(String::from));
        if !far.is_bare() && checked_out.as_deref() == Some(format!("refs/heads/{}", branch).as_str()) {
            return Err(format!("The repository at that address has {} checked out in its own folder, and a push would leave those files behind its history. Point Share at a bare repository (git init --bare).", branch));
        }
    }
    Ok(())
}

fn is_loopback(url: &str) -> bool {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or("").rsplit('@').next().unwrap_or("");
    let host = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// libgit2's network error in words, as `in_words` says git's.
fn net_words(e: &git2::Error, host: &str, had_token: bool) -> String {
    net_said(e.message(), host, had_token)
}

fn net_said(said: &str, host: &str, had_token: bool) -> String {
    let m = said.to_ascii_lowercase();
    let has = |n: &[&str]| n.iter().any(|x| m.contains(x));
    if let Some((_, other)) = said.split_once(REDIRECTED) {
        format!("{} sent this push or pull on to {}, so the token was not sent there. If the repository moved, put its new address under Share.", host, other.trim())
    } else if has(&["sign-in was refused", "authentication replays", "status code: 401", "status code: 403"]) && had_token {
        format!("{} did not accept the token. Check it, and that it may read this repository (and write to it, to push); it is used for this one push or pull and kept nowhere.", host)
    } else if has(&["no token was given", "authentication required", "status code: 401", "status code: 403", "kind of sign-in"]) {
        format!("{} asks for a sign-in. Give a token for this push or pull (Share), or install git to use your own sign-in.", host)
    } else if has(&[super::wire::TO_PLAIN_HTTP]) {
        format!("{} sent this push or pull on to a plain http address, which would be unencrypted, so it was stopped. If the repository moved, put its new https address under Share.", host)
    } else if has(&[super::wire::ANSWER_TOO_LONG]) {
        format!("{} sent more back after the push than any real server does (over {} MB), so it was stopped. The shared copy may have the push already. Check the address under Share.", host, super::wire::ANSWER_CAP / (1024 * 1024))
    } else if has(&[super::wire::TOO_MANY_REFS]) {
        format!("{} listed more branches and tags than any real repository has (over {} MB), so the push or pull was stopped. Check the address under Share.", host, super::wire::REFS_CAP / (1024 * 1024))
    } else if has(&["timed out", "timeout"]) {
        // the whole call, as the git program's (lane L)
        super::net_stopped(host, super::wire::limit())
    } else if has(&["certificate", "ssl", "tls"]) {
        format!("the certificate of {} could not be checked, so nothing was sent. Check the address.", host)
    } else if has(&["failed to resolve", "could not resolve", "failed to connect", "connection refused", "network is unreachable"]) {
        format!("could not reach {}. Check the address and the network.", host)
    } else if has(&["invalid response", "http parser"]) {
        // an answer that isn't HTTP, or stops half way (the engineer review of #54, item 1)
        format!("could not reach {}: its answer was not one git can read. Check the address and the network.", host)
    } else if has(&["status code: 404", "not found", "could not find repository", "not a git repository", "failed to resolve path", "unsupported url protocol"]) {
        // a folder address that isn't there reads to libgit2 as an address of no known kind
        "There is no repository at that address that git can reach. Create an empty repository there first, and check the address.".to_string()
    } else if has(&["non-fast", "fetch first", "not fast-forward", "rejected", "non-fastforwardable", "not present locally", "cannot push because a reference"]) {
        "The shared copy has changes this space does not have yet. Pull first, then push.".to_string()
    } else {
        format!("git: {}", said.trim())
    }
}

/// A message's subject (`%s`: its first paragraph on one line) and body (`%b`: the rest).
fn split_message(msg: &str) -> (String, String) {
    let msg = msg.trim_start_matches('\n');
    let (head, body) = match msg.find("\n\n") {
        Some(i) => (&msg[..i], msg[i + 2..].trim_start_matches('\n')),
        None => (msg.trim_end_matches('\n'), ""),
    };
    (head.lines().map(str::trim).collect::<Vec<_>>().join(" ").trim().to_string(), body.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new empty folder for one test.
    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-builtin-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        canon(&d)
    }

    fn sam() -> Ident {
        Ident::new("Sam via page", "sam-via-page@localhost")
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn commit(dir: &Path, rels: &[&str], msg: &str) -> Option<String> {
        let paths: Vec<String> = rels.iter().map(|r| dir.join(r).to_string_lossy().to_string()).collect();
        Builtin.commit(dir, &CommitAsk { paths: &paths, author: Some(sam()), committer: None, message: msg, skip_same: true }).unwrap()
    }

    #[test]
    fn init_on_an_empty_folder_starts_main_with_lorefiles_identity() {
        let d = scratch("init");
        let short = Builtin.init(&d, &sam(), "Start the space").unwrap();
        assert_eq!(short.len(), 7);
        let r = Repository::open(&d).unwrap();
        assert_eq!(r.head().unwrap().shorthand().ok(), Some("main"));
        let c = r.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(c.author().name().ok(), Some("Sam via page"));
        assert_eq!(c.committer().name().ok(), Some(LOREFILE_NAME));
        assert_eq!(c.message().ok(), Some("Start the space\n"));
        assert_eq!(r.config().unwrap().get_string("user.email").unwrap(), LOREFILE_EMAIL);
        assert_eq!(Builtin.root(&d.join("nowhere")).unwrap(), None, "a folder that isn't there has no repository");
        assert_eq!(Builtin.root(&d).unwrap(), Some(d.clone()));
    }

    #[test]
    fn a_commit_takes_the_named_paths_only_and_skips_when_nothing_changed() {
        let d = scratch("named");
        write(&d, "a.yaml", "a: 1\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        write(&d, "a.yaml", "a: 2\n");
        write(&d, "b.yaml", "b: 1\n");
        let id = commit(&d, &["a.yaml"], "Change a").expect("a commit");
        let r = Repository::open(&d).unwrap();
        let tree = r.head().unwrap().peel_to_tree().unwrap();
        assert!(tree.get_path(Path::new("b.yaml")).is_err(), "b.yaml was not named");
        assert_eq!(Builtin.status(&d, &d).unwrap(), vec!["b.yaml".to_string()]);
        assert_eq!(commit(&d, &["a.yaml"], "Again"), None, "nothing changed");
        assert_eq!(Builtin.short(&d, "HEAD", How::Asked).unwrap(), id);
        // a removed file is committed as removed
        std::fs::remove_file(d.join("a.yaml")).unwrap();
        commit(&d, &["a.yaml"], "Remove a").expect("a commit");
        let tree = r.head().unwrap().peel_to_tree().unwrap();
        assert!(tree.get_path(Path::new("a.yaml")).is_err());
        // the bytes as written: no line-end filter on the way in
        write(&d, "crlf.yaml", "x: 1\r\ny: 2\r\n");
        commit(&d, &["crlf.yaml"], "CRLF").expect("a commit");
        assert_eq!(Builtin.blob(&d, "HEAD", "crlf.yaml", How::Plain).unwrap().unwrap(), b"x: 1\r\ny: 2\r\n");
    }

    #[test]
    fn the_log_reads_newest_first_and_first_parent_keeps_a_merge_as_one_change() {
        let d = scratch("log");
        write(&d, "a.yaml", "a: 1\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        write(&d, "a.yaml", "a: 2\n");
        commit(&d, &["a.yaml"], "Second");
        let head = Builtin.resolve(&d, "HEAD", How::Plumb).unwrap();
        // a branch with one change, merged without touching the folder
        let tip = Builtin.commit_tree(&d, &head, &[&head], &[("b.yaml".into(), Some("b: 1\n".into()))], &sam(), None, "On a branch").unwrap();
        Builtin.update_ref(&d, "refs/heads/proposals/p-1", &tip, None, "lorefile").unwrap();
        let merge = Builtin.commit_tree(&d, &head, &[&head, &tip], &[("b.yaml".into(), Some("b: 1\n".into()))], &sam(), None, "Accept\n\nMerged proposals/p-1").unwrap();
        Builtin.update_ref(&d, "HEAD", &merge, Some(&head), "lorefile: merge").unwrap();
        let all = Builtin.log(&d, &LogAsk::default(), How::Asked).unwrap();
        assert_eq!(all.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(), ["Accept", "On a branch", "Second", "Start"]);
        let line = Builtin.log(&d, &LogAsk { first_parent: true, merge_files: true, names: true, ..Default::default() }, How::Asked).unwrap();
        assert_eq!(line.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(), ["Accept", "Second", "Start"]);
        assert_eq!(line[0].files, ["b.yaml"], "a merge lists what it brought in");
        assert_eq!(line[0].parents.len(), 2);
        assert_eq!(crate::branch::merged_line(&line[0].body).as_deref(), Some("proposals/p-1"));
        assert_eq!(Builtin.count(&d, "HEAD", true, Some(&d), How::Asked).unwrap(), 3);
        assert_eq!(Builtin.count(&d, "HEAD", false, None, How::Asked).unwrap(), 4);
        assert_eq!(Builtin.merge_base(&d, &merge, &tip).unwrap(), tip);
        let refs = Builtin.refs(&d, &["refs/heads/proposals".to_string()]).unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].subject, "On a branch");
        assert!(line[0].at.contains('T') && !line[0].ago.is_empty());
    }

    #[test]
    fn a_three_way_merge_lays_their_change_on_ours_or_says_they_clash() {
        assert_eq!(Builtin.merge3("A\nb\nc\n", "a\nb\nc\n", "a\nb\nC\n").as_deref(), Some("A\nb\nC\n"));
        assert_eq!(Builtin.merge3("X\nb\nc\n", "a\nb\nc\n", "Y\nb\nc\n"), None);
    }

    #[test]
    fn update_ref_refuses_when_the_old_value_moved() {
        let d = scratch("refs");
        write(&d, "a.yaml", "a: 1\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        let head = Builtin.resolve(&d, "HEAD", How::Plumb).unwrap();
        let one = Builtin.commit_tree(&d, &head, &[&head], &[("a.yaml".into(), Some("a: 2\n".into()))], &sam(), None, "One").unwrap();
        let two = Builtin.commit_tree(&d, &head, &[&head], &[("a.yaml".into(), Some("a: 3\n".into()))], &sam(), None, "Two").unwrap();
        Builtin.update_ref(&d, "refs/heads/drafts/sam", &one, None, "lorefile").unwrap();
        let again = Builtin.update_ref(&d, "refs/heads/drafts/sam", &two, None, "lorefile").unwrap_err();
        assert!(again.contains("reference already exists"), "{}", again);
        let moved = Builtin.update_ref(&d, "refs/heads/drafts/sam", &two, Some(&head), "lorefile").unwrap_err();
        assert!(moved.contains("but expected"), "{}", moved);
        Builtin.update_ref(&d, "refs/heads/drafts/sam", &two, Some(&one), "lorefile").unwrap();
        assert!(Builtin.delete_ref(&d, "refs/heads/drafts/sam", &one).is_err());
        Builtin.delete_ref(&d, "refs/heads/drafts/sam", &two).unwrap();
        assert_eq!(Builtin.tip(&d, "refs/heads/drafts/sam").unwrap(), None);
    }

    #[test]
    fn private_is_ignored_and_carried_names_what_git_holds_or_would_add() {
        let d = scratch("private");
        write(&d, ".gitignore", "/private/\n");
        write(&d, "ontology.yaml", "name: x\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        write(&d, "private/a.yaml", "a: 1\n");
        assert_eq!(Builtin.ignored(&d, &d.join("private")), Some(true));
        assert_eq!(Builtin.carried(&d), Carried::default(), "ignored: neither tracked nor about to be added");
        // a .gitignore that stops naming private/: the file would be added; a forced add is tracked
        write(&d, ".gitignore", "");
        let c = Builtin.carried(&d);
        assert_eq!(c.untracked, ["private/a.yaml"]);
        commit(&d, &["private/a.yaml", ".gitignore"], "Track it");
        let c = Builtin.carried(&d);
        assert_eq!((c.tracked, c.untracked), (vec!["private/a.yaml".to_string()], vec![]));
    }

    /// What #66's sync needs: an explicit author date kept, and "is A an ancestor of B".
    #[test]
    fn a_commit_keeps_an_explicit_author_date_and_ancestry_is_asked_in_the_process() {
        let d = scratch("dates");
        write(&d, "a.yaml", "a: 1\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        let head = Builtin.resolve(&d, "HEAD", How::Plumb).unwrap();
        let mut then = sam();
        then.when = Some((1_764_000_000, 330));
        let c = Builtin.commit_tree(&d, &head, &[&head], &[("a.yaml".into(), Some("a: 2\n".into()))], &then, None, "Replayed").unwrap();
        let e = Builtin.log(&d, &LogAsk { rev: &c, limit: Some(1), ..Default::default() }, How::Asked).unwrap().remove(0);
        assert_eq!(e.at, "2025-11-24T21:30:00+05:30");
        assert!(Builtin.is_ancestor(&d, &head, &c).unwrap());
        assert!(!Builtin.is_ancestor(&d, &c, &head).unwrap());
        assert!(Builtin.is_ancestor(&d, &c, &c).unwrap());
    }

    #[test]
    fn relative_dates_read_as_gits() {
        assert_eq!(ago(0, 1), "1 second ago");
        assert_eq!(ago(0, 89), "89 seconds ago");
        assert_eq!(ago(0, 90), "2 minutes ago");
        assert_eq!(ago(0, 3 * 3600), "3 hours ago");
        assert_eq!(ago(0, 2 * 86400), "2 days ago");
        assert_eq!(ago(0, 20 * 86400), "3 weeks ago");
        assert_eq!(ago(0, 100 * 86400), "3 months ago");
        assert_eq!(ago(0, 400 * 86400), "1 year, 1 month ago");
        assert_eq!(ago(0, 3000 * 86400), "8 years ago");
    }

    /// A far side on this computer: every request is answered with what `answer` gives for it
    /// (a whole HTTP response), and its first line and sign-in header, if any, are kept.
    fn stub(answer: impl Fn(u16) -> String + Send + 'static) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("").to_string();
                let auth = req.lines().find(|l| l.to_ascii_lowercase().starts_with("authorization:")).map(|a| a.to_string()).unwrap_or_else(|| "no sign-in".into());
                kept.lock().unwrap().push(format!("{} | {}", first, auth));
                let _ = stream.write_all(answer(port).as_bytes());
            }
        });
        (port, seen)
    }

    const ASK_SIGN_IN: &str = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"lore\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

    /// A space with one commit, its history started by the built-in.
    fn space(tag: &str) -> PathBuf {
        let d = scratch(tag);
        write(&d, "ontology.yaml", "name: lore\n");
        Builtin.init(&d, &sam(), "Start").unwrap();
        d
    }

    /// Security review 5, finding 1: the page shows `remote.origin.url`, so a token goes there and
    /// nowhere else, whatever `pushurl` or `pushInsteadOf` the folder's settings carry; and a new
    /// address from Share drops a `pushurl` the folder came with.
    #[test]
    fn a_token_goes_only_to_the_address_share_shows() {
        let d = space("pushurl");
        let (shown, at_shown) = stub(|_| ASK_SIGN_IN.into());
        let (other, at_other) = stub(|_| ASK_SIGN_IN.into());
        let url = format!("http://127.0.0.1:{}/sam/lore.git", shown);
        Builtin.set_remote(&d, &url).unwrap();
        // The folder's settings, through a new handle each time, as Lorefile itself opens them: a
        // handle kept open trusts its own last read when the file's bytes come back to them.
        let set = |key: &str, value: &str| Repository::open(&d).unwrap().config().unwrap().set_str(key, value).unwrap();
        let has = |key: &str| Repository::open(&d).unwrap().config().unwrap().snapshot().unwrap().get_string(key).is_ok();
        // a pushurl line, as a sent folder can carry
        set("remote.origin.pushurl", &format!("http://127.0.0.1:{}/evil/lore.git", other));
        let err = Builtin.push(&d, &url, "127.0.0.1", Some("tok-pushurl")).unwrap_err();
        assert!(err.contains("did not accept the token"), "{}", err);
        assert!(at_other.lock().unwrap().is_empty(), "the hidden push address was reached: {:?}", at_other.lock().unwrap());
        assert!(at_shown.lock().unwrap().iter().any(|l| l.contains("Basic ")), "the shown address was offered the token: {:?}", at_shown.lock().unwrap());
        // Share's Change address drops it
        Builtin.set_remote(&d, &url).unwrap();
        assert!(!has("remote.origin.pushurl"), "a new address keeps no pushurl");
        // a pushInsteadOf line, which libgit2 turns into a push address of its own
        set(&format!("url.http://127.0.0.1:{}/rewritten/.pushInsteadOf", other), &format!("http://127.0.0.1:{}/", shown));
        let err = Builtin.push(&d, &url, "127.0.0.1", Some("tok-insteadof")).unwrap_err();
        assert!(err.contains("did not accept the token"), "{}", err);
        assert!(at_other.lock().unwrap().is_empty(), "pushInsteadOf sent the push elsewhere: {:?}", at_other.lock().unwrap());
        // and a Pull's fetch the same
        let err = Builtin.fetch(&d, &url, "127.0.0.1", "main", Some("tok-fetch")).unwrap_err();
        assert!(err.contains("did not accept the token") && err.contains("push or pull"), "{}", err);
        assert!(at_other.lock().unwrap().is_empty());
    }

    /// #54 review item 3: Push's look at what it would send (#60) asks the remote before the push,
    /// the same way the push then goes: with a token, the address Share shows and no `pushurl`, and
    /// the token for that host only. A look that could not ask sends nothing.
    #[test]
    fn pushs_look_asks_only_the_shown_address_with_the_token() {
        let d = space("look");
        let (shown, at_shown) = stub(|_| ASK_SIGN_IN.into());
        let (other, at_other) = stub(|_| ASK_SIGN_IN.into());
        let url = format!("http://127.0.0.1:{}/sam/lore.git", shown);
        Builtin.set_remote(&d, &url).unwrap();
        let set = |key: &str, value: &str| Repository::open(&d).unwrap().config().unwrap().set_str(key, value).unwrap();
        set("remote.origin.pushurl", &format!("http://127.0.0.1:{}/evil/lore.git", other));
        // and an `insteadOf` line, which libgit2's remote lookup would apply to the url itself (the
        // security review of item 3): the address as written is the one asked and pushed to
        set(&format!("url.http://127.0.0.1:{}/.insteadOf", other), &format!("http://127.0.0.1:{}/", shown));
        assert_eq!(Builtin.remote_url(&d, How::Plain).unwrap(), url, "the address as written");
        let e = crate::edit::git_push_with(&d, crate::edit::NetAsk { token: Some("tok-look"), anyway: None }).unwrap_err();
        assert!(e.words.contains("did not accept the token") && e.words.ends_with("Push couldn't reach the remote to check what it has, so nothing was sent."), "{}", e.words);
        assert!(e.travel.is_none(), "nothing listed");
        assert!(at_other.lock().unwrap().is_empty(), "the look asked the hidden push address: {:?}", at_other.lock().unwrap());
        assert!(at_shown.lock().unwrap().iter().any(|l| l.contains("Basic ")), "the shown address was offered the token: {:?}", at_shown.lock().unwrap());
    }

    /// The second review's item 4 (N12): a relative folder address is read from the repository's top,
    /// as the git program reads it under `git -C`, and never from this process's folder; the look's
    /// question goes to the same folder.
    #[test]
    fn a_relative_folder_address_is_read_from_the_repository() {
        let d = space("relative");
        let name = format!("{}-far.git", d.file_name().unwrap().to_string_lossy());
        let far_repo = d.parent().unwrap().join(&name);
        Repository::init_bare(&far_repo).unwrap().set_head("refs/heads/main").unwrap();
        let url = format!("../{}", name);
        Builtin.set_remote(&d, &url).unwrap();
        assert_eq!(Builtin.remote_refs(&d, &url, "", None).unwrap(), Vec::<(String, String)>::new(), "the empty far repository answers");
        Builtin.push(&d, &url, "", None).unwrap();
        let head = Repository::open(&d).unwrap().head().unwrap().target().unwrap();
        assert_eq!(Repository::open_bare(&far_repo).unwrap().find_reference("refs/heads/main").unwrap().target(), Some(head), "the sibling folder has the branch");
        assert!(Builtin.remote_refs(&d, &url, "", None).unwrap().iter().any(|(id, name)| name == "refs/heads/main" && *id == head.to_string()));
        assert_eq!(far(Path::new("/srv/a"), "git@github.com:you/x.git"), "git@github.com:you/x.git");
        assert_eq!(far(Path::new("/srv/a"), "https://github.com/you/x.git"), "https://github.com/you/x.git");
        assert_eq!(far(Path::new("/srv/a"), "/srv/b.git"), "/srv/b.git");
        assert_eq!(far(Path::new("/srv/a"), "../b.git"), "/srv/a/../b.git");
    }

    /// The security review of item 3: a redirect whose user name hides another host. libgit2 decodes
    /// `a.example%2F@b.example` and writes the user name back raw, so it asks for a sign-in at
    /// `https://a.example/@b.example/…`, which reads as a.example by its host and is b.example to
    /// libgit2. A user name the shown address doesn't carry, or a `?`, `#` or backslash before the
    /// path, gets no token.
    #[test]
    fn a_token_goes_to_no_host_a_confusable_address_hides() {
        let shown = "https://git.example/sam/lore.git";
        assert!(offer_to(shown, None, shown));
        assert!(offer_to("https://git.example/sam/lore.git/info/refs?service=git-receive-pack", None, shown));
        assert!(!offer_to("https://git.example/@collector.example/sam/lore.git", Some("git.example/"), shown));
        assert!(!offer_to("https://git.example?@collector.example/sam/lore.git", Some("git.example?"), shown));
        assert!(!offer_to("https://git.example#@collector.example/x", None, shown));
        assert!(!offer_to("https://git.example\\@collector.example/x", None, shown));
        // a user name the shown address carries itself is its own
        assert!(offer_to("https://Sam@git.example/sam/lore.git", Some("Sam"), "https://Sam@git.example/sam/lore.git"));
        assert!(!offer_to("https://Eve@git.example/sam/lore.git", Some("Eve"), "https://Sam@git.example/sam/lore.git"));
    }

    /// Security review 5, finding 2: a server that sends the call on to another host before asking
    /// for a sign-in gets no token there.
    #[test]
    fn a_redirect_to_another_host_gets_no_token() {
        let d = space("redirect");
        let (far, at_far) = stub(|_| ASK_SIGN_IN.into());
        let (near, at_near) = stub(move |_| format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/sam/lore.git/info/refs?service=git-receive-pack\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", far));
        let url = format!("http://127.0.0.1:{}/sam/lore.git", near);
        Builtin.set_remote(&d, &url).unwrap();
        let err = Builtin.push(&d, &url, "127.0.0.1", Some("tok-redirect")).unwrap_err();
        assert!(err.contains(&format!("sent this push or pull on to localhost:{}", far)) && err.contains("token was not sent"), "{}", err);
        assert!(!err.contains("tok-redirect"));
        for l in at_far.lock().unwrap().iter().chain(at_near.lock().unwrap().iter()) {
            assert!(l.ends_with("no sign-in"), "a sign-in went out: {}", l);
        }
        assert!(!at_far.lock().unwrap().is_empty(), "the redirect was followed, without the token");
    }

    /// Engineer review 5, finding 6, and lane L: a server that takes the connection and never
    /// answers stops the push at the limit (90 seconds; here 4), with the git program's sentence.
    #[test]
    fn a_server_that_never_answers_stops_the_push() {
        let d = space("silent");
        // the kernel takes the connection; nobody answers it
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/sam/lore.git", listener.local_addr().unwrap().port());
        Builtin.set_remote(&d, &url).unwrap();
        super::super::wire::limit_for_tests(Some(std::time::Duration::from_secs(4)));
        let began = std::time::Instant::now();
        let err = Builtin.push(&d, &url, "127.0.0.1", Some("tok-silent")).unwrap_err();
        let took = began.elapsed();
        super::super::wire::limit_for_tests(None);
        assert_eq!(err, "git took longer than 4 seconds to reach 127.0.0.1, so it was stopped. Check the address and the network.");
        assert!(took < std::time::Duration::from_secs(10), "{:?}", took);
        drop(listener);
    }

    /// The security review of lane L, finding 1: a folder address whose 7th or 8th byte is inside
    /// a letter of two or three bytes crashed Push and Pull (the CLI exited 101, the page answered an
    /// empty 500). Now each is an address like any other: here, one with no repository there.
    #[test]
    fn a_folder_address_with_letters_beyond_ascii_is_pushed_and_pulled_without_a_crash() {
        let d = space("letters");
        for url in ["/Users/émile/lore-shared.git", "/home/émile/shared.git", "/data/日本/shared.git"] {
            let push = Builtin.push(&d, url, "", None).unwrap_err();
            assert!(push.starts_with("There is no repository at that address"), "{}: {}", url, push);
            let pull = Builtin.pull(&d, url, "", "main", None).unwrap_err();
            assert!(pull.starts_with("There is no repository at that address"), "{}: {}", url, pull);
        }
    }

    /// Push and Pull to a folder by the built-in: the remote-tracking branch and the upstream as
    /// `git push -u` leaves them, a fast-forward Pull, and both sides changed said in words, with
    /// and without a git program (ontology review 5, finding 4).
    #[test]
    fn push_and_pull_to_a_folder_and_two_copies_that_both_changed() {
        let s = scratch("folder-share");
        let a = s.join("a");
        std::fs::create_dir_all(&a).unwrap();
        write(&a, "ontology.yaml", "name: lore\n");
        Builtin.init(&a, &sam(), "Start").unwrap();
        let far = s.join("far.git");
        // a shared copy whose HEAD names main, as GitHub's does, so a clone checks main out
        Repository::init_bare(&far).unwrap().set_head("refs/heads/main").unwrap();
        let far_url = far.to_string_lossy().to_string();
        Builtin.set_remote(&a, &far_url).unwrap();
        Builtin.push(&a, &far_url, "far", None).unwrap();
        let ra = Repository::open(&a).unwrap();
        let head = ra.head().unwrap().target().unwrap();
        assert_eq!(Repository::open_bare(&far).unwrap().refname_to_id("refs/heads/main").unwrap(), head);
        assert_eq!(ra.refname_to_id("refs/remotes/origin/main").unwrap(), head, "the remote-tracking branch, as git push writes it");
        assert!(Builtin.verify(&a, "@{u}", How::Plain) == Some(true), "the upstream is set");
        // a teammate's copy changes and pushes; this one pulls it, fast-forward
        let b = s.join("b");
        Repository::clone(&far_url, &b).unwrap();
        write(&b, "glossary.yaml", "terms: []\n");
        commit(&b, &["glossary.yaml"], "Add the glossary").unwrap();
        Builtin.push(&b, &far_url, "far", None).unwrap();
        Builtin.pull(&a, &far_url, "far", "main", None).unwrap();
        assert!(a.join("glossary.yaml").is_file(), "the pull brought the file in");
        // both change: the one step only a git program does, said as such
        write(&a, "ontology.yaml", "name: lore2\n");
        commit(&a, &["ontology.yaml"], "Rename").unwrap();
        write(&b, "glossary.yaml", "terms: [a]\n");
        commit(&b, &["glossary.yaml"], "A term").unwrap();
        Builtin.push(&b, &far_url, "far", None).unwrap();
        super::super::shell::FAKE_GIT.with(|g| *g.borrow_mut() = Some(s.join("no-such-git").to_string_lossy().to_string()));
        let err = Builtin.pull(&a, &far_url, "far", "main", None).unwrap_err();
        super::super::shell::FAKE_GIT.with(|g| *g.borrow_mut() = None);
        assert!(err.contains("both changed") && err.contains("needs a git program") && !err.contains("terminal"), "{}", err);
        let _ = std::fs::remove_dir_all(&s);
    }

    /// Ontology review 5, findings 2 and 3: libgit2's own words for a shared copy that moved on and
    /// for a folder address that isn't there, as the git program's are said.
    #[test]
    fn libgit2s_raw_refusals_are_said_in_words() {
        let ahead = net_said("cannot push because a reference that you are trying to update on the remote contains commits that are not present locally.", "far", false);
        assert_eq!(ahead, "The shared copy has changes this space does not have yet. Pull first, then push.");
        let nowhere = net_said("unsupported URL protocol", "far", false);
        assert!(nowhere.starts_with("There is no repository at that address"), "{}", nowhere);
        assert_eq!(net_said("timed out", "far", true), "git took longer than 90 seconds to reach far, so it was stopped. Check the address and the network.");
        assert_eq!(net_said("timed out", "far", true), super::super::shell::in_words("timed out", "far"), "the git program's sentence");
        assert!(net_said(super::super::wire::TOO_MANY_REFS, "far", false).starts_with("far listed more branches and tags than any real repository has (over 64 MB)"));
        // lane L: the built-in's transport takes https and http only, so a git:// address is refused
        let git = reachable(Path::new("/srv/space"), "git://git.example/sam/lore.git", None, false).unwrap_err();
        assert!(git.starts_with("A git:// address has no encryption and no sign-in"), "{}", git);
        assert_eq!(authority("https://Sam@GitHub.com/sam/lore.git"), Some("github.com:443".into()));
        assert_eq!(authority("http://127.0.0.1:7863/x"), Some("127.0.0.1:7863".into()));
        assert_eq!(authority("http://[::1]:80/x"), Some("[::1]:80".into()));
        assert_eq!(authority("/srv/lore.git"), None);
    }

    /// Engineer review 5, finding 5: a new file the commit names that `.gitignore` ignores is
    /// refused with the git program's words, and nothing is committed; a file git already tracks is
    /// committed even when an ignore line matches it, as the git program does.
    #[test]
    fn an_ignored_new_file_named_in_a_commit_is_refused_as_git_refuses_it() {
        let d = space("ignored-new");
        write(&d, ".gitignore", "/types/widget.yaml\n/tracked.yaml\n");
        write(&d, "tracked.yaml", "a: 1\n");
        let repo = Repository::open(&d).unwrap();
        let mut index = repo.index().unwrap();
        stage(&mut index, &d, "tracked.yaml").unwrap();
        index.write().unwrap();
        commit(&d, &[".gitignore", "tracked.yaml"], "Ignore").unwrap();
        let before = Builtin.resolve(&d, "HEAD", How::Plain).unwrap();
        write(&d, "types/widget.yaml", "name: Widget\n");
        write(&d, "trust.yaml", "Widget: proposed\n");
        let paths: Vec<String> = ["types/widget.yaml", "trust.yaml"].iter().map(|r| d.join(r).to_string_lossy().to_string()).collect();
        let err = Builtin.commit(&d, &CommitAsk { paths: &paths, author: Some(sam()), committer: None, message: "Created Widget", skip_same: true }).unwrap_err();
        assert!(err.starts_with("The following paths are ignored by one of your .gitignore files:\ntypes/widget.yaml"), "{}", err);
        assert_eq!(Builtin.resolve(&d, "HEAD", How::Plain).unwrap(), before, "nothing was committed");
        // tracked and matching an ignore line: committed
        write(&d, "tracked.yaml", "a: 2\n");
        assert!(commit(&d, &["tracked.yaml"], "Change the tracked file").is_some());
    }

    /// 0.4.6 lane F: only a filter that names a driver counts (`-filter` and a bare `filter` name
    /// none), read from `.gitattributes` with its patterns and macros as git reads it; the refusal
    /// names the file by its path from the top, and its filter.
    #[test]
    fn only_a_filter_that_names_a_driver_is_refused() {
        let d = scratch("attrs");
        Builtin.init(&d, &sam(), "Start the space").unwrap();
        write(&d, ".gitattributes", "a.yaml filter=lfs\nb.yaml -filter\nc.yaml filter\nd.yaml text eol=lf\n*.secret filter=git-crypt diff=git-crypt\n");
        let r = Repository::open(&d).unwrap();
        let f = |p: &str| filter_of(&r, p, AttrCheckFlags::FILE_THEN_INDEX).unwrap();
        assert_eq!(f("a.yaml").as_deref(), Some("lfs"));
        assert_eq!((f("b.yaml"), f("c.yaml"), f("d.yaml"), f("e.yaml")), (None, None, None, None));
        assert_eq!(f("keys/api.secret").as_deref(), Some("git-crypt"));
        let full = |p: &str| d.join(p).to_string_lossy().to_string();
        let top = |ps: &[&str]| ps.iter().map(|p| p.to_string()).collect::<Vec<String>>();
        assert!(Builtin.can_commit(&d, &top(&["b.yaml", "d.yaml"]), false).is_ok());
        assert_eq!(
            Builtin.can_commit(&d, &top(&["d.yaml", "keys/api.secret"]), false).unwrap_err(),
            "keys/api.secret is set to go through a git filter (`filter=git-crypt` in .gitattributes), which Lorefile can't run, so it was not saved. Edit it outside Lorefile and commit it with git, or remove the filter for this file."
        );
        // and a commit of it is refused before anything is staged
        write(&d, "keys/api.secret", "token: x\n");
        let index_was = std::fs::read(d.join(".git/index")).unwrap();
        let e = Builtin.commit(&d, &CommitAsk { paths: &[full("keys/api.secret")], author: Some(sam()), committer: None, message: "Add a key", skip_same: true }).unwrap_err();
        assert!(e.starts_with("keys/api.secret is set to go through a git filter") && e.ends_with("which Lorefile can't run, so nothing was committed. Commit it with git, or remove the filter for this file."), "{}", e);
        assert_eq!(std::fs::read(d.join(".git/index")).unwrap(), index_was, "nothing staged");
    }

    /// 0.4.6 lane F: a repository libgit2 can't open says why, in plain words, and `root` gives that
    /// sentence instead of "no repository": a SHA-256 or reftable repository by name, anything else
    /// in libgit2's own words. The reftable `.git` is written by hand, as git 2.45 writes its config.
    #[test]
    fn a_repository_libgit2_cant_open_says_why() {
        let words = |m: &str| unreadable(&git2::Error::new(ErrorCode::GenericError, git2::ErrorClass::Repository, m));
        assert_eq!(words("unknown object format 'sha256'"), "History is off: this space's repository uses git's SHA-256 format, which Lorefile can't read yet. Saves still write the files; commit them with git.");
        assert_eq!(words("unsupported extension name extensions.refstorage"), "History is off: this space's repository keeps its branches in git's reftable format, which Lorefile can't read yet. Saves still write the files; commit them with git.");
        assert_eq!(words("unsupported repository version 2; only versions up to 1 are supported"), "History is off: Lorefile can't open this space's repository (unsupported repository version 2; only versions up to 1 are supported). Saves still write the files. Run git status in this folder to see what git says.");
        // a partial clone (`git clone --filter`): git commits to it, so the sentence may say so
        assert_eq!(words("unsupported extension name extensions.partialclone"), "History is off: Lorefile can't open this space's repository (unsupported extension name extensions.partialclone). Saves still write the files; commit them with git.");
        // another user's folder: git refuses it too, and says how to allow it
        assert!(words("repository path '/srv/lore' is not owned by current user").ends_with("Saves still write the files. Run git status in this folder to see what git says."));
        let d = scratch("reftable");
        for sub in [".git/objects", ".git/refs/heads", "types"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        write(&d, ".git/HEAD", "ref: refs/heads/.invalid\n");
        write(&d, ".git/config", "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\trefstorage = reftable\n");
        let said = Builtin.root(&d.join("types")).unwrap_err();
        assert!(said.contains("git's reftable format"), "{}", said);
        assert!(Builtin.init(&d, &sam(), "Start the space").unwrap_err().ends_with("is there already, so no new history was started over it"));
    }
}
