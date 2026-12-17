//! A space kept in a store other than a folder (#72): the machinery under `Space::open`.
//!
//! The library reads and writes a space by its root folder, everywhere: the loader walks it, the
//! save gate writes into it, proposals and the activity log live in its `.lorefile/`. A space
//! opened from a [`Store`] gets a root of its own instead, an *anchor*: a path no folder can ever
//! have on this computer (below `/dev/null` on Unix, below this program's own file elsewhere),
//! bound here to the store while any `Space` read from it is alive. The places that touch a
//! space's files ask through the helpers below: for an anchor they ask the store, for a folder they
//! do exactly what they did before. So a read that missed the store finds nothing, a write that
//! missed it fails, and nothing of a store's space ever lands on disk.
//!
//! What the store is asked, and when:
//! - its YAML files, through the loader (`listed`, `Binding::read`), and its change token
//!   (`version`) before and after, so a load reads every file from one revision;
//! - one `commit` per save, made by the save gate (`edit::apply_files`) after the change compiled
//!   with no error, against the revision the caller read (compare-and-swap, decision 2);
//! - its state: proposals, activity lines and the `decide` and `trust` locks (`proposals.rs`,
//!   `edit::SpaceLock`).
//!
//! A folder opened through `FolderStore` never gets here: `Space::open` reads it as `Space::load`
//! does, the same code.

use crate::{Commit, Error, LockGuard, Rev, Store};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// A store, bound to its anchor while a `Space` read from it is alive.
pub(crate) struct Binding {
    pub root: PathBuf,
    pub store: Arc<dyn Store>,
}

impl Drop for Binding {
    fn drop(&mut self) {
        // never dropped while BOUND is held: `binding` upgrades and lets go outside the lock
        BOUND.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.root);
    }
}

/// One `Space` call that asks a store: the first of its store calls that failed, in the store's
/// words, and whether what it came to write is in the store already (a commit, a new proposal).
#[derive(Default)]
struct Frame {
    failed: Option<String>,
    written: bool,
}

thread_local! {
    static CALLS: std::cell::RefCell<Vec<Frame>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run one `Space` call that asks a store. The code below it reads a file as a folder's is read,
/// where a read that fails is often taken for "no such file" (`.ok()`, `unwrap_or_default()`): true
/// enough of a disk, wrong of a database that drops one connection, where it would save a file
/// without what it held. So a store call that fails is kept here: nothing is written after it
/// (`commit`, `put_proposal`), and the call answers with the store's words, whatever it made of it.
pub(crate) fn call<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            CALLS.with(|c| c.borrow_mut().pop());
        }
    }
    CALLS.with(|c| c.borrow_mut().push(Frame::default()));
    let pop = Pop;
    let out = f();
    let failed = failure();
    drop(pop);
    match failed {
        Some(message) => Err(Error::Io { message }),
        None => out,
    }
}

/// What the call came to write is in the store.
fn written() {
    CALLS.with(|c| {
        if let Some(f) = c.borrow_mut().last_mut() {
            f.written = true;
        }
    });
}

/// A store call failed. Once the call's change is in the store it is no longer the call's failure:
/// the change was written, and saying otherwise would be wrong. So nothing the change needs may be
/// read after it: code that writes more than one thing reads all of it first (`Space::copy_to`).
fn note_failure(e: &Error) {
    CALLS.with(|c| {
        if let Some(f) = c.borrow_mut().last_mut().filter(|f| !f.written) {
            f.failed.get_or_insert_with(|| e.to_string());
        }
    });
}

/// What the store said when a call to it failed, in the `Space` call running on this thread.
pub(crate) fn failure() -> Option<String> {
    CALLS.with(|c| c.borrow().last().and_then(|f| f.failed.clone()))
}

static BOUND: std::sync::LazyLock<Mutex<HashMap<PathBuf, Weak<Binding>>>> = std::sync::LazyLock::new(Default::default);
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Where anchors live: a path below something that is not a folder, so nothing can be made there.
fn base() -> &'static Path {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        #[cfg(unix)]
        {
            PathBuf::from("/dev/null/lorefile-store")
        }
        #[cfg(not(unix))]
        {
            // this program's own file: a path below a file can't be made either
            std::env::current_exe().map(|e| e.join("lorefile-store")).unwrap_or_else(|_| PathBuf::from(r"\\?\NUL\lorefile-store"))
        }
    })
}

/// Bind `store` to a new anchor, named after the `name:` of the manifest given (what an event calls
/// the space).
pub(crate) fn bind(store: Arc<dyn Store>, manifest: Option<&str>) -> Arc<Binding> {
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let named = manifest
        .and_then(|t| serde_yaml::from_str::<serde_yaml::Value>(t).ok())
        .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(crate::spaces::slug))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "space".into());
    let root = base().join(n.to_string()).join(named);
    let b = Arc::new(Binding { root: root.clone(), store });
    BOUND.lock().unwrap_or_else(|e| e.into_inner()).insert(root, Arc::downgrade(&b));
    b
}

/// The store bound to `root`, when `root` is an anchor. A folder's root never is: it is asked
/// nothing but whether it starts like an anchor.
pub(crate) fn binding(root: &Path) -> Option<Arc<Binding>> {
    if !root.starts_with(base()) {
        return None;
    }
    let weak = BOUND.lock().unwrap_or_else(|e| e.into_inner()).get(root).cloned();
    weak.and_then(|w| w.upgrade())
}

/// Whether `root` is a space kept in a store.
pub(crate) fn is_bound(root: &Path) -> bool {
    binding(root).is_some()
}

fn missing(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, what)
}

impl Binding {
    /// A space file's text, by its path inside the space: fenced as a save fences a path (no `..`,
    /// nothing absolute, nothing hidden, a YAML file), so a store is never asked for anything else.
    pub(crate) fn read(&self, rel: &str) -> io::Result<String> {
        let rel = crate::edit::safe_rel_path(rel).map_err(missing)?;
        match self.store.read(&rel) {
            Ok(Some(t)) => Ok(t),
            Ok(None) => Err(missing(format!("{} is not in the store", rel))),
            Err(e) => {
                note_failure(&e);
                Err(io::Error::other(e.to_string()))
            }
        }
    }

    /// The change token, in words when the store can't say it.
    pub(crate) fn version(&self) -> Result<Rev, String> {
        self.store.version().map_err(|e| format!("the store could not say its version: {}", e))
    }
}

/// The text of the file `rel` (a path inside the space) of the space at `root`: the bound store's,
/// or the folder's, read as `std::fs::read_to_string(root.join(rel))` reads it.
pub(crate) fn read(root: &Path, rel: &str) -> io::Result<String> {
    match binding(root) {
        None => std::fs::read_to_string(root.join(rel)),
        Some(b) => b.read(rel),
    }
}

/// The store an absolute path below an anchor belongs to, with the path inside the space: what a
/// caller that joined a file to the space's root (`resolve_in_root`) holds.
fn under(full: &Path) -> Option<(Arc<Binding>, String)> {
    if !full.starts_with(base()) {
        return None;
    }
    full.ancestors().find_map(|a| binding(a).map(|b| (b, full.strip_prefix(a).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default())))
}

/// `std::fs::read_to_string(full)` for a path a caller joined to a space's root: a store's file
/// when the root is an anchor.
pub(crate) fn read_at(full: &Path) -> io::Result<String> {
    match under(full) {
        None => std::fs::read_to_string(full),
        Some((b, rel)) => b.read(&rel),
    }
}

/// `full.is_file()` for a path a caller joined to a space's root: in the store when the root is an
/// anchor.
pub(crate) fn is_file_at(full: &Path) -> bool {
    match under(full) {
        None => full.is_file(),
        Some((b, rel)) => b.read(&rel).is_ok(),
    }
}

/// Whether the space at `root` has the file `rel`: in its store, or as a file in its folder.
pub(crate) fn is_file(root: &Path, rel: &str) -> bool {
    match binding(root) {
        None => root.join(rel).is_file(),
        Some(b) => b.read(rel).is_ok(),
    }
}

/// Whether the space at `root` has a folder `rel` holding something: a file listed under it, in a
/// store; the folder itself, in a folder.
pub(crate) fn is_dir(root: &Path, rel: &str) -> bool {
    match binding(root) {
        None => root.join(rel).is_dir(),
        Some(b) => listed(&b).is_ok_and(|l| l.iter().any(|f| f.starts_with(&format!("{}/", rel.trim_end_matches('/'))))),
    }
}

/// The YAML files of a store, as the loader's walk of a folder finds them: each once, in the walk's
/// order (by name, folder by folder, a folder's files where its name sorts). Only what the walk skips
/// is skipped: a file that is not `.yaml` or `.yml`, or with a part that is hidden or named `data` or
/// `target`. A YAML file listed any other way than a save would spell its path (`/types/order.yaml`,
/// `types\order.yaml`, one with `..`) is an error that names it: a space read without it would answer
/// without its guardrails, and nobody would know.
pub(crate) fn listed(b: &Binding) -> Result<Vec<String>, String> {
    let all = b.store.list().map_err(|e| {
        note_failure(&e);
        format!("the store could not list its files: {}", e)
    })?;
    let mut out: Vec<String> = Vec::new();
    for f in all {
        if !(f.ends_with(".yaml") || f.ends_with(".yml")) {
            continue;
        }
        let odd = |why: &str| format!("the store lists `{}`, which is not how a space's file is named ({}): list it as `types/order.yaml` is written, with `/` between folders and nothing before the first", f, why);
        let parts: Vec<&str> = f.split('/').collect();
        if f.contains(['\\', '\0']) || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
            return Err(odd("an empty part, `.`, `..` or a backslash"));
        }
        if parts.iter().any(|p| p.starts_with('.') || *p == "data" || *p == "target") {
            continue;
        }
        match crate::edit::safe_rel_path(&f) {
            Ok(safe) if safe == f => out.push(f),
            Ok(_) => return Err(odd("a space before or after it")),
            Err(why) => return Err(odd(&why)),
        }
    }
    out.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    out.dedup();
    Ok(out)
}

/// The store's lock `name` (`decide`, `trust`) for the space at `root`; `None` for a folder, whose
/// lock files under `.lorefile/` do it.
pub(crate) fn lock(root: &Path, name: &str) -> Option<Result<LockGuard, String>> {
    let b = binding(root)?;
    Some(b.store.state().lock(name).map_err(|e| e.to_string()))
}

// --- State: proposals and the activity log ---

/// Every proposal's JSON in the store of `root`; `None` for a folder.
pub(crate) fn proposal_texts(root: &Path) -> Option<Vec<String>> {
    let b = binding(root)?;
    Some(b.store.state().proposals().inspect_err(note_failure).unwrap_or_default())
}

/// One proposal's JSON in the store of `root` (`Some(None)`: there is none); `None` for a folder.
pub(crate) fn proposal_text(root: &Path, id: &str) -> Option<Option<String>> {
    let b = binding(root)?;
    Some(b.store.state().proposal(id).inspect_err(note_failure).ok().flatten())
}

/// One proposal's JSON in the store of `root`, an error kept as one (0.4.16): `Ok(None)` there is none. For a store
/// only; a folder's caller reads its file.
pub(crate) fn proposal_text_checked(root: &Path, id: &str) -> Result<Option<String>, String> {
    let Some(b) = binding(root) else { return Ok(None) };
    b.store.state().proposal(id).inspect_err(note_failure).map_err(|e| e.to_string())
}

/// What keeping a proposal in a store came to.
pub(crate) enum Put {
    Kept,
    /// `new` and the id is taken.
    Taken,
    Failed(String),
}

/// Keep a proposal's JSON in the store of `root`; `None` for a folder. Never after a store call that
/// failed: what it would keep may be made from a file that read as missing.
pub(crate) fn put_proposal(root: &Path, id: &str, json: &str, new: bool) -> Option<Put> {
    let b = binding(root)?;
    if let Some(e) = failure() {
        return Some(Put::Failed(e));
    }
    Some(match b.store.state().put_proposal(id, json, new) {
        Ok(()) => {
            // a new proposal waits: saying the call failed would be wrong from here on
            if new {
                written();
            }
            Put::Kept
        }
        Err(Error::Conflict { .. }) if new => Put::Taken,
        Err(e) => {
            note_failure(&e);
            Put::Failed(format!("the store could not keep proposal {}: {}", id, e))
        }
    })
}

/// Add an activity line to the store of `root`: `false` for a folder (the caller writes its file).
pub(crate) fn append_activity(root: &Path, line: &str) -> bool {
    match binding(root) {
        None => false,
        Some(b) => {
            // the log is a convenience, as in a folder: a line the store refused is let go
            let _ = b.store.state().append_activity(line);
            true
        }
    }
}

/// The last `limit` activity lines of the store of `root`, oldest first; `None` for a folder.
pub(crate) fn activity_lines(root: &Path, limit: usize) -> Option<Vec<String>> {
    let b = binding(root)?;
    Some(b.store.state().activity(limit).inspect_err(note_failure).unwrap_or_default())
}

// --- Writing: one commit per save ---

thread_local! {
    /// The revision each store-backed space was read at by the call running on this thread (an
    /// accept reads the space under its decision lock): its save commits against it.
    static EXPECT: std::cell::RefCell<Vec<(PathBuf, Rev)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While it lives, a save into the space at `root` on this thread commits only if the store is
/// still at `rev`.
pub(crate) struct Expecting(PathBuf);

impl Drop for Expecting {
    fn drop(&mut self) {
        EXPECT.with(|e| {
            let mut e = e.borrow_mut();
            if let Some(i) = e.iter().rposition(|(r, _)| *r == self.0) {
                e.remove(i);
            }
        });
    }
}

/// A save into the space at `root` on this thread, while the answer lives, commits only against
/// `rev`; `None` for a folder (or no revision).
pub(crate) fn expecting(root: &Path, rev: Option<&Rev>) -> Option<Expecting> {
    let rev = rev?.clone();
    if !is_bound(root) {
        return None;
    }
    EXPECT.with(|e| e.borrow_mut().push((root.to_path_buf(), rev)));
    Some(Expecting(root.to_path_buf()))
}

/// The revision a save into `root` on this thread must find, when its caller set one.
pub(crate) fn expected(root: &Path) -> Option<Rev> {
    EXPECT.with(|e| e.borrow().iter().rev().find(|(r, _)| r == root).map(|(_, v)| v.clone()))
}

/// What a store said to one save.
pub(crate) enum Committed {
    Done(Rev),
    /// The store moved since the save read it: nothing was written.
    Moved,
    Failed(String),
}

/// Hand one change the save gate made to the store: these files (`None` removes one), only if the
/// store is still at `expect`. Never after a store call that failed (a change made from a file that
/// read as missing would lose what the file holds), and only inside `call`, which knows of one.
pub(crate) fn commit(b: &Binding, change: Commit) -> Committed {
    if CALLS.with(|c| c.borrow().is_empty()) {
        return Committed::Failed("the change was not made inside a call that watches the store".into());
    }
    if let Some(e) = failure() {
        return Committed::Failed(e);
    }
    match b.store.commit(&change) {
        Ok(rev) => {
            written();
            Committed::Done(rev)
        }
        Err(Error::Conflict { .. }) => Committed::Moved,
        Err(e) => Committed::Failed(e.to_string()),
    }
}

/// The sentence a save says when the store moved under it: the page's own words for a space that
/// changed while a person looked.
pub(crate) const MOVED: &str = "The space changed while you were looking (the store has a newer version than the one this change was checked on), so nothing was written. Review it again.";

/// 128-bit FNV-1a over a store's files (path, a zero byte, text, a zero byte), in path order: the
/// change token of `FolderStore` and of a copy's empty target.
fn content_hash(files: &[(String, String)]) -> String {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    let mut h = OFFSET;
    for (path, text) in files {
        for b in path.bytes().chain([0u8]).chain(text.bytes()).chain([0u8]) {
            h ^= b as u128;
            h = h.wrapping_mul(PRIME);
        }
    }
    format!("{:032x}", h)
}

/// The past changes a space brought along when it was loaded from a file or copied (#99): a list to
/// read, newest first, in `.lorefile/earlier.jsonl`. Apart from the activity log, which decides who
/// reviewed what and when: whoever wrote the file could type anything here, so it proves nothing, and
/// it is read within limits.
pub(crate) mod past {
    use std::io::{self, Read};
    use std::path::Path;

    const FILE: &str = "earlier.jsonl";
    /// The most changes kept, and the longest line of one.
    pub const MOST: usize = 10_000;
    pub const LONG: usize = 4096;

    /// One past change, to read: no id, nothing to undo.
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct Change {
        pub at: String,
        pub who: String,
        pub text: String,
        #[serde(default)]
        pub files: Vec<String>,
    }

    /// One line of at most `max` characters, with nothing a terminal or a page would act on.
    pub fn clean(s: &str, max: usize) -> String {
        let acts = |c: char| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        s.chars().map(|c| if acts(c) { ' ' } else { c }).take(max).collect::<String>().trim().to_string()
    }

    /// A change within its limit: its sentence and its files cut, never the line. A date that is none
    /// is left blank.
    pub fn fit(c: Change, limit: usize) -> Change {
        let at = chrono::DateTime::parse_from_rfc3339(c.at.trim()).map(|_| c.at.trim().to_string()).unwrap_or_default();
        let mut c = Change { at, who: clean(&c.who, 120), text: clean(&c.text, 300), files: c.files.iter().take(50).map(|f| clean(f, 200)).collect() };
        while !c.files.is_empty() && serde_json::to_string(&c).map_or(0, |s| s.len()) > limit {
            c.files.pop();
        }
        c
    }

    /// One past change as someone who may not see private definitions may read it: no path under
    /// `private/`, and each private name, today's (`scrub`) and those that were private once (`once`,
    /// `edit::once_private`), as `(private)`.
    pub fn hide(text: &mut String, files: &mut Vec<String>, scrub: &crate::private::Scrub, once: &[String]) {
        let hidden = |t: &str| once.iter().fold(scrub.generated(t), |t, n| without(&t, n));
        *text = hidden(text);
        files.retain(|f| !crate::private::under_private(f));
        files.iter_mut().for_each(|f| *f = hidden(f));
    }

    /// `text` with the whole word `name`, in any case, read as `(private)`.
    fn without(text: &str, name: &str) -> String {
        match regex::Regex::new(&format!(r"(?i)(^|[^\p{{L}}\p{{N}}_]){}($|[^\p{{L}}\p{{N}}_])", regex::escape(name))) {
            // twice: two names side by side share the space between them
            Ok(re) => re.replace_all(&re.replace_all(text, "${1}(private)${2}"), "${1}(private)${2}").into_owned(),
            Err(_) => text.to_string(),
        }
    }

    pub fn read(dir: &Path) -> io::Result<Vec<Change>> {
        crate::spaces::no_link(&dir.join(".lorefile"))?;
        crate::spaces::no_link(&dir.join(".lorefile").join(FILE))?;
        let f = match std::fs::File::open(dir.join(".lorefile").join(FILE)) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        f.take((MOST * (LONG + 1)) as u64).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).lines().take(MOST).filter(|l| l.len() <= LONG).filter_map(|l| serde_json::from_str(l).ok()).map(|c| fit(c, LONG)).collect())
    }

    pub fn write(dir: &Path, list: &[Change]) -> io::Result<()> {
        let mut text = String::new();
        for c in list.iter().take(MOST) {
            text.push_str(&serde_json::to_string(&fit(c.clone(), LONG))?);
            text.push('\n');
        }
        crate::edit::write_beside(&crate::spaces::own_path(dir, FILE)?, text.as_bytes(), crate::edit::Perms::New)
    }
}

/// A folder as a store (`FolderStore`'s methods): its YAML files, its history when the folder is its
/// own repository, its `.lorefile/`. `Space::open` never reads a folder through these: it reads it as
/// `Space::load` does. They serve an app that calls a `FolderStore` itself or wraps one.
pub(crate) mod folder {
    use super::*;
    use crate::HistoryEntry;

    fn refused(message: String) -> Error {
        Error::Refused { message }
    }

    /// A space file's text, fenced as a save fences a path, symbolic links included.
    pub(crate) fn read(dir: &Path, path: &str) -> Result<Option<String>, Error> {
        let rel = crate::edit::safe_rel_path(path).map_err(refused)?;
        let full = crate::edit::resolve_in_root(dir, &rel).map_err(refused)?;
        match std::fs::read_to_string(&full) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Io { message: format!("reading {}: {}", rel, e) }),
        }
    }

    /// The YAML files the loader reads in the folder, as it walks it, with `/` between folders.
    pub(crate) fn list(dir: &Path) -> Result<Vec<String>, Error> {
        let root = dir.canonicalize().map_err(|e| Error::Io { message: format!("{}: {}", dir.display(), e) })?;
        let mut out = Vec::new();
        for entry in walkdir::WalkDir::new(&root).sort_by_file_name().into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(name == "data" || name.starts_with('.') || name == "target")
        }) {
            let entry = entry.map_err(|e| Error::Io { message: e.to_string() })?;
            let ext = entry.path().extension().and_then(|e| e.to_str()).unwrap_or("");
            if entry.file_type().is_file() && (ext == "yaml" || ext == "yml") {
                out.push(entry.path().strip_prefix(&root).unwrap_or(entry.path()).to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(out)
    }

    /// Every YAML file with its text, in the walk's order.
    fn texts(dir: &Path) -> Result<Vec<(String, String)>, Error> {
        list(dir)?.into_iter().map(|rel| read(dir, &rel).map(|t| (rel, t.unwrap_or_default()))).collect()
    }

    /// The change token: a hash of every YAML file's path and text (never of a time, which two
    /// saves in one tick can share).
    pub(crate) fn version(dir: &Path) -> Result<Rev, Error> {
        Ok(Rev::new(content_hash(&texts(dir)?)))
    }

    /// One change the save gate made: written while the folder's `writing` mark is up, so a reader
    /// in another process reads it whole, and committed when the folder is its own repository. Only
    /// while the folder is still at the change's version, under the folder's own commit lock.
    pub(crate) fn commit(dir: &Path, change: &crate::Commit) -> Result<Rev, Error> {
        let _one = crate::edit::SpaceLock::take(dir, "commit.lock").map_err(refused)?;
        if &version(dir)? != change.expect() {
            return Err(Error::Conflict { message: format!("{} changed since this change was checked", dir.display()) });
        }
        for (path, _) in change.files() {
            let rel = crate::edit::safe_rel_path(path).map_err(refused)?;
            crate::edit::resolve_in_root(dir, &rel).map_err(refused)?;
        }
        crate::edit::write_change(dir, change.files(), change.message(), change.author(), change.accepted_by()).map_err(|message| Error::Io { message })?;
        version(dir)
    }

    /// The folder's history, as the page's History lists it: its own line, newest first.
    pub(crate) fn history(dir: &Path, path: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        match crate::edit::home(dir, dir) {
            // git that did not answer is said by `git_log`, below
            crate::edit::Home::Own(_) | crate::edit::Home::Unknown => {}
            // a repository that is there and can't be read is not a folder without history (lane F)
            crate::edit::Home::Unreadable(message) => return Err(Error::Io { message }),
            _ => return Ok(Vec::new()),
        }
        let log = crate::edit::git_log(dir, limit, path).map_err(|message| Error::Io { message })?;
        let s = |c: &serde_json::Value, k: &str| c[k].as_str().unwrap_or("").to_string();
        Ok(log["commits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| HistoryEntry::new(&s(c, "short"), &s(c, "at"), &s(c, "author"), &s(c, "message"), c["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect()))
            .collect())
    }

    fn proposals_dir(dir: &Path) -> PathBuf {
        dir.join(".lorefile").join("proposals")
    }

    /// A proposal id as a file name: no folder, nothing hidden, no drive (`C:x` on Windows).
    fn id_ok(id: &str) -> Result<&str, Error> {
        if id.is_empty() || id.contains(['/', '\\', '\0', ':']) || id.starts_with('.') {
            return Err(refused(format!("`{}` is not a proposal id", id)));
        }
        Ok(id)
    }

    pub(crate) fn proposals(dir: &Path) -> Result<Vec<String>, Error> {
        let mut all: Vec<String> = match std::fs::read_dir(proposals_dir(dir)) {
            Ok(rd) => rd.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| crate::spaces::read_own(dir, &format!("proposals/{}", e.file_name().to_string_lossy())).ok()).collect(),
            Err(_) => Vec::new(),
        };
        // the settled ones that moved out of the way (0.4.24), each whole; a card in proposals/ counts first
        let moved = crate::proposals::settled::texts(dir);
        if !moved.is_empty() {
            let here: std::collections::HashSet<String> = all.iter().filter_map(|t| serde_json::from_str::<serde_json::Value>(t).ok()).filter_map(|j| j["id"].as_str().map(str::to_string)).collect();
            all.extend(moved.into_iter().filter(|(id, _)| !here.contains(id)).map(|(_, t)| t));
        }
        Ok(all)
    }

    pub(crate) fn proposal(dir: &Path, id: &str) -> Result<Option<String>, Error> {
        let rel = format!("proposals/{}.json", id_ok(id)?);
        Ok(match crate::spaces::read_own(dir, &rel) {
            Ok(t) => Some(t),
            // settled and moved out of the way (0.4.24)
            Err(e) if e.kind() == io::ErrorKind::NotFound && crate::proposals::plain_id(id) => crate::proposals::settled::text(dir, id),
            Err(_) => None,
        })
    }

    pub(crate) fn put_proposal(dir: &Path, id: &str, json: &str, new: bool) -> Result<(), Error> {
        let path = crate::spaces::own_path(dir, &format!("proposals/{}.json", id_ok(id)?)).map_err(|e| Error::Io { message: e.to_string() })?;
        let d = proposals_dir(dir);
        std::fs::create_dir_all(&d).map_err(|e| Error::Io { message: format!("creating {}: {}", d.display(), e) })?;
        if new {
            // a settled one keeps its id (0.4.24)
            if crate::proposals::plain_id(id) && crate::proposals::settled::names(dir, id) {
                return Err(Error::Conflict { message: format!("there is a proposal {} already", id) });
            }
            return match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => std::io::Write::write_all(&mut f, json.as_bytes()).map_err(|e| Error::Io { message: format!("writing {}: {}", path.display(), e) }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(Error::Conflict { message: format!("there is a proposal {} already", id) }),
                Err(e) => Err(Error::Io { message: format!("creating {}: {}", path.display(), e) }),
            };
        }
        std::fs::write(&path, json).map_err(|e| Error::Io { message: format!("writing {}: {}", path.display(), e) })
    }

    pub(crate) fn append_activity(dir: &Path, line: &str) -> Result<(), Error> {
        let path = crate::spaces::own_path(dir, "activity.jsonl").map_err(|e| Error::Io { message: e.to_string() })?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| Error::Io { message: format!("{}: {}", path.display(), e) })?;
        std::io::Write::write_all(&mut f, format!("{}\n", line.trim_end()).as_bytes()).map_err(|e| Error::Io { message: e.to_string() })
    }

    pub(crate) fn activity(dir: &Path, limit: usize) -> Result<Vec<String>, Error> {
        let text = crate::spaces::read_own(dir, "activity.jsonl").unwrap_or_default();
        let lines: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
        Ok(lines[lines.len().saturating_sub(limit)..].to_vec())
    }

    /// The past changes the folder's space brought along (`past`).
    pub(crate) fn earlier(dir: &Path) -> Result<Vec<HistoryEntry>, Error> {
        let list = past::read(dir).map_err(|e| Error::Io { message: format!("reading the past changes it came with: {}", e) })?;
        Ok(list.into_iter().map(|c| HistoryEntry::new("", &c.at, &c.who, &c.text, c.files)).collect())
    }

    pub(crate) fn put_earlier(dir: &Path, changes: &[HistoryEntry]) -> Result<(), Error> {
        let list: Vec<past::Change> = changes.iter().map(|e| past::Change { at: e.at.clone(), who: e.author.clone(), text: e.summary.clone(), files: e.files.clone() }).collect();
        past::write(dir, &list).map_err(|e| Error::Io { message: format!("keeping the past changes: {}", e) })
    }

    /// The folder's own lock file of this name (`decide.lock`, `trust.lock`), as the page takes it.
    pub(crate) fn lock(dir: &Path, name: &str) -> Result<LockGuard, Error> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(refused(format!("`{}` is not a lock name", name)));
        }
        let held = crate::edit::SpaceLock::take(dir, &format!("{}.lock", name)).map_err(refused)?;
        Ok(LockGuard::new(move || drop(held)))
    }
}

/// `MemoryStore`'s insides.
pub(crate) mod memory {
    use super::*;
    use crate::HistoryEntry;
    use std::collections::{BTreeMap, HashSet};
    use std::sync::Condvar;

    #[derive(Debug, Default)]
    pub(crate) struct Mem {
        pub files: BTreeMap<String, String>,
        pub version: u64,
        pub proposals: BTreeMap<String, String>,
        pub activity: Vec<String>,
        pub earlier: Vec<HistoryEntry>,
        /// Each commit, oldest first: its number, when, who, its summary and its files.
        log: Vec<HistoryEntry>,
    }

    impl Mem {
        /// One change, whole, only while the store is still at its version.
        pub(crate) fn commit(&mut self, change: &crate::Commit) -> Result<Rev, Error> {
            if change.expect().as_str() != self.version.to_string() {
                return Err(Error::Conflict { message: format!("the store is at version {}, not {}", self.version, change.expect().as_str()) });
            }
            for (path, text) in change.files() {
                match text {
                    Some(t) => {
                        self.files.insert(path.clone(), t.clone());
                    }
                    None => {
                        self.files.remove(path);
                    }
                }
            }
            self.version += 1;
            let author = match change.accepted_by() {
                Some(by) => format!("{} (accepted by {})", change.author(), by),
                None => change.author().to_string(),
            };
            self.log.push(HistoryEntry::new(&self.version.to_string(), change.at(), &author, change.summary(), change.files().iter().map(|(f, _)| f.clone()).collect()));
            Ok(Rev::new(self.version.to_string()))
        }

        pub(crate) fn history(&self, path: Option<&str>, limit: usize) -> Vec<HistoryEntry> {
            self.log.iter().rev().filter(|e| path.is_none_or(|p| e.files.iter().any(|f| f == p))).take(limit).cloned().collect()
        }
    }

    /// Named locks: a name is held by one guard at a time; another waits, up to 15 seconds.
    #[derive(Debug, Default, Clone)]
    pub(crate) struct Locks(Arc<(Mutex<HashSet<String>>, Condvar)>);

    impl Locks {
        pub(crate) fn take(&self, name: &str) -> Result<LockGuard, Error> {
            let (held, freed) = &*self.0;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            let mut h = held.lock().unwrap_or_else(|e| e.into_inner());
            while h.contains(name) {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return Err(Error::Refused { message: format!("the store's {} lock is still held; try again in a moment", name) });
                }
                h = freed.wait_timeout(h, left).unwrap_or_else(|e| e.into_inner()).0;
            }
            h.insert(name.to_string());
            let (me, name) = (self.0.clone(), name.to_string());
            Ok(LockGuard::new(move || {
                let (held, freed) = &*me;
                held.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
                freed.notify_all();
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An anchor is a path nothing can be made at, and it is bound only while its store's space is
    /// alive.
    #[test]
    fn an_anchor_can_never_be_a_folder_and_goes_with_its_space() {
        let store: Arc<dyn Store> = Arc::new(crate::MemoryStore::new().with_file("ontology.yaml", "name: Acme Shop\nformat: 5\n"));
        let b = bind(store, Some("name: Acme Shop\n"));
        assert!(b.root.ends_with("acme-shop"), "{}", b.root.display());
        assert!(is_bound(&b.root));
        assert!(std::fs::create_dir_all(b.root.join(".lorefile")).is_err(), "a write that missed the store fails");
        assert!(std::fs::write(b.root.join("x.yaml"), "x").is_err());
        assert_eq!(read(&b.root, "ontology.yaml").unwrap(), "name: Acme Shop\nformat: 5\n");
        assert!(read(&b.root, "../ontology.yaml").is_err(), "a path is fenced before the store is asked");
        let root = b.root.clone();
        drop(b);
        assert!(!is_bound(&root), "unbound with its last space");
        assert!(!is_bound(Path::new("/tmp/shop")), "a folder is never bound");
    }

    /// A folder behind a store of another type, so `Space::open` takes the store's way.
    struct Wrapped(crate::FolderStore);

    impl Store for Wrapped {
        fn read(&self, path: &str) -> Result<Option<String>, Error> {
            self.0.read(path)
        }
        fn list(&self) -> Result<Vec<String>, Error> {
            self.0.list()
        }
        fn version(&self) -> Result<Rev, Error> {
            self.0.version()
        }
        fn commit(&self, change: &Commit) -> Result<Rev, Error> {
            self.0.commit(change)
        }
        fn state(&self) -> &dyn crate::StateStore {
            self.0.state()
        }
    }

    /// `FolderStore::commit`, as any store's: the change written into the folder and committed to
    /// its own history (the agent as author, the person as committer), seen by `Space::history`; a
    /// commit made against an older version writes nothing.
    #[test]
    fn a_folder_store_commits_into_the_folders_own_history() {
        if crate::history::available() != Some(true) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lorefile-store-history-{}", std::process::id())).join("shop");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
        let dir = crate::edit::canon(&dir);
        assert_eq!(crate::edit::init_space(&dir, &dir, "person via CLI"), "on");
        let space = crate::Space::open(Arc::new(Wrapped(crate::FolderStore::new(&dir).unwrap()))).unwrap();
        let op = serde_json::json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." });
        space.propose(&crate::Change::ops([op]), &crate::Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
        let w = space.proposals().unwrap().remove(0);
        let accepted = space.accept(&w, &crate::Decider::person("Sam")).unwrap();
        assert!(accepted.written && std::fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("purchase"));
        let history = crate::Space::load(&dir).unwrap().history(10).unwrap();
        assert_eq!(history.len(), 2, "{:?}", history);
        assert_eq!(history[0].author, "agent via library (shop-assistant)");
        assert!(history[0].files.contains(&"glossary.yaml".to_string()), "{:?}", history[0]);
        assert_eq!(space.history(10).unwrap(), Vec::new(), "the wrapper keeps no history of its own");
        // a change compiled on an older version is refused, and nothing is written
        let stale = Commit::made(vec![("types/order.yaml".into(), Some("entity: Order\n".into()))], "agent via test", None, "s".into(), "s".into(), Rev::new("old"));
        assert!(matches!(crate::FolderStore::new(&dir).unwrap().commit(&stale), Err(Error::Conflict { .. })));
        assert!(std::fs::read_to_string(dir.join("types/order.yaml")).unwrap().contains("One checkout."));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// Git is never asked about a space kept in a store, by lane F's question before a save no more
    /// than by any other: not once, through an open, a proposal, an accept, a listing and a copy.
    #[test]
    fn git_is_never_asked_about_a_store() {
        let shop = |m: crate::MemoryStore| m.with_file("ontology.yaml", "name: shop\nformat: 5\n").with_file("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n");
        let space = crate::Space::open(Arc::new(shop(crate::MemoryStore::new()))).unwrap();
        let root = space.dir().to_path_buf();
        assert_eq!(crate::edit::commit_refused(&root, &[root.join("glossary.yaml"), root.join("private/a.yaml")], true), None);
        let op = serde_json::json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "A word." });
        space.propose(&crate::Change::ops([op]), &crate::Note::new("r")).unwrap();
        assert!(space.accept(&space.proposals().unwrap()[0], &crate::Decider::person("Sam")).unwrap().written);
        space.history(5).unwrap();
        let copy = space.copy_to(Arc::new(crate::MemoryStore::new()), &crate::Decider::person("Sam")).unwrap();
        for r in [root.as_path(), copy.dir()] {
            assert_eq!(crate::history::root_asks(r), 0, "{}", r.display());
        }
    }

    /// A folder whose history can't commit a file (a git filter is meant to change it, 0.4.6 lane F)
    /// is refused before anything is written, by `copy_to` into it and by a commit of `FolderStore`
    /// alike; without the filter the same copy goes in as one commit.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_filtered_file_stops_a_copy_and_a_folder_stores_commit_before_they_write() {
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let top = std::env::temp_dir().join(format!("lorefile-store-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let repo = |name: &str, attributes: &str| {
            let d = top.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(".gitattributes"), attributes).unwrap();
            let d = crate::edit::canon(&d);
            assert_eq!(crate::edit::init_space(&d, &d, "person via CLI"), "on");
            d
        };
        let yaml = |d: &Path| folder::list(d).unwrap();
        let commits = |d: &Path| crate::edit::git_log(d, 50, None).unwrap()["total"].as_u64().unwrap();
        let source = crate::Space::open(Arc::new(
            crate::MemoryStore::new()
                .with_file("ontology.yaml", "name: shop\nformat: 5\n")
                .with_file("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n")
                .with_file("glossary.yaml", "terms:\n  - term: basket\n    means: Order\n    description: A word.\n"),
        ))
        .unwrap();
        let word = |t: &str| crate::Change::ops([serde_json::json!({ "op": "add_term", "term": t, "means": "Order", "description": "A word." })]);
        source.propose(&word("cart"), &crate::Note::new("r")).unwrap();
        let sam = crate::Decider::person("Sam");

        let sealed = repo("sealed", "glossary.yaml filter=sealed\n");
        let was = commits(&sealed);
        match source.copy_to(Arc::new(crate::FolderStore::new(&sealed).unwrap()), &sam) {
            Err(Error::Refused { message }) => assert!(message.contains("glossary.yaml is set to go through a git filter"), "{}", message),
            other => panic!("{:?}", other.map(|_| ())),
        }
        assert!(yaml(&sealed).is_empty() && folder::proposals(&sealed).unwrap().is_empty(), "{:?}", yaml(&sealed));
        assert_eq!(commits(&sealed), was);

        let open = repo("open", "\n");
        let was = commits(&open);
        source.copy_to(Arc::new(crate::FolderStore::new(&open).unwrap()), &sam).unwrap();
        assert_eq!((yaml(&open).len(), commits(&open)), (3, was + 1));

        // sealed later, and written through a store that wraps the folder
        std::fs::write(open.join(".gitattributes"), "glossary.yaml filter=sealed\n").unwrap();
        crate::edit::git_commit_all(&open, "Seal the glossary").unwrap();
        let (was, text) = (commits(&open), std::fs::read_to_string(open.join("glossary.yaml")).unwrap());
        let space = crate::Space::open(Arc::new(Wrapped(crate::FolderStore::new(&open).unwrap()))).unwrap();
        let said = space.accept(&space.proposals().unwrap()[0], &sam).unwrap_err().to_string();
        assert!(said.contains("is set to go through a git filter"), "{}", said);
        assert_eq!((std::fs::read_to_string(open.join("glossary.yaml")).unwrap(), commits(&open)), (text, was));
        assert!(!open.join("trust.yaml").exists(), "nor the grade");
        assert_eq!(space.proposals().unwrap().len(), 1, "it still waits");
        let _ = std::fs::remove_dir_all(&top);
    }

    /// A repository that is there and can't be read is said by `Space::history`, never an empty list.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn history_says_why_a_repository_can_not_be_read() {
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let d = std::env::temp_dir().join(format!("lorefile-store-unreadable-{}", std::process::id())).join("shop");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
        assert_eq!(crate::Space::load(&d).unwrap().history(5).unwrap(), Vec::new(), "no repository: nothing to list");
        for f in ["objects", "refs/heads"] {
            std::fs::create_dir_all(d.join(".git").join(f)).unwrap();
        }
        std::fs::write(d.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(d.join(".git/config"), "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tobjectformat = sha256\n").unwrap();
        let said = crate::Space::load(&d).unwrap().history(5).unwrap_err().to_string();
        assert!(said.contains("History is off"), "{}", said);
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    /// The store's files are read in the order a folder's walk reads them, with what the walk
    /// skips left out.
    #[test]
    fn a_store_is_listed_as_a_folder_is_walked() {
        let store = || crate::MemoryStore::new()
            .with_file("types/order.yaml", "x")
            .with_file("glossary.yaml", "x")
            .with_file("a.yaml", "x")
            .with_file("a/b.yaml", "x")
            .with_file("ontology.yaml", "x")
            .with_file("data/rows.yaml", "x")
            .with_file("types/.hidden.yaml", "x")
            .with_file("notes.md", "x");
        let b = bind(Arc::new(store()), None);
        assert_eq!(listed(&b).unwrap(), ["a/b.yaml", "a.yaml", "glossary.yaml", "ontology.yaml", "types/order.yaml"]);
        // a file the walk would read, under a name it would never give: said, never left out
        for odd in ["../up.yaml", "/abs.yaml", "types//a.yaml", "types\\a.yaml", "./a.yaml", " a.yaml", "~a.yaml"] {
            let b = bind(Arc::new(store().with_file(odd, "x")), None);
            assert!(listed(&b).unwrap_err().contains(&format!("`{}`", odd)), "{:?}", odd);
        }
    }
}
