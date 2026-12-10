//! One door to a space's history (#54): every git question and every git write the code asks goes
//! through the [`History`] trait, never to a git program or a git library directly.
//!
//! `Shell` is the git program on the machine, as every release before 0.4.6 ran it: the same
//! commands, flags and environment, the 5 s limit and the 30 s back-off on a question, the guard
//! Push and Pull run under. `current()` names the backend this process uses.
//!
//! Errors are sentences, as they always were; `crate::edit::GIT_SILENT` is the one that means
//! "git did not answer in time", which is never taken for "no repository". Only the shell backend
//! can give it: nothing else waits on a program.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) mod shell;
#[cfg(feature = "git-builtin")]
pub(crate) mod builtin;
#[cfg(feature = "git-builtin")]
pub(crate) mod wire;
#[cfg(feature = "bucket")]
pub(crate) mod packs;

pub(crate) use shell::{Shell, Unanswered};

/// How long one network call may take, on both backends: one `git ls-remote`, `git fetch` or
/// `git push` of the git program, which is then stopped (`shell::git_net`); one ref list, fetch or
/// push of the built-in, whose own transport keeps the same limit on the whole call (`wire`, lane L).
pub(crate) const NET_LIMIT: std::time::Duration = std::time::Duration::from_secs(90);

/// What a network call stopped at its limit says, the same on both backends.
pub(crate) fn net_stopped(host: &str, limit: std::time::Duration) -> String {
    format!("git took longer than {} to reach {}, so it was stopped. Check the address and the network.", shell::secs_words(limit), host)
}

/// The part every refusal of a file a git filter is meant to change has (git-crypt, Git LFS; 0.4.6
/// lane F), so a caller that words other errors its own way passes this one on as it is.
pub(crate) const FILTERED: &str = "is set to go through a git filter";

/// Whether `e` is the refusal of a filtered file.
pub(crate) fn is_filtered(e: &str) -> bool {
    e.contains(FILTERED)
}

/// Why a file a git filter is meant to change is refused: the built-in runs no filter program.
#[cfg_attr(not(feature = "git-builtin"), allow(dead_code))] // the built-in's words
pub(crate) const CANT_RUN: &str = "can't run";
/// The same for the git program, whose `git add` runs the filter on a direct save but whose branch
/// commits are made of texts (`commit_tree`) and read back as they are.
pub(crate) const NOT_ON_A_BRANCH: &str = "doesn't run on a draft, an Accept or a Publish";
/// What did not happen to the file, and what to do instead.
pub(crate) const NOT_SAVED: (&str, &str) = ("it was not saved", "Edit it outside Lorefile and commit it with git");

/// The refusal of `path` (from the top of the repository), which `.gitattributes` sends through the
/// git filter `filter`: why Lorefile doesn't run it, then what did not happen and what to do.
pub(crate) fn filtered_words(path: &str, filter: &str, why: &str, (then, instead): (&str, &str)) -> String {
    format!("{} {} (`filter={}` in .gitattributes), which Lorefile {}, so {}. {}, or remove the filter for this file.", path, FILTERED, filter, why, then, instead)
}

/// The same when sync lays the shared copy's files, which no backend runs a filter for (#66).
pub(crate) const NOT_IN_A_SYNC: &str = "doesn't run in a Sync";
pub(crate) const NOT_SYNCED: (&str, &str) = ("nothing was synced into this folder", "Line the two copies up with git instead (git pull in a terminal)");

/// Whether a path from the top of a repository leads out of it, or into `.git` or `.lorefile`, by any
/// spelling a file system reads as one of them: another case, dots or spaces at the end, characters
/// HFS+ passes over, a stream name after `:`, a backslash, Windows's short names (`GIT~1`,
/// `LOREFI~1`). Those two folders are this computer's own (`.lorefile/` holds the sign-in and the
/// proposals' records), so nothing a shared copy has is written there.
pub(crate) fn is_own_path(path: &str) -> bool {
    let unseen = |c: char| matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}');
    let is = |part: &str, name: &str| {
        let p: String = part.split(':').next().unwrap_or("").chars().filter(|c| !unseen(*c)).collect::<String>().to_ascii_lowercase();
        let p = p.trim_end_matches(['.', ' ']);
        // `.lorefile` is `LOREFI~1`, `LOREF~10`, or `LO1A2B~1` once four names share that start
        let short = |stem: &str| stem.len() >= 2 && (name.chars().take(6).collect::<String>().starts_with(stem) || (stem.len() == 6 && stem.starts_with(&name[..2]) && stem[2..].bytes().all(|b| b.is_ascii_hexdigit())));
        p.strip_prefix('.') == Some(name) || p.split_once('~').is_some_and(|(stem, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && stem.is_ascii() && short(stem))
    };
    let drive = path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    drive || path.split(['/', '\\']).any(|part| part.is_empty() || part == "." || part == ".." || is(part, "git") || is(part, "lorefile"))
}

/// Whether the file `path` of the folder `top` stays out of Lorefile's own commits, and out of what it
/// calls uncommitted: one of this computer's own (`is_own_path`) that is there, whatever a `.gitignore`
/// says (0.4.8). One that is gone carries nothing, so its removal is a change like any other.
pub(crate) fn stays_here(top: &Path, path: &str) -> bool {
    is_own_path(path) && std::fs::symlink_metadata(top.join(path)).is_ok()
}

/// What going from the commit `from` to `to` changes in the folder, each path with `A`, `D` or `M`
/// (from the top), when all it brings may be written: an error, saying which, for a file in `.git` or
/// `.lorefile` (`is_own_path`), a link or a submodule. Only what changes is looked at, so a history
/// that already has such a file isn't stopped by it, and taking one away is fine.
pub(crate) fn brought(h: &dyn History, repo: &Path, from: &str, to: &str) -> Result<Vec<(char, String)>, String> {
    let listed = h.changed(repo, from, to, ".", false, How::Plumb)?;
    if listed.iter().all(|(st, _)| *st == 'D') {
        return Ok(listed);
    }
    let plain = plain_files(h, repo, to)?;
    for (_, path) in listed.iter().filter(|(st, _)| *st != 'D') {
        if is_own_path(path) {
            return Err(format!("the shared copy brings {}, and that folder is this computer's own", path));
        }
        if !plain.contains(path) {
            return Err(format!("the shared copy brings {} as a link or a submodule, which Lorefile doesn't write", path));
        }
    }
    Ok(listed)
}

/// Two of these paths that a Mac or a Windows computer takes for one, the folders on the way included
/// (`types/Shift.yaml` and `types/shift.yaml`): there, the one written last would be in both places.
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub(crate) fn taken_for_one<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<(String, String)> {
    // each folder's names, by how they read without capitals; a name with other letters than a-z is
    // compared with all the others there, as an accent can be written two ways
    let mut seen: HashMap<&str, HashMap<String, &str>> = HashMap::new();
    for p in paths {
        for at in p.match_indices('/').map(|(i, _)| &p[..i]).chain([p]) {
            let (folder, name) = at.rsplit_once('/').unwrap_or(("", at));
            let names = seen.entry(folder).or_default();
            let small = name.to_lowercase();
            let other = names.get(&small).filter(|n| **n != name).copied().or_else(|| names.values().find(|n| !(name.is_ascii() && n.is_ascii()) && **n != name && crate::onename::alike(n, name)).copied());
            if let Some(other) = other {
                let whole = if folder.is_empty() { other.to_string() } else { format!("{}/{}", folder, other) };
                return Some((whole, at.to_string()));
            }
            names.insert(small, name);
        }
    }
    None
}

/// The ordinary files a commit has, from the top: no links, no submodules.
pub(crate) fn plain_files(h: &dyn History, repo: &Path, rev: &str) -> Result<std::collections::HashSet<String>, String> {
    // each as (its blob id, its path)
    h.tree_blobs(repo, rev, Instant::now() + NET_LIMIT).map(|l| l.into_iter().map(|(_, p)| p).collect()).map_err(|e| match e {
        Unanswered::TimedOut => crate::edit::git_silent_save(),
        Unanswered::Failed(e) => e,
    })
}

/// Why a Pull stopped before any file changed, from `brought`'s error.
pub(crate) fn not_pulled(why: String) -> String {
    if crate::edit::is_silent(&why) {
        return crate::edit::git_silent_save();
    }
    let mut c = why.chars();
    let why = c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default();
    format!("{}, so nothing was pulled into this folder. Ask whoever shares it to take that out, or look at it with git.", why)
}

/// How the shell backend asks git for a read, as each caller always has: a question with the time
/// limit and the back-off (`Asked`), a plain command as a write step runs it (`Plain`), or a branch
/// plumbing step (`Plumb`). A backend that runs no program reads the same either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    Asked,
    Plain,
    Plumb,
}

/// A name and an email, as a commit records them, and when: `None` is now; `Some((seconds,
/// offset in minutes))` an explicit date (what a replayed commit keeps, #66).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ident {
    pub name: String,
    pub email: String,
    pub when: Option<(i64, i32)>,
}

impl Ident {
    pub fn new(name: &str, email: &str) -> Ident {
        Ident { name: name.to_string(), email: email.to_string(), when: None }
    }
}

/// One commit as a log reads it. Times are as git writes them: `at` ISO 8601 (`%aI`), `ago` and
/// `committed_ago` in words (`%ar`, `%cr`), `time` the committer's in seconds (`%ct`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Entry {
    pub id: String,
    pub short: String,
    pub author: String,
    pub email: String,
    /// The committer's name: the person who accepted an agent's change (#66's sync says so).
    pub committer: String,
    pub at: String,
    pub ago: String,
    pub committed_ago: String,
    pub time: i64,
    pub parents: Vec<String>,
    pub subject: String,
    pub body: String,
    /// The files it changed (with `LogAsk::names`), relative to the repository's top, or to the
    /// folder asked about with `LogAsk::relative`.
    pub files: Vec<String>,
}

/// What a log asks for, as `git log`'s options would say it.
#[derive(Debug, Clone, Default)]
pub(crate) struct LogAsk<'a> {
    /// `HEAD`, a commit, or `a..b`; empty: `HEAD`.
    pub rev: &'a str,
    pub first_parent: bool,
    /// A merge's files are its diff against its first parent (`-m` with `--first-parent`).
    pub merge_files: bool,
    pub no_merges: bool,
    pub limit: Option<usize>,
    /// Only commits that change this path (a folder or a file, absolute).
    pub scope: Option<&'a Path>,
    /// Only commits made this many days ago or later (`--since=N.days`).
    pub since_days: Option<u32>,
    /// List each commit's files.
    pub names: bool,
    /// Files relative to the folder asked about, and only those inside it (`--relative`).
    pub relative: bool,
}

/// One branch `refs` lists.
#[derive(Debug, Clone)]
pub(crate) struct RefRow {
    pub name: String,
    pub id: String,
    pub author: String,
    pub at: String,
    pub subject: String,
}

/// What a commit of files asks: these paths (absolute, files or folders) as the folder has them
/// now, committed alone; the author (`None`: the committer); the committer (`None`: the
/// repository's own identity, or Lorefile's when it has none). `skip_same`: `Ok(None)` when the
/// paths are already committed as they are, instead of git's refusal.
#[derive(Debug, Clone)]
pub(crate) struct CommitAsk<'a> {
    pub paths: &'a [String],
    pub author: Option<Ident>,
    pub committer: Option<Ident>,
    pub message: &'a str,
    pub skip_same: bool,
}

/// A diff a person reads: `git show` of `to` (no `from`), or `git diff from to`; `relative` is
/// `Some("")` for paths relative to the folder asked in, `Some(prefix)` for relative to that
/// prefix of the repository; `spec` the paths it is limited to.
#[derive(Debug, Clone)]
pub(crate) struct DiffAsk<'a> {
    pub from: Option<&'a str>,
    pub to: &'a str,
    pub relative: Option<&'a str>,
    pub spec: &'a [String],
}

/// Every git question and write Lorefile makes, whichever backend answers it. Paths named `repo`
/// are where git runs (`-C`): the repository's top unless a method says it asks about a folder.
pub(crate) trait History: Send + Sync {
    /// `shell` or `builtin`.
    fn name(&self) -> &'static str;
    /// Whether history can work on this machine: `None` when the git program did not answer.
    fn available(&self) -> Option<bool>;
    /// The top of the repository holding `dir` (made whole), `Ok(None)` when there is none,
    /// `Err(GIT_SILENT)` when the git program did not answer, and `Err` with a sentence ("History is
    /// off: …") when a `.git` on the folder's path holds a repository the built-in can't open.
    fn root(&self, dir: &Path) -> Result<Option<PathBuf>, String>;
    /// Whether the repository at `repo` ignores `path`; `None` when git did not answer.
    fn ignored(&self, repo: &Path, path: &Path) -> Option<bool>;
    /// A new repository in `dir` on `main`, Lorefile's identity kept in it, everything there in a
    /// first commit by `author`. Returns its short id.
    fn init(&self, dir: &Path, author: &Ident, first: &str) -> Result<String, String>;
    /// Commit `ask.paths`; returns the short id, `Ok(None)` with `skip_same` when nothing changed.
    fn commit(&self, repo: &Path, ask: &CommitAsk) -> Result<Option<String>, String>;
    /// Whether these files (from the top) can be committed with the text a save is about to write:
    /// asked before a save that will be committed writes anything. `merge`: the save ends in a merge
    /// commit made of the texts (Accept, Publish), so `HEAD`'s own `.gitattributes` count too. The
    /// built-in refuses a file a git filter is meant to change (`filter=` in `.gitattributes`), whose
    /// filter it can't run; the git program refuses it on a merge only, as `git add` runs the filter
    /// on a direct save (0.4.6 lane F).
    fn can_commit(&self, repo: &Path, paths: &[String], merge: bool) -> Result<(), String>;
    /// Whether these files (from the top) can be written into the folder as the commit `rev` holds
    /// them, byte for byte, which is how sync lays the shared copy's (#66): refused when a git filter is
    /// meant to change one, by this folder's attributes or `rev`'s own, as it would land still encrypted.
    fn can_lay(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<(), String>;
    /// The branch the folder has checked out, as a short name (`HEAD` when on none).
    fn head_name(&self, repo: &Path, how: How) -> Result<String, String>;
    /// `HEAD`'s full ref when it names a branch (`refs/heads/main`).
    fn symbolic_head(&self, repo: &Path) -> Result<String, String>;
    /// The files under `scope` (made whole) that differ from what is committed or are new,
    /// relative to `scope`; `None` when there is no answer.
    fn status(&self, repo: &Path, scope: &Path) -> Option<Vec<String>>;
    /// How many commits `range` (`HEAD`, `a..b`, `@{u}..HEAD`) holds, on the first-parent line
    /// only and touching `scope` only when asked.
    fn count(&self, repo: &Path, range: &str, first_parent: bool, scope: Option<&Path>, how: How) -> Result<u64, String>;
    /// `origin`'s address.
    fn remote_url(&self, repo: &Path, how: How) -> Result<String, String>;
    /// Point `origin` at `url`, adding it when there is none.
    fn set_remote(&self, repo: &Path, url: &str) -> Result<(), String>;
    /// Make `origin/<branch>` the branch's upstream.
    fn set_upstream(&self, repo: &Path, branch: &str) -> Result<(), String>;
    /// Whether `rev` names something (`@{u}`, `abc^`); `None` when git did not answer.
    fn verify(&self, repo: &Path, rev: &str, how: How) -> Option<bool>;
    /// The full id of the commit `rev` names; an error when there is none.
    fn resolve(&self, repo: &Path, rev: &str, how: How) -> Result<String, String>;
    /// Where a branch points; `Ok(None)` when there is no such branch.
    fn tip(&self, repo: &Path, refname: &str) -> Result<Option<String>, String>;
    /// The commit's short id.
    fn short(&self, repo: &Path, id: &str, how: How) -> Result<String, String>;
    /// Commits, newest first.
    fn log(&self, repo: &Path, ask: &LogAsk, how: How) -> Result<Vec<Entry>, String>;
    /// The files that differ between two commits (`from` may be git's empty tree): (`A`, `D` or
    /// `M`, path), limited to `spec` (a path relative to where git runs), relative to where git
    /// runs and inside it only when `relative`.
    fn changed(&self, repo: &Path, from: &str, to: &str, spec: &str, relative: bool, how: How) -> Result<Vec<(char, String)>, String>;
    /// Lines added and removed per file (`None` for a binary file), as `changed` with `relative`.
    fn numstat(&self, here: &Path, from: &str, to: &str, paths: &[String]) -> std::collections::HashMap<String, (Option<u64>, Option<u64>)>;
    /// A unified diff a person reads; no program the folder's settings name runs.
    fn diff(&self, here: &Path, ask: &DiffAsk, how: How) -> Result<String, String>;
    /// A file's bytes at a commit (`path` from the repository's top); `Ok(None)` when it has none.
    fn blob(&self, repo: &Path, rev: &str, path: &str, how: How) -> Result<Option<Vec<u8>>, String>;
    /// Several files' bytes at one commit, in one go, in order.
    fn blobs(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String>;
    /// Whether the index or `HEAD` has one of these paths (from the top) as anything but a folder: a file,
    /// and the parts of the way to it, of which one may be a submodule or a link. A read that failed is an
    /// error.
    fn tracked(&self, repo: &Path, way: &[String]) -> Result<bool, String>;
    /// Whether the repository has a file that reads just like this, under any name, in any commit. A
    /// read that failed is an error.
    fn has_text(&self, repo: &Path, bytes: &[u8]) -> Result<bool, String>;
    /// `ours` with the change from `base` to `theirs` laid on top; `None` when the two clash.
    fn merge3(&self, ours: &str, base: &str, theirs: &str) -> Option<String>;
    /// What git holds or would add under the space's `private/` folder, relative to `root`. Never
    /// fails a check: empty when there is no answer.
    fn carried(&self, root: &Path) -> crate::edit::Carried;
    /// A commit of `base`'s tree with these files (from the top) written or removed, with these
    /// parents, built without touching the folder or its index. No ref moves. Refused before anything
    /// is written when a git filter is meant to change one of them: the texts go in as they are.
    #[allow(clippy::too_many_arguments)]
    fn commit_tree(&self, repo: &Path, base: &str, parents: &[&str], files: &[(String, Option<String>)], author: &Ident, committer: Option<&Ident>, message: &str) -> Result<String, String>;
    /// The tree a commit holds.
    fn tree_of(&self, repo: &Path, commit: &str) -> Result<String, String>;
    /// Point `refname` (or the branch `HEAD` names) at `new`, only if it points at `old` now
    /// (`None`: it must not exist yet).
    fn update_ref(&self, repo: &Path, refname: &str, new: &str, old: Option<&str>, message: &str) -> Result<(), String>;
    /// Remove a ref that still points at `old`.
    fn delete_ref(&self, repo: &Path, refname: &str, old: &str) -> Result<(), String>;
    /// The branches under these full ref names (each a name or a folder of names).
    fn refs(&self, repo: &Path, patterns: &[String]) -> Result<Vec<RefRow>, String>;
    /// Where two commits meet.
    fn merge_base(&self, repo: &Path, a: &str, b: &str) -> Result<String, String>;
    /// The folder's own index takes these paths (from the top) as `HEAD` has them.
    fn reset_paths(&self, repo: &Path, paths: &[String]);
    /// Send the folder's branch to `url` (`origin`) and make it the upstream. `token` signs in to an
    /// https address for this call only and is kept nowhere (the git program never gets one: it
    /// uses the person's own sign-in). The error is in words.
    fn push(&self, repo: &Path, url: &str, host: &str, token: Option<&str>) -> Result<(), String>;
    /// Fetch `branch` from `url` (`origin`) into `refs/remotes/origin/<branch>`, touching neither
    /// the folder nor any branch of its own (what #66's sync replays from).
    #[cfg_attr(not(feature = "git-builtin"), allow(dead_code))]
    fn fetch(&self, repo: &Path, url: &str, host: &str, branch: &str, token: Option<&str>) -> Result<(), String>;
    /// Whether commit `a` is `b` or one of its ancestors.
    #[cfg_attr(not(feature = "git-builtin"), allow(dead_code))]
    fn is_ancestor(&self, repo: &Path, a: &str, b: &str) -> Result<bool, String>;
    /// Bring in `branch` from `url` (`origin`), fast-forward only, never over an ignored file.
    fn pull(&self, repo: &Path, url: &str, host: &str, branch: &str, token: Option<&str>) -> Result<(), String>;

    // Push's look at what it would send (#60, lane P): the questions `edit::private_in_push` asks,
    // answered alike by both backends. Each local read stops at `until` (the git program is stopped
    // there; the built-in, which runs no program, checks it before it starts).

    /// The addresses a push to `url` (`origin`) sends to: the git program's `remote.origin.pushurl`s,
    /// else `url`; the built-in's `url` only, as it pushes there and nowhere else (#54). Asked the way
    /// `how` says: the Share card asks with the read limit (`How::Asked`, fix list 3, item 2), and
    /// when the git program doesn't answer in time, or fails, the answer is `url`, as written. What
    /// the git program gives can carry a user name and password from its settings: shown nowhere
    /// as it is (`edit::without_sign_in`).
    fn push_urls(&self, repo: &Path, url: &str, how: How) -> Vec<String>;
    /// What a push refuses before it asks the remote anything, as 0.4.3 did: the git program's guard
    /// and a far folder's settings, the built-in's address rules. In words.
    fn push_ready(&self, repo: &Path, url: &str, token: Option<&str>) -> Result<(), String>;
    /// Each ref `url` names and its id (`git ls-remote`), asked through the push's own transport (the
    /// git program under its guard; the built-in with the token for that host only and its 90 s
    /// limit). Empty for an empty repository. The error, in words, is that it could not be asked.
    fn remote_refs(&self, repo: &Path, url: &str, host: &str, token: Option<&str>) -> Result<Vec<(String, String)>, String>;
    /// `said`, about a remote Push could not ask, with what the git program's guard left out.
    fn with_left_out(&self, _repo: &Path, said: String) -> String {
        said
    }
    /// Which of `ids` this repository holds, each as the commit it names (a tag peeled to its commit).
    fn commits_held(&self, repo: &Path, ids: &[String], until: Instant) -> Result<HashMap<String, String>, Unanswered>;
    /// Every file in `rev`'s tree, from the top, with its blob id; links and submodules left out
    /// (`ls-tree -r`).
    fn tree_blobs(&self, repo: &Path, rev: &str, until: Instant) -> Result<Vec<(String, String)>, Unanswered>;
    /// The commits `tip` has that none of `not` has (`rev-list tip ^not…`), newest first.
    fn walk_minus(&self, repo: &Path, tip: &str, not: &[String], until: Instant) -> Result<Vec<String>, Unanswered>;
    /// Each file these commits add or change under `scopes` (folders from the top; `.` is all), with
    /// its new blob id, commit by commit as given: against the parent, the first commit against
    /// nothing, a merge commit against each of its parents in order, the union (`git log -m --raw`,
    /// lane L: what a merge resolution itself added is listed); no renames, deletions left out, links
    /// and submodules left out.
    fn added_blobs(&self, repo: &Path, commits: &[String], scopes: &[String], until: Instant) -> Result<Vec<(String, String)>, Unanswered>;
    /// The texts of these blobs, by id, as git holds them (no filter).
    fn blob_texts(&self, repo: &Path, ids: &[String], until: Instant) -> Result<HashMap<String, String>, Unanswered>;
    /// The newest commit `a` shares with any of `others` (`git merge-base a others…`).
    fn merge_base_any(&self, repo: &Path, a: &str, others: &[String], until: Instant) -> Option<String>;
}

/// Whether `until` has passed: the built-in's one time check before a read of Push's look.
#[cfg_attr(not(feature = "git-builtin"), allow(dead_code))]
pub(crate) fn past(until: Instant) -> Result<(), Unanswered> {
    if Instant::now() >= until {
        return Err(Unanswered::TimedOut);
    }
    Ok(())
}

/// The backend this process uses (decision 3): with the `git-builtin` feature, the built-in for
/// every local history operation, always, whatever git the machine has; without it, the git
/// program. A test thread that fakes the git program (`FAKE_GIT`) gets the git program, and the
/// test-only `test-history` feature lets a test pick (`use_for_tests`).
pub(crate) fn current() -> &'static dyn History {
    #[cfg(test)]
    if shell::faked() {
        return &Shell;
    }
    #[cfg(any(test, feature = "test-history"))]
    if let Some(b) = chosen() {
        return b.backend();
    }
    #[cfg(feature = "git-builtin")]
    {
        &builtin::Builtin
    }
    #[cfg(not(feature = "git-builtin"))]
    {
        &Shell
    }
}

/// Which backend pushes and pulls (decisions 3 and 6). With the feature: the git program only when
/// the caller gave no token and a real git program is here (decided without opening the macOS
/// dialog), so the person's own ssh key and password helper keep working; else the built-in's own
/// https and folder transports, which start no program. Without it: the git program.
pub(crate) fn net(token: Option<&str>) -> &'static dyn History {
    #[cfg(test)]
    if shell::faked() {
        return &Shell;
    }
    // a token is the built-in's to use: the git program never gets one
    #[cfg(feature = "git-builtin")]
    if token.is_some() {
        return &builtin::Builtin;
    }
    #[cfg(any(test, feature = "test-history"))]
    if let Some(b) = chosen() {
        return b.backend();
    }
    #[cfg(feature = "git-builtin")]
    {
        if shell::git_present() == Some(true) {
            return &Shell;
        }
        &builtin::Builtin
    }
    #[cfg(not(feature = "git-builtin"))]
    {
        let _ = token;
        &Shell
    }
}

/// Whether Push and Pull can take a token: the build has the built-in.
pub(crate) const TAKES_TOKEN: bool = cfg!(feature = "git-builtin");

/// The backends a test can run history under (feature `test-history`, or the crate's own tests).
#[cfg(any(test, feature = "test-history"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The git program.
    Shell,
    /// libgit2, in the process.
    #[cfg(feature = "git-builtin")]
    Builtin,
}

#[cfg(any(test, feature = "test-history"))]
impl Backend {
    fn backend(self) -> &'static dyn History {
        match self {
            Backend::Shell => &Shell,
            #[cfg(feature = "git-builtin")]
            Backend::Builtin => &builtin::Builtin,
        }
    }
}

#[cfg(any(test, feature = "test-history"))]
thread_local! {
    static CHOSEN: std::cell::Cell<Option<Backend>> = const { std::cell::Cell::new(None) };
}

/// Run this thread's history under `b` (Lorefile's own tests).
#[cfg(test)]
pub fn use_for_tests(b: Backend) {
    CHOSEN.with(|c| c.set(Some(b)));
}

/// This thread's choice, else the process's: `LOREFILE_HISTORY=shell|builtin`, read only by a
/// build with the test-only feature (a release build reads nothing from the environment, rule 11).
#[cfg(any(test, feature = "test-history"))]
fn chosen() -> Option<Backend> {
    if let Some(b) = CHOSEN.with(|c| c.get()) {
        return Some(b);
    }
    static PROCESS: std::sync::OnceLock<Option<Backend>> = std::sync::OnceLock::new();
    *PROCESS.get_or_init(|| match std::env::var("LOREFILE_HISTORY").ok().as_deref().map(str::trim) {
        Some("shell") => Some(Backend::Shell),
        #[cfg(feature = "git-builtin")]
        Some("builtin") => Some(Backend::Builtin),
        _ => None,
    })
}

/// `shell` or `builtin`: the backend this thread's history runs under.
pub(crate) fn backend_name() -> &'static str {
    current().name()
}

// --- The root cache (#54, build step 4) ---
//
// Which repository holds a folder used to be asked of git every time: `Space::proposals`, `accept`
// and `dismiss` each asked it, and a short propose, list, accept ran `rev-parse` 15 times. Now each
// folder's answer is kept, with what made it true: whether each folder from it up to the
// filesystem's root has a `.git`. The answer is dropped as soon as that changes (Start history, a
// person running `git init` or deleting `.git`), so it is never stale, and nothing else is cached:
// "git did not answer" is never kept, and neither is "no repository" while a `.git` is on the
// folder's path: that is a failed answer (git failed once, too many open files), and 0.4.3 asked
// again on the next request instead of turning history off until a restart (engineer review 5).

/// A folder's answer and the `.git` folders on its path when it was given.
struct Kept {
    backend: &'static str,
    marks: Vec<bool>,
    root: Option<PathBuf>,
}

static ROOTS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Kept>>> = std::sync::LazyLock::new(Default::default);

/// Whether each folder from `dir` up has a `.git` (a folder, or a file naming one elsewhere).
fn marks(dir: &Path) -> Vec<bool> {
    dir.ancestors().map(|a| std::fs::symlink_metadata(a.join(".git")).is_ok()).collect()
}

/// The top of the repository holding `dir` (made whole), `Ok(None)` when there is none, and
/// `Err(GIT_SILENT)` when git did not answer: asked of the backend once per folder while nothing
/// on its path changes.
pub(crate) fn root(dir: &Path) -> Result<Option<PathBuf>, String> {
    let h = current();
    #[cfg(test)]
    if shell::faked() {
        return h.root(dir);
    }
    let key = crate::edit::canon(dir);
    let now = marks(&key);
    if let Some(k) = ROOTS.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if k.backend == h.name() && k.marks == now {
            return Ok(k.root.clone());
        }
    }
    let answer = h.root(dir)?;
    #[cfg(test)]
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).entry(key.clone()).and_modify(|n| *n += 1).or_insert(1);
    if answer.is_some() || !now.contains(&true) {
        ROOTS.lock().unwrap_or_else(|e| e.into_inner()).insert(key, Kept { backend: h.name(), marks: now, root: answer.clone() });
    }
    Ok(answer)
}

/// Why a repository around a file gave no answer about it. Neither is a no.
#[derive(Debug, PartialEq)]
pub(crate) enum Unasked {
    /// It can't be opened here: its format, another user's folder, no git program.
    Closed,
    /// It was asked, and git did not answer or a read failed.
    Failed(String),
}

/// Whether git holds the file `rel` of the folder `root` (0.4.8): one of Lorefile's own files
/// (`.lorefile/…`) that may not have begun on this computer, or that others have a copy of. It is tracked,
/// or it reads just like a version git has (a file a later commit took out of git and left in the folder).
pub(crate) fn held(root: &Path, rel: &str) -> Result<bool, Unasked> {
    // an empty file is in nearly every repository, and there is nothing in it to know
    let text = |file: &Path| std::fs::read(file).ok().filter(|b| !b.is_empty());
    around(root, rel, |h, top, way, file| Ok(h.tracked(top, way)? || text(file).map_or(Ok(false), |b| h.has_text(top, &b))?))
}

/// Whether git tracks the file `rel` of the folder `root`, so what is written there next is git's to commit.
pub(crate) fn is_tracked(root: &Path, rel: &str) -> Result<bool, Unasked> {
    around(root, rel, |h, top, way, _| h.tracked(top, way))
}

/// `ask` (the repository's top, the file from there with each part of the way to it, the file) of every
/// repository around the folder `dir`, until one says yes: about its file `rel` under the name the disk has
/// for it (links followed, in its own capitals), and about each link between the two, which a clone may
/// have brought. The way is what lies between `dir` and the file: a submodule there is one entry of the
/// repository around it, which knows none of its files. So a repository on the way, whoever tracks it,
/// is a yes without a question: its files came with it, or are its to commit. A repository asked
/// is `dir`, or a folder above it, with a `.git`: never one the files themselves are laid out as, and
/// `dir` is where it really is, so a link that leads to it from some other repository says nothing.
fn around(dir: &Path, rel: &str, ask: impl Fn(&dyn History, &Path, &[String], &Path) -> Result<bool, String>) -> Result<bool, Unasked> {
    let dir = crate::edit::canon(dir);
    let at = dir.join(rel);
    if at.ancestors().skip(1).take_while(|p| *p != dir).any(|p| std::fs::symlink_metadata(p.join(".git")).is_ok()) {
        return Ok(true);
    }
    let links = at.ancestors().take_while(|p| *p != dir).filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()));
    let names: Vec<PathBuf> = std::iter::once(canon_or(&at)).chain(links.filter_map(|p| Some(canon_or(p.parent()?).join(p.file_name()?)))).collect();
    for top in dir.ancestors().filter(|d| std::fs::symlink_metadata(d.join(".git")).is_ok()) {
        for file in &names {
            let way: Vec<String> = file.ancestors().take_while(|p| !dir.starts_with(p)).filter_map(|p| p.strip_prefix(top).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).collect();
            if way.is_empty() {
                continue;
            }
            match root(top) {
                Ok(Some(r)) if r == top => {
                    if ask(current(), top, &way, file).map_err(Unasked::Failed)? {
                        return Ok(true);
                    }
                }
                Err(e) if crate::edit::is_silent(&e) => return Err(Unasked::Failed(e)),
                Err(_) => return Err(Unasked::Closed),
                Ok(_) if may_be_one(top) => return Err(Unasked::Closed),
                Ok(_) => {}
            }
        }
    }
    Ok(false)
}

/// The git folder of the repository whose top is `top`, found by its name alone (no git is asked): `.git`,
/// or the folder a worktree's or a submodule's `.git` file names. `None` when nothing there looks like one.
pub(crate) fn git_dir(top: &Path) -> Option<PathBuf> {
    let at = top.join(".git");
    let dir = if at.is_dir() { at } else { top.join(std::fs::read_to_string(&at).ok()?.strip_prefix("gitdir:")?.trim()) };
    std::fs::symlink_metadata(dir.join("HEAD")).is_ok().then(|| crate::edit::canon(&dir))
}

/// Whether the `.git` in `top` may be a repository's, when nothing here can open it: it has a `HEAD`, or
/// can't be looked into. An empty `.git`, or a `.git` file naming a folder that is gone, is none.
pub(crate) fn may_be_one(top: &Path) -> bool {
    let is_gone = |e: std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let at = top.join(".git");
    let dir = match std::fs::read_to_string(&at) {
        _ if at.is_dir() => at,
        Ok(t) => match t.strip_prefix("gitdir:") {
            Some(d) => top.join(d.trim()),
            None => return false,
        },
        Err(e) => return !is_gone(e),
    };
    !std::fs::symlink_metadata(dir.join("HEAD")).is_err_and(is_gone)
}

/// A path made whole as far as it exists: a removed file (or a removed folder of files) keeps
/// the part that is gone as written, after its nearest folder that is still there.
pub(crate) fn canon_or(p: &Path) -> PathBuf {
    let mut gone: Vec<std::ffi::OsString> = Vec::new();
    let mut at = p.to_path_buf();
    loop {
        if let Ok(mut c) = at.canonicalize() {
            for g in gone.iter().rev() {
                c.push(g);
            }
            return c;
        }
        match (at.file_name().map(|f| f.to_os_string()), at.parent()) {
            (Some(f), Some(up)) => {
                gone.push(f);
                at = up.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// The file's bytes, and as git keeps a text file that a checkout gave CRLF line ends.
fn as_git_has_it(bytes: &[u8]) -> Vec<Vec<u8>> {
    let lf: Vec<u8> = bytes.iter().enumerate().filter(|(i, b)| **b != b'\r' || bytes.get(i + 1) != Some(&b'\n')).map(|(_, b)| *b).collect();
    if lf.len() == bytes.len() { vec![lf] } else { vec![bytes.to_vec(), lf] }
}

/// How many times the backend was asked for `dir`'s root (tests).
#[cfg(test)]
static ASKED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>> = std::sync::LazyLock::new(Default::default);

#[cfg(test)]
pub(crate) fn root_asks(dir: &Path) -> usize {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).get(&crate::edit::canon(dir)).copied().unwrap_or(0)
}


/// Whether the git program did not answer about `dir` lately (its back-off): never for the
/// built-in, which waits on no program.
pub(crate) fn silent_about(dir: &Path) -> bool {
    current().name() == "shell" && shell::git_silent_about(dir)
}

/// Is there history on this machine? `None` while the git program does not answer.
pub(crate) fn available() -> Option<bool> {
    current().available()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Decider, Note, Space};
    use serde_json::json;

    fn shop(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lorefile-history-{}-{}", tag, std::process::id())).join("shop");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
        crate::edit::canon(&dir)
    }

    /// The root cache (#54, build step 4): a propose, list, accept sequence asks which repository
    /// holds the space once, where 0.4.3 ran `git rev-parse` 15 times.
    #[test]
    fn a_propose_list_accept_sequence_asks_for_the_root_once() {
        if available() != Some(true) {
            return;
        }
        let dir = shop("root-once");
        assert_eq!(crate::edit::init_space(&dir, &dir, "person via CLI"), "on");
        let before = root_asks(&dir);
        let space = Space::load(&dir).unwrap();
        let op = json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." });
        space.propose(&Change::ops([op]), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
        let w = space.proposals().unwrap().remove(0);
        let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
        assert!(accepted.commit.is_some(), "{:?}", accepted);
        let _ = space.proposals().unwrap();
        assert_eq!(root_asks(&dir) - before, 1, "the root was asked once, then kept");
    }

    /// A test thread picks its backend; the others keep theirs.
    #[test]
    fn a_test_thread_picks_its_history_backend() {
        use_for_tests(Backend::Shell);
        assert_eq!(backend_name(), "shell");
        #[cfg(feature = "git-builtin")]
        {
            use_for_tests(Backend::Builtin);
            assert_eq!(backend_name(), "builtin");
        }
    }

    /// A kept answer goes when a `.git` appears or disappears on the folder's path.
    #[test]
    fn the_kept_root_goes_when_a_repository_appears_or_disappears() {
        if available() != Some(true) {
            return;
        }
        let dir = shop("root-moves");
        // a folder in no repository (the temporary folder may itself be in none)
        let none = root(&dir).unwrap();
        assert_eq!(root(&dir).unwrap(), none);
        assert_eq!(crate::edit::init_space(&dir, &dir, "person via CLI"), "on");
        assert_eq!(root(&dir).unwrap(), Some(dir.clone()), "Start history is seen at once");
        std::fs::remove_dir_all(dir.join(".git")).unwrap();
        assert_eq!(root(&dir).unwrap(), none, "a deleted .git is seen at once");
    }

    /// Engineer review 5, finding 4: "no repository" while a `.git` is on the folder's path is a
    /// failed answer, and it is not kept: the next request asks again, as 0.4.3 did, instead of
    /// history reading "off" (and saves going uncommitted) until a restart.
    #[test]
    fn a_failed_answer_is_never_kept_as_no_repository() {
        if available() != Some(true) {
            return;
        }
        let dir = shop("root-failed");
        if root(&dir).unwrap().is_some() {
            return; // the temporary folder is inside a repository here
        }
        // a `.git` that can't be read yet: no repository, for now
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        assert_eq!(root(&dir).unwrap(), None);
        let asked = root_asks(&dir);
        // it becomes readable, the `.git` on the path unchanged: seen at the next request
        std::fs::remove_dir_all(dir.join(".git")).unwrap();
        assert_eq!(crate::edit::init_space(&dir, &dir, "person via CLI"), "on");
        assert_eq!(root(&dir).unwrap(), Some(dir.clone()), "a failed answer was kept");
        assert!(root_asks(&dir) > asked, "asked again");
        // and a real answer is kept as before
        let asked = root_asks(&dir);
        assert_eq!(root(&dir).unwrap(), Some(dir.clone()));
        assert_eq!(root_asks(&dir), asked);
    }
}
