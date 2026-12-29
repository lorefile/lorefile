//! Spaces: one server, many ontologies. A "space" is one ontology folder.
//!
//! * Pointed at a folder that has an `ontology.yaml`, the server has one space
//!   (the old behaviour).
//! * Pointed at any other folder, every sub-folder with an `ontology.yaml` is a
//!   space: `spaces/acme/`, `spaces/brand-two/`. New spaces are created there.
//! * The examples and packs compiled into the binary are shipped spaces: their
//!   ids start with `@` (`@supply-chain`, `@meta-ads`), they are read-only, and
//!   they are written out under `<root>/.lorefile/examples/` at start-up so the
//!   loader and DuckDB can read them like any folder.
//! * Large examples a person added (`lorefile examples add`, `crate::examples`) sit beside them in
//!   `<root>/.lorefile/examples/<id>/` and are listed the same way, read-only, as `@<id>`.

use crate::data::DataLayer;
#[cfg(feature = "duckdb")]
use crate::duck::Db;
use crate::load_ontology;
use crate::ontology::Ontology;
use crate::validate::Report;
use anyhow::{anyhow, bail, Context, Result};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(feature = "duckdb")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

mod builtin {
    include!(concat!(env!("OUT_DIR"), "/builtin.rs"));
}

/// Files `lorefile init` writes, also the "starter" choice for a new space.
pub const STARTER: [(&str, &str); 5] = [
    ("ontology.yaml", include_str!("starter/ontology.yaml")),
    ("glossary.yaml", include_str!("starter/glossary.yaml")),
    ("types/customer.yaml", include_str!("starter/types/customer.yaml")),
    ("constraints/basics.yaml", include_str!("starter/constraints/basics.yaml")),
    ("actions/close_account.yaml", include_str!("starter/actions/close_account.yaml")),
];

#[derive(Debug, Clone, Serialize)]
pub struct Space {
    /// URL- and tool-safe id: the folder name, or `@name` for a shipped one.
    pub id: String,
    /// Shown in the picker: the folder name until the manifest is read.
    pub name: String,
    pub dir: PathBuf,
    /// Shipped inside the binary; always read-only.
    pub builtin: bool,
    /// `space` (yours), `example` or `pack`.
    pub group: String,
    /// A large example downloaded on request (`lorefile examples add`), not inside the binary.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub downloaded: bool,
    /// The picker's line when the space does not load (title, the error), kept until it changes
    /// or the server looks again. A space that loads has its line on its `Loaded`.
    #[serde(flatten)]
    pub stats: Option<Json>,
    /// Set when the space was just created: `on`, or why history is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
}

impl Space {
    /// Written out by this binary (an example or a pack), not one a person added.
    fn shipped(&self) -> bool {
        self.builtin && !self.downloaded
    }
}

/// One compiled space plus its DuckDB, when that feature is on. Requests share it as an
/// `Arc` and read it with no lock held; a save makes a new one (`Writer`), never changes this.
pub struct Loaded {
    pub dir: PathBuf,
    pub ont: Ontology,
    pub report: Report,
    /// What the YAML files looked like when this was loaded (count, bytes, a mix of every file's
    /// path, size and time), over `watch`.
    pub fp: Fingerprint,
    /// The same without each folder's `private/` files: what an HTTP session of a caller who may
    /// not see private definitions compares (#61), so a change only there tells it nothing.
    pub shown: Fingerprint,
    /// The folders this state was read from: the space's own first, then each sibling space it
    /// uses (`compose::base_dirs`). A change to a YAML file in any of them is a change to it.
    pub watch: Vec<PathBuf>,
    /// For a space kept in a store (#72): the store, bound to `dir` while this state is alive, and
    /// the version every file was read at. `fp` and `shown` are made from that version.
    pub store: Option<(Arc<crate::store::Binding>, crate::Rev)>,
    /// The space's DuckDB, opened by the first request that asks a question of the rows (not
    /// when the space loads: a load, or the reload after a save, opens no database nobody uses).
    #[cfg(feature = "duckdb")]
    db: OnceLock<Arc<Db>>,
    /// Opening DuckDB failed once (and said so): each request after opens its own.
    #[cfg(feature = "duckdb")]
    db_failed: AtomicBool,
    with_db: bool,
    /// The picker's line (title, counts, validity) and the owner names, worked out once for
    /// this state of the space: a save or a change on disk makes a new `Loaded`.
    stats: OnceLock<Json>,
    owners: OnceLock<Vec<String>>,
    /// What is private in this state of the space, the space as a caller who may not see it reads
    /// it (with a DuckDB of its own, so the SQL door holds no private view), and the last guard on
    /// that caller's answers (format 5 spec, B5): worked out the first time an agent asks.
    private: OnceLock<crate::private::PrivateSet>,
    public: OnceLock<Option<Box<Loaded>>>,
    scrub: OnceLock<crate::private::Scrub>,
}

impl Loaded {
    pub fn open(dir: &Path, with_db: bool) -> Result<Loaded> {
        if let Some(b) = crate::store::binding(dir) {
            return Loaded::open_store(b, with_db);
        }
        // a save in another process writes many files: read them all from before it or all from
        // after it (readiness WP 10). Wait while one is writing; read again if one wrote meanwhile.
        for attempt in 0..4 {
            crate::edit::wait_for_writes(dir);
            // the files as they were before reading them: a change made while they are read is seen
            // next time. The spaces it uses are inside both fingerprints (a base edited mid-load too).
            let watch = watch_dirs(dir);
            let fp = fingerprints(&watch);
            let (ont, report) = load_ontology(dir)?;
            if attempt < 3 && (crate::edit::being_written(dir) || fingerprint_all(&watch) != fp.0) {
                continue;
            }
            return Ok(Loaded::of(dir, ont, report, fp, watch, with_db));
        }
        unreachable!("the last attempt always returns")
    }

    /// A space kept in a store (#72): every file read at one version (the version asked before and
    /// after; read again when a save landed in between), or an error, never half of two versions.
    fn open_store(b: Arc<crate::store::Binding>, with_db: bool) -> Result<Loaded> {
        for _ in 0..4 {
            let before = b.version().map_err(anyhow::Error::msg)?;
            let (ont, report) = load_ontology(&b.root)?;
            let after = b.version().map_err(anyhow::Error::msg)?;
            if after != before {
                continue;
            }
            let fp = rev_print(&before);
            let mut l = Loaded::of(&b.root, ont, report, (fp, fp), vec![b.root.clone()], with_db);
            l.store = Some((b, before));
            return Ok(l);
        }
        anyhow::bail!("the store changed each of the 4 times the space was read, so it was never read whole; try again in a moment")
    }

    fn of(dir: &Path, ont: Ontology, report: Report, (fp, shown): (Fingerprint, Fingerprint), watch: Vec<PathBuf>, with_db: bool) -> Loaded {
        Loaded {
            dir: dir.to_path_buf(),
            fp,
            shown,
            watch,
            store: None,
            ont,
            report,
            #[cfg(feature = "duckdb")]
            db: OnceLock::new(),
            #[cfg(feature = "duckdb")]
            db_failed: AtomicBool::new(false),
            with_db,
            stats: OnceLock::new(),
            owners: OnceLock::new(),
            private: OnceLock::new(),
            public: OnceLock::new(),
            scrub: OnceLock::new(),
        }
    }

    /// Every private definition of this state of the space (format 5 spec, part B).
    pub fn private_set(&self) -> &crate::private::PrivateSet {
        self.private.get_or_init(|| crate::private::PrivateSet::of(&self.ont))
    }

    /// The space as a caller who may not see private definitions reads it, with its own data
    /// layer; `None` when nothing in it is private (then every caller reads the space itself).
    pub fn public(&self) -> Option<&Loaded> {
        self.public
            .get_or_init(|| {
                let set = self.private_set();
                if set.is_empty() {
                    return None;
                }
                let ont = crate::private::public_view(&self.ont, set);
                let mut l = Loaded::of(&self.dir, ont, Report::default(), (self.fp, self.shown), self.watch.clone(), self.with_db);
                l.store = self.store.clone();
                Some(Box::new(l))
            })
            .as_deref()
    }

    /// This state read with `also` private too (a named release, 0.4.23: main's private set joined to the
    /// release's own), before its public view or last guard is first built.
    pub fn with_private_too(self, also: &crate::private::PrivateSet) -> Loaded {
        let mut set = crate::private::PrivateSet::of(&self.ont);
        set.join(also);
        let _ = self.private.set(set);
        self
    }

    /// The last guard on an answer for a caller who may not see private definitions.
    pub fn scrub(&self) -> &crate::private::Scrub {
        self.scrub.get_or_init(|| crate::private::Scrub::new(&self.ont, self.private_set()))
    }

    /// A person's draft laid over the space (`crate::branch`): what they see until Publish.
    /// `fp` is the space's with the draft's tip mixed in, so whatever caches by it sees each save.
    pub fn overlay(&self, ont: Ontology, report: Report, fp: Fingerprint) -> Loaded {
        let mut l = Loaded::of(&self.dir, ont, report, (fp, fp), self.watch.clone(), self.with_db);
        l.store = self.store.clone();
        l
    }

    /// The store's version now, for a space kept in one (#72): `None` for a folder, and an error in
    /// words when the store can't say it.
    pub fn store_version(&self) -> Option<std::result::Result<crate::Rev, String>> {
        self.store.as_ref().map(|(b, _)| b.version())
    }

    /// The fingerprint a caller compares (#61): every file for one who may see private
    /// definitions, `shown` for one who may not.
    pub fn print(&self, private: bool) -> Fingerprint {
        if private { self.fp } else { self.shown }
    }

    pub fn data(&self) -> DataLayer<'_> {
        #[cfg(feature = "duckdb")]
        if self.with_db {
            if let Some(db) = self.db.get() {
                return DataLayer::with_db(&self.ont, db.clone());
            }
            if !self.db_failed.load(Ordering::Relaxed) {
                return DataLayer::sharing(&self.ont, crate::data::Shared { db: &self.db, failed: &self.db_failed, dir: &self.dir });
            }
        }
        DataLayer::new(&self.ont)
    }

    /// After a written save: the space its check compiled (`Outcome::state`) as the new state,
    /// which is what reading the files again would give; with none, the files read again.
    fn saved(&self, saved: Option<crate::edit::Kept>) -> Result<Loaded> {
        let Some(kept) = saved else { return Loaded::open(&self.dir, self.with_db) };
        // a store's new version is the store's to say: read it again through the store
        if self.store.is_some() {
            return Loaded::open(&self.dir, self.with_db);
        }
        let (ont, report) = *kept.0;
        // a save may have changed `uses:`: the folders are worked out again
        let watch = watch_dirs(&self.dir);
        let fp = fingerprints(&watch);
        Ok(Loaded::of(&self.dir, ont, report, fp, watch, self.with_db))
    }

    /// The picker's line for this space: title, description, counts and validity.
    pub fn stats(&self) -> &Json {
        self.stats.get_or_init(|| stats_json(&self.ont, &self.report))
    }

    /// The people its owner fields and grades name (never agents): the page's owner picker
    /// suggests them in the other spaces.
    pub fn owners(&self) -> &[String] {
        self.owners.get_or_init(|| owner_names(&self.ont))
    }
}

/// One space's place in the registry: the state requests share, and the one-writer-at-a-time lock.
///
/// The registry's own lock is held only to find a space's slot. A request then takes the space
/// out as an `Arc` (`read`) and works on it with no lock held, git included, so a slow request
/// never holds up another one or another space. A save takes the slot for writing (`write`): one
/// writer per space at a time, and while it works readers go on with the space as it was until
/// the save publishes the new state.
pub struct Slot {
    dir: PathBuf,
    with_db: bool,
    /// A shipped example's or pack's name: its folder is put back as shipped before each read (`put_out`).
    shipped: Option<String>,
    kept: Mutex<Option<Arc<Loaded>>>,
    one: Mutex<()>,
    /// Told each time a new state replaces the kept one (`Registry::on_change`).
    changed: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// What a registry tells, with a space's id, each time a new state of that space replaces the
/// one kept: a read that found its files changed, or a save. Never for a space's first read, nor
/// for a read that found nothing new. A server's notification streams wake on it (#61).
pub type OnChange = Arc<dyn Fn(&str) + Send + Sync>;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Slot {
    fn new(dir: &Path, with_db: bool, shipped: Option<String>, changed: Option<Arc<dyn Fn() + Send + Sync>>) -> Slot {
        Slot { dir: dir.to_path_buf(), with_db, shipped, kept: Mutex::new(None), one: Mutex::new(()), changed }
    }

    /// The state as last read or saved, if there is one; nothing is read.
    pub fn kept(&self) -> Option<Arc<Loaded>> {
        locked(&self.kept).clone()
    }

    fn publish(&self, l: Loaded) -> Arc<Loaded> {
        let a = Arc::new(l);
        let had = locked(&self.kept).replace(a.clone()).is_some();
        // a first read is no change
        if let (true, Some(f)) = (had, &self.changed) {
            f();
        }
        a
    }

    /// Read the files again with the writer's lock held (`_one`), unless what is kept already
    /// matches them. A failed read keeps the old state, as a reload always has.
    fn reread(&self, _one: &MutexGuard<'_, ()>) -> Result<(Arc<Loaded>, bool)> {
        let kept = self.kept();
        if let Some(l) = &kept {
            if l.fp == fingerprint_all(&l.watch) {
                return Ok((l.clone(), false));
            }
        }
        let as_shipped = match (&self.shipped, self.dir.parent()) {
            (Some(name), Some(dest)) => put_out(dest, &[name]),
            _ => Ok(()),
        };
        match (as_shipped.and_then(|_| Loaded::open(&self.dir, self.with_db)), kept) {
            (Ok(l), was) => {
                let a = self.publish(l);
                // a state kept before and the files moved on: changed outside (this slot's own saves
                // publish through `Writer`, so a reread never finds them); a first read is no change
                if was.is_some() {
                    crate::events::emit(&self.dir, crate::events::outside()); // event: no activity line (an edit outside Lorefile, noticed)
                }
                Ok((a, true))
            }
            (Err(e), None) => Err(e),
            (Err(e), Some(old)) => {
                crate::notice(&format!("warn  reload of {} failed: {:#}", self.dir.display(), e));
                Ok((old, false))
            }
        }
    }

    /// The space as its files are now, to read: what is kept when nothing changed on disk since,
    /// else read again (`true`: it was). While a save is under way, the space as it was until the
    /// save lands, never a half-written folder.
    pub fn read(&self) -> Result<(Arc<Loaded>, bool)> {
        let kept = self.kept();
        if let Some(l) = &kept {
            if l.fp == fingerprint_all(&l.watch) {
                return Ok((l.clone(), false));
            }
        }
        let one = match (self.one.try_lock(), kept) {
            (Ok(g), _) => g,
            (Err(TryLockError::Poisoned(p)), _) => p.into_inner(),
            (Err(TryLockError::WouldBlock), Some(l)) => return Ok((l, false)),
            // never read yet: wait for whoever is reading it, then use what they read
            (Err(TryLockError::WouldBlock), None) => locked(&self.one),
        };
        self.reread(&one)
    }

    /// The space taken for writing: one writer per space at a time, on the state as the files are now.
    pub fn write(&self) -> Result<Writer<'_>> {
        let one = locked(&self.one);
        let (st, _) = self.reread(&one)?;
        Ok(Writer { slot: self, _one: one, st })
    }
}

/// A space taken for writing (`Slot::write`). It reads like the `Loaded` it holds; a save or a
/// reload publishes a new state for the requests after, and readers that started before keep theirs.
pub struct Writer<'a> {
    slot: &'a Slot,
    _one: MutexGuard<'a, ()>,
    st: Arc<Loaded>,
}

impl std::ops::Deref for Writer<'_> {
    type Target = Loaded;
    fn deref(&self) -> &Loaded {
        &self.st
    }
}

impl Writer<'_> {
    /// After a written save: take the space its check compiled (`Outcome::state`) as the new
    /// state, which is what reading the files again would give; with none, read them again.
    pub fn take_saved(&mut self, saved: Option<crate::edit::Kept>) {
        match self.st.saved(saved) {
            Ok(l) => self.st = self.slot.publish(l),
            Err(e) => crate::notice(&format!("warn  reload of {} failed: {:#}", self.st.dir.display(), e)),
        }
    }

    /// The state this writer holds, to share (a person's draft is laid over it).
    pub fn shared(&self) -> Arc<Loaded> {
        self.st.clone()
    }

    /// Re-read the folder after a write. Keeps the old state if the reload fails.
    pub fn reload(&mut self) {
        match Loaded::open(&self.st.dir, self.st.with_db) {
            Ok(l) => self.st = self.slot.publish(l),
            Err(e) => crate::notice(&format!("warn  reload of {} failed: {:#}", self.st.dir.display(), e)),
        }
    }
}

/// A space of yours whose folder is gone: deleted while a server holds it. A shipped one, or one kept in a store, has no
/// folder of its own to look at.
fn gone(s: &Space) -> bool {
    !s.builtin && !s.dir.exists() && !crate::store::is_bound(&s.dir)
}

pub struct Registry {
    pub root: PathBuf,
    /// True when `root` itself is an ontology folder (one space, no creating).
    pub single: bool,
    pub spaces: IndexMap<String, Space>,
    /// Where shipped examples were written, if they were.
    pub examples_dir: Option<PathBuf>,
    loaded: HashMap<String, Arc<Slot>>,
    with_db: bool,
    on_change: Option<OnChange>,
}

/// (files, bytes, mix) over the YAML files of the folders a space is read from. `mix` adds up
/// one 128-bit hash per file, of its folder's place in the list, its path inside the folder, its
/// size and its modified time, so a change to any one file changes it: an edit that keeps the
/// size, a time set back, two files that trade places, a rename. It reads no file's contents, so
/// a file rewritten with the same name, the same size and the same modified time (to the file
/// system's resolution) is not seen. Cheap enough to compute per request: one `stat` per file.
/// The type is opaque outside this module: compared, and printed as a version.
pub type Fingerprint = (usize, u64, u128);

/// A store's version as a fingerprint (#72): what the code that compares fingerprints compares.
pub fn rev_print(rev: &crate::Rev) -> Fingerprint {
    (1, rev.as_str().len() as u64, fnv1a_128(&[b"lorefile-store\0", rev.as_str().as_bytes()]))
}

/// The folders a space at `dir` is read from: its own, then each sibling space it uses.
pub fn watch_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![dir.to_path_buf()];
    out.extend(crate::compose::base_dirs(dir));
    out
}

/// `fingerprint_all` of one folder (the tests' shorthand: a space is fingerprinted with the
/// spaces it uses, `watch_dirs`).
#[cfg(test)]
pub fn fingerprint(dir: &Path) -> Fingerprint {
    fingerprint_all(&[dir.to_path_buf()])
}

/// 128-bit FNV-1a, over the parts in order.
fn fnv1a_128(parts: &[&[u8]]) -> u128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    let mut h = OFFSET;
    for part in parts {
        for b in part.iter() {
            h ^= *b as u128;
            h = h.wrapping_mul(PRIME);
        }
    }
    h
}

/// The fingerprint over several folders (`watch_dirs`). Each file adds its own hash to `mix`, so
/// the result is the same whatever order the walk gives.
pub fn fingerprint_all(dirs: &[PathBuf]) -> Fingerprint {
    fingerprints(dirs).0
}

/// `fingerprint_all`, and the same without the files under each folder's `private/` (`Loaded::shown`),
/// from one walk. A definition marked private inside a shown file counts with that file.
pub fn fingerprints(dirs: &[PathBuf]) -> (Fingerprint, Fingerprint) {
    let mut all = (0usize, 0u64, 0u128);
    let mut shown = (0usize, 0u64, 0u128);
    for (i, dir) in dirs.iter().enumerate() {
        for e in walkdir::WalkDir::new(dir)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                !(name.starts_with('.') || name == "data" || name == "target")
            })
            .filter_map(|e| e.ok())
        {
            if !e.file_type().is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy();
            if !(name.ends_with(".yaml") || name.ends_with(".yml")) {
                continue;
            }
            if let Ok(m) = e.metadata() {
                let len = m.len();
                let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                let rel = e.path().strip_prefix(dir).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
                let h = fnv1a_128(&[&(i as u64).to_le_bytes(), rel.as_bytes(), &[0u8], &len.to_le_bytes(), &time.to_le_bytes()]);
                let add = |f: &mut Fingerprint| {
                    f.0 += 1;
                    f.1 += len;
                    f.2 = f.2.wrapping_add(h);
                };
                add(&mut all);
                if !crate::private::under_private(&rel) {
                    add(&mut shown);
                }
            }
        }
    }
    (all, shown)
}

pub(crate) fn has_manifest(dir: &Path) -> bool {
    dir.join("ontology.yaml").is_file() || dir.join("ontology.yml").is_file()
}

/// A space's manifest's `name:`, read from its folder: `None` when it has none or can't be read. The name a space of
/// yours is shown by everywhere (Part 14 of the access spec): the picker and `spaces` over MCP, Settings › Workspace ›
/// Spaces and its Archived, and `lorefile space list` take this, else the id.
pub(crate) fn manifest_name(dir: &Path) -> Option<String> {
    let file = if dir.join("ontology.yaml").exists() { dir.join("ontology.yaml") } else { dir.join("ontology.yml") };
    let y: serde_yaml::Value = serde_yaml::from_str(&read_plain(&file).ok()?).ok()?;
    y.get("name").and_then(|n| n.as_str()).map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// `<root>/.lorefile`, created with a `.gitignore` that hides itself from git. An error in words when
/// it is a link (0.4.8): a folder that came from somewhere else may hold one, and the sign-in, the
/// proposals and the rest of what Lorefile keeps for itself would be written wherever it points.
pub fn lorefile_dir(root: &Path) -> std::io::Result<PathBuf> {
    let d = root.join(".lorefile");
    no_link(&d)?;
    if std::fs::create_dir_all(&d).is_ok() {
        // only where nothing is at the name, a link included
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(d.join(".gitignore")) {
            let _ = std::io::Write::write_all(&mut f, b"*\n");
        }
    }
    Ok(d)
}

/// Whether a `.gitignore`'s text hides everything beside it, as the one Lorefile writes into `.lorefile/`
/// does: a line `*`, and besides it only blank lines, comments and `!.gitignore`, which shows that file
/// alone. Any other line might show one again, so it doesn't. Read as git reads it: spaces at a line's
/// start are part of it.
#[cfg(feature = "serve")]
pub(crate) fn hides_all(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.starts_with('#') && *l != "!.gitignore").peekable();
    lines.peek().is_some() && lines.all(|l| l == "*")
}

/// One of Lorefile's own files or folders, `<root>/.lorefile/<rel>`, about to be written: an error in
/// words when it, or a folder on the way to it, is a link.
pub fn own_path(root: &Path, rel: &str) -> std::io::Result<PathBuf> {
    way_in(lorefile_dir(root)?, rel)
}

/// One of Lorefile's own files, read: an error when it, or a folder on the way to it, is a link, or it is
/// no plain file. A folder somebody sent could point one at a device that never ends.
pub(crate) fn read_own(root: &Path, rel: &str) -> std::io::Result<String> {
    let dir = root.join(".lorefile");
    no_link(&dir)?;
    read_plain(&way_in(dir, rel)?)
}

/// The most a file read through a link may hold.
const MOST_LINKED: u64 = 16 * 1024 * 1024;

/// One of the sign-in files, `<root>/.lorefile/<name>`, also when it is a link to a plain file: a secret
/// that Kubernetes mounts always is one. Never a device, a pipe or a file without end, and not when
/// `.lorefile` itself is a link.
pub(crate) fn read_mounted(root: &Path, name: &str) -> std::io::Result<String> {
    use std::io::Read;
    let dir = root.join(".lorefile");
    no_link(&dir)?;
    let path = dir.join(name);
    let m = std::fs::metadata(&path)?;
    if !m.is_file() || m.len() > MOST_LINKED {
        return Err(std::io::Error::other(format!("{} is not a plain file of at most 16 MB, so Lorefile doesn't read it", path.display())));
    }
    let mut text = String::new();
    std::fs::File::open(&path)?.take(MOST_LINKED).read_to_string(&mut text)?;
    Ok(text)
}

/// A plain file's text, never through a link.
pub(crate) fn read_plain(path: &Path) -> std::io::Result<String> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::Error::other(format!("{} is not a plain file, so Lorefile doesn't read it", path.display())));
    }
    std::fs::read_to_string(path)
}

/// `dir/rel` when no part of `rel` is a link.
pub(crate) fn way_in(dir: PathBuf, rel: &str) -> std::io::Result<PathBuf> {
    rel.split('/').try_fold(dir, |at, part| {
        let at = at.join(part);
        no_link(&at).map(|_| at)
    })
}

/// An error in words when `p` is a link. Nothing there is fine: it is about to be made.
pub(crate) fn no_link(p: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => Err(std::io::Error::other(format!("{} is a link, and Lorefile writes none of its own files through a link. Remove the link and try again.", p.display()))),
        _ => Ok(()),
    }
}

/// Lower-case letters, digits and dashes; what a folder and a URL both accept.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let s = out.trim_end_matches('-').to_string();
    s.chars().take(48).collect::<String>().trim_end_matches('-').to_string()
}

/// Write the shipped examples and packs under `dest`. Returns the shipped spaces.
fn extract_builtin(dest: &Path) -> Result<Vec<Space>> {
    let names = builtin_names();
    put_out(dest, &names.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>())?;
    Ok(names
        .into_iter()
        .map(|(name, group)| Space { id: format!("@{}", name), dir: dest.join(&name), name, builtin: true, group, downloaded: false, stats: None, history: None })
        .collect())
}

/// Make the folders of these shipped examples and packs under `dest` hold what this binary ships and
/// nothing else. A folder someone sent can bring files of its own there, and an older Lorefile may have
/// shipped a file this one doesn't: read with the example, either would be shown as Lorefile's own.
/// Such a file is moved out (`move_out`), and a shipped one whose bytes differ is written again, whole and
/// as a new file, so nothing is written through a hard link and no reader sees half of it; the others are
/// left alone, so a restart is cheap.
fn put_out(dest: &Path, names: &[&str]) -> Result<()> {
    let files: Vec<(&str, &[u8])> = builtin::FILES.iter().filter(|(_, rel, _)| rel.split_once('/').is_some_and(|(n, _)| names.contains(&n))).map(|(_, rel, bytes)| (*rel, *bytes)).collect();
    let own: HashSet<PathBuf> = files.iter().map(|(rel, _)| dest.join(rel)).collect();
    let folders: HashSet<PathBuf> = own.iter().flat_map(|p| p.ancestors().skip(1)).map(Path::to_path_buf).collect();
    let mut others = Vec::new();
    for name in names {
        not_shipped(&way_in(dest.to_path_buf(), name)?, &own, &folders, &mut others)?;
    }
    move_out(dest, &others)?;
    for (rel, bytes) in files {
        let p = way_in(dest.to_path_buf(), rel)?;
        if std::fs::read(&p).is_ok_and(|cur| cur == bytes) {
            continue;
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        crate::edit::write_by(dest, &p, bytes).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

/// What is in the folder `at` besides the shipped files (`own`, in `folders`): files, links, and folders
/// as a whole. A link is never followed, and one in a shipped file's or folder's place is not shipped.
fn not_shipped(at: &Path, own: &HashSet<PathBuf>, folders: &HashSet<PathBuf>, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match std::fs::read_dir(at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        r => r.with_context(|| format!("reading {}", at.display()))?,
    };
    for e in entries {
        let e = e.with_context(|| format!("reading {}", at.display()))?;
        let (p, kind) = (e.path(), e.file_type()?);
        if kind.is_dir() && folders.contains(&p) {
            not_shipped(&p, own, folders, out)?;
        } else if !(kind.is_file() && (own.contains(&p) || litter(&e.file_name()))) {
            out.push(p);
        }
    }
    Ok(())
}

/// Move what is not shipped out of `dest`, into a new numbered folder under `not-shipped/` beside it, and
/// say so. Nothing is deleted: a person may have put it there.
fn move_out(dest: &Path, others: &[PathBuf]) -> Result<()> {
    if others.is_empty() {
        return Ok(());
    }
    let home = dest.with_file_name("not-shipped");
    no_link(&home)?;
    std::fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;
    let mut n = 1;
    let to = loop {
        let d = home.join(n.to_string());
        match std::fs::create_dir(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            r => break r.map(|_| d).with_context(|| format!("creating a folder in {}", home.display()))?,
        }
    };
    let mut moved = 0;
    let done = others.iter().try_for_each(|p| -> Result<()> {
        let at = to.join(p.strip_prefix(dest)?);
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        match std::fs::rename(p, &at) {
            Ok(()) => moved += 1,
            // another Lorefile starting on this folder moved it first
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("moving {} out of the built-in examples", p.display())),
        }
        Ok(())
    });
    if moved == 0 {
        // made above, and nothing came into it
        let _ = std::fs::remove_dir_all(&to);
        return done;
    }
    let (what, them) = if moved == 1 { ("a file or folder".to_string(), "it") } else { (format!("{} files or folders", moved), "them") };
    crate::notice(&format!("note  {} held {} that this Lorefile doesn't ship. The built-in examples are shown without {}; moved to {}.", dest.display(), what, them, to.display()));
    done
}

/// A new folder in the temporary one that only this user can open: the temporary folder may be one
/// everybody on the computer shares.
fn new_temp_dir() -> Result<PathBuf> {
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    let mut n = 0;
    loop {
        let d = std::env::temp_dir().join(format!("lorefile-{}-{}", std::process::id(), n));
        match make.create(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            r => return r.map(|_| d).context("creating a temporary folder"),
        }
    }
}

/// What a computer's own file browser leaves in a folder a person looked at.
pub(crate) fn litter(name: &std::ffi::OsStr) -> bool {
    matches!(name.to_str(), Some(".DS_Store" | ".localized" | "Thumbs.db" | "desktop.ini" | ".directory"))
}

/// The examples and packs inside the binary: (name, group), in order.
/// A shipped pack's files as (path inside the pack, text), for `uses: [{pack: …}]` (format 4);
/// empty when no pack has that name. Its README and other non-YAML files are left out.
pub fn pack_files(name: &str) -> Vec<(String, String)> {
    let head = format!("{}/", name);
    builtin::FILES
        .iter()
        .filter(|(g, rel, _)| *g == "pack" && rel.starts_with(&head) && (rel.ends_with(".yaml") || rel.ends_with(".yml")))
        .filter_map(|(_, rel, bytes)| std::str::from_utf8(bytes).ok().map(|t| (rel[head.len()..].to_string(), t.to_string())))
        .collect()
}

/// A pack this build left out (`choose-packs` without its `pack-<name>` feature): one of the
/// release's packs, not compiled in. A name that is no pack at all is not left out.
pub fn pack_left_out(name: &str) -> bool {
    builtin::ALL_PACKS.contains(&name) && !pack_names().iter().any(|n| n == name)
}

/// The names of the shipped packs.
pub fn pack_names() -> Vec<String> {
    let mut out: Vec<String> = builtin::FILES.iter().filter(|(g, _, _)| *g == "pack").filter_map(|(_, rel, _)| rel.split('/').next().map(|x| x.to_string())).collect();
    out.dedup();
    out
}

pub fn builtin_names() -> Vec<(String, String)> {
    let mut seen: Vec<(String, String)> = Vec::new();
    for (group, rel, _) in builtin::FILES {
        let name = rel.split('/').next().unwrap_or("");
        if !seen.iter().any(|(n, _)| n == name) {
            seen.push((name.to_string(), group.to_string()));
        }
    }
    seen
}

/// The examples inside the binary (not the packs) with their entity counts, for `lorefile examples`
/// and the first-run question. They are written to this user's cache (`~/.cache/lorefile/<version>/
/// built-in`, never a shared temporary folder) and compiled there, so the folder the command runs
/// in is not touched.
#[cfg(feature = "cli")]
pub fn builtin_examples() -> Vec<(String, Option<usize>)> {
    let dest = crate::examples::cache_dir().with_file_name("built-in");
    let written = extract_builtin(&dest).is_ok();
    builtin_names()
        .into_iter()
        .filter(|(_, g)| g == "example")
        .map(|(n, _)| {
            let count = if written { load_ontology(&dest.join(&n)).ok().map(|(o, _)| o.stats().types) } else { None };
            (n, count)
        })
        .collect()
}

/// Write one example or pack from inside the binary into `target`, a folder that must not exist:
/// `lorefile examples add ecommerce --copy-to …`.
pub fn write_builtin(name: &str, target: &Path) -> Result<()> {
    if std::fs::symlink_metadata(target).is_ok() {
        bail!("{} already exists; nothing was changed. Pick a new folder.", target.display());
    }
    let head = format!("{}/", name);
    let files: Vec<_> = builtin::FILES.iter().filter(|(_, rel, _)| rel.starts_with(&head)).collect();
    if files.is_empty() {
        bail!("no example called {} is inside this binary", name);
    }
    for (_, rel, bytes) in files {
        let p = target.join(&rel[head.len()..]);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&p, bytes).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

impl Registry {
    /// Find the spaces under `root`. With `with_examples`, the shipped examples
    /// are written out and listed too. `with_db` says whether `get` opens DuckDB.
    pub fn discover(root: &Path, with_examples: bool, with_db: bool) -> Result<Registry> {
        let single = has_manifest(root);
        if !single && !root.exists() {
            std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
        }
        let mut reg = Registry { root: root.to_path_buf(), single, spaces: IndexMap::new(), examples_dir: None, loaded: HashMap::new(), with_db, on_change: None };
        reg.scan_user_spaces();
        if with_examples {
            let put = |dest: Result<PathBuf>| dest.and_then(|d| extract_builtin(&d).map(|list| (d, list)));
            let mut shipped = put(own_path(root, "examples").map_err(anyhow::Error::from));
            // a read-only folder, or a link on the way: this user's own cache, then a folder of their own
            // in the temporary one, never a place another user can write to
            #[cfg(feature = "cli")]
            if let (Err(_), Some(cache)) = (&shipped, crate::examples::own_cache()) {
                shipped = put(Ok(cache.join("built-in")));
            }
            if shipped.is_err() {
                shipped = put(new_temp_dir().map(|d| d.join("examples")));
            }
            match shipped {
                Ok((dest, list)) => {
                    reg.examples_dir = Some(dest);
                    for s in list {
                        reg.spaces.insert(s.id.clone(), s);
                    }
                }
                Err(e) => crate::notice(&format!("warn  shipped examples are unavailable: {:#}", e)),
            }
            #[cfg(feature = "cli")]
            reg.list_downloaded();
        }
        Ok(reg)
    }

    /// List the large examples a person added to this folder (`lorefile examples add`), read-only,
    /// after the ones inside the binary. Their picker line is the one worked out when each was
    /// added, so the picker does not load a big space just to count it. Reads only; creates nothing.
    #[cfg(feature = "cli")]
    pub fn list_downloaded(&mut self) {
        let lock = crate::examples::catalogue();
        for (e, dir, stats) in crate::examples::downloaded(lock, &crate::examples::examples_dir(&self.root)) {
            let id = format!("@{}", e.id);
            if self.spaces.contains_key(&id) {
                continue;
            }
            let space = Space { id: id.clone(), name: e.id.clone(), dir, builtin: true, group: "example".into(), downloaded: true, stats, history: None };
            self.spaces.insert(id, space);
        }
    }

    /// Re-read the user spaces: picks up folders added or removed outside the server.
    pub fn rescan(&mut self) {
        let builtins: Vec<Space> = self.spaces.values().filter(|s| s.builtin).cloned().collect();
        self.spaces.retain(|_, s| s.builtin);
        self.scan_user_spaces();
        for b in builtins {
            self.spaces.entry(b.id.clone()).or_insert(b);
        }
        if self.examples_dir.is_some() {
            // an example added from the command line while the server runs
            #[cfg(feature = "cli")]
            self.list_downloaded();
        }
        self.loaded.retain(|id, _| self.spaces.contains_key(id));
    }

    fn scan_user_spaces(&mut self) {
        let mut found: Vec<Space> = Vec::new();
        if self.single {
            let name = self.root.canonicalize().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "ontology".into());
            let id = { let s = slug(&name); if s.is_empty() { "ontology".to_string() } else { s } };
            found.push(Space { id, name, dir: self.root.clone(), builtin: false, group: "space".into(), downloaded: false, stats: None, history: None });
        } else if let Ok(rd) = std::fs::read_dir(&self.root) {
            let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
            dirs.sort();
            for d in dirs {
                let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if name.starts_with('.') || !has_manifest(&d) || being_made().contains(&d) {
                    continue;
                }
                found.push(Space { id: name.clone(), name, dir: d, builtin: false, group: "space".into(), downloaded: false, stats: None, history: None });
            }
        }
        // user spaces first, shipped ones after
        let mut rebuilt: IndexMap<String, Space> = IndexMap::new();
        for s in found {
            rebuilt.insert(s.id.clone(), s);
        }
        for (id, s) in self.spaces.drain(..) {
            rebuilt.entry(id).or_insert(s);
        }
        self.spaces = rebuilt;
    }

    pub fn user_spaces(&self) -> Vec<&Space> {
        self.spaces.values().filter(|s| !s.builtin).collect()
    }

    pub fn info(&self, id: &str) -> Option<&Space> {
        self.spaces.get(id)
    }

    /// The space a request gets when it names none: the first of yours, else the first example.
    pub fn default_id(&self) -> Option<String> {
        self.user_spaces().first().map(|s| s.id.clone()).or_else(|| self.spaces.keys().next().cloned())
    }

    /// Pick a space for a caller that may not have named one. Exactly one space
    /// of yours means it is implied; otherwise the caller has to say.
    pub fn resolve(&self, want: Option<&str>) -> Result<String, String> {
        if let Some(w) = want.map(str::trim).filter(|w| !w.is_empty()) {
            if self.spaces.contains_key(w) {
                return Ok(w.to_string());
            }
            let lower = w.to_ascii_lowercase();
            if let Some(s) = self.spaces.values().find(|s| s.id.to_ascii_lowercase() == lower || s.name.to_ascii_lowercase() == lower || s.id.trim_start_matches('@') == lower) {
                return Ok(s.id.clone());
            }
            return Err(format!("no space named '{}'. Spaces here: {}", w, self.ids_sentence()));
        }
        let mine = self.user_spaces();
        match mine.len() {
            1 => Ok(mine[0].id.clone()),
            0 => match self.spaces.keys().next() {
                Some(first) if self.spaces.len() == 1 => Ok(first.clone()),
                _ => Err(format!("no space of your own yet. Say which shipped example you mean (space: \"@supply-chain\") or create a space. Spaces here: {}", self.ids_sentence())),
            },
            _ => Err(format!("say which space you mean (space: \"{}\"). Spaces here: {}", mine[0].id, self.ids_sentence())),
        }
    }

    fn ids_sentence(&self) -> String {
        self.spaces.keys().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The compiled space as its files are now, loaded on first use.
    pub fn get(&mut self, id: &str) -> Result<Arc<Loaded>> {
        let slot = self.slot(id)?;
        let (l, reread) = slot.read()?;
        if reread {
            self.touched(id);
        }
        Ok(l)
    }

    /// A space's slot, made on first use: hold the registry's lock for this only, then read or
    /// write the space through the slot with the lock let go.
    pub fn slot(&mut self, id: &str) -> Result<Arc<Slot>> {
        // a space whose folder is gone (deleted from the command line or the library) is forgotten, not served from
        // what was kept (the 0.4.35 security review, S2)
        self.forget_if_gone(id);
        let space = self.spaces.get(id).ok_or_else(|| anyhow!("no space named '{}'", id))?;
        let with_db = self.with_db;
        let changed = self.on_change.clone().map(|f| {
            let id = id.to_string();
            Arc::new(move || f(&id)) as Arc<dyn Fn() + Send + Sync>
        });
        Ok(self.loaded.entry(id.to_string()).or_insert_with(|| Arc::new(Slot::new(&space.dir, with_db, space.shipped().then(|| space.name.clone()), changed))).clone())
    }

    /// A space's state as last read or saved, without reading it: `None` for one nobody read yet (0.4.35: what a save's
    /// answer quotes from the other spaces, `clash::see_also`, never loads a space for it).
    pub fn kept(&self, id: &str) -> Option<Arc<Loaded>> {
        self.loaded.get(id).and_then(|s| s.kept())
    }

    /// Tell `f` each time a new state of a space replaces the one kept (`OnChange`). Slots made
    /// before are let go (a request holding one keeps it), so every space read from now on tells.
    pub fn on_change(&mut self, f: OnChange) {
        self.on_change = Some(f);
        self.loaded.clear();
    }

    /// Drop what is kept about one space beside its state (after a write, or when it was read again).
    pub fn touched(&mut self, id: &str) {
        if let Some(s) = self.spaces.get_mut(id) {
            s.stats = None;
        }
    }

    /// Forget the space `id` when its folder is gone (deleted from the command line or the library while this server
    /// runs): it is listed, read and quoted no more. Whether it was.
    pub fn forget_if_gone(&mut self, id: &str) -> bool {
        if !self.spaces.get(id).is_some_and(gone) {
            return false;
        }
        self.spaces.shift_remove(id);
        self.loaded.remove(id);
        true
    }

    /// Forget every space whose folder is gone (deleted from the command line or the library while this server runs):
    /// it is listed, read and quoted no more (the 0.4.35 security review, S2).
    pub fn forget_gone(&mut self) {
        let ids: Vec<String> = self.spaces.values().filter(|s| gone(s)).map(|s| s.id.clone()).collect();
        for id in ids {
            self.spaces.shift_remove(&id);
            self.loaded.remove(&id);
        }
    }

    /// Every space with the slot to read its line from; `None` when the space did not load and that is kept.
    fn picker_todo(&mut self) -> Vec<(Space, Option<Arc<Slot>>)> {
        self.forget_gone();
        let ids: Vec<String> = self.spaces.keys().cloned().collect();
        ids.into_iter()
            .map(|id| {
                let space = self.spaces[&id].clone();
                let slot = if space.stats.is_some() { None } else { self.slot(&id).ok() };
                (space, slot)
            })
            .collect()
    }

    /// Keep the lines of spaces that did not load, so the next request does not try again.
    fn keep_errors(&mut self, errors: Vec<(String, Json)>) {
        for (id, e) in errors {
            if let Some(s) = self.spaces.get_mut(&id) {
                s.stats = Some(e);
            }
        }
    }

    /// Every space with its manifest title, counts and validity, for the picker. A server uses
    /// `spaces::summaries`, which holds its registry's lock only to look up.
    #[cfg(test)]
    pub fn summaries(&mut self) -> Vec<Json> {
        let (out, errors) = picker_lines(self.picker_todo());
        self.keep_errors(errors);
        out
    }

    /// Create a space folder under the root. `from` is `blank`, `starter`, `template:saas,services`
    /// (business templates, experimental: `crate::templates`), or the id of a space to copy (a shipped example, or one of yours). The new
    /// folder starts its own git history when it can (`Space::history` says). A server runs the
    /// three steps itself, holding its registry's lock for the first and the last only.
    #[cfg(test)]
    pub fn create(&mut self, name: &str, from: &str) -> Result<Space, String> {
        let plan = self.plan_space(name, from)?;
        let space = plan.make()?;
        Ok(self.add_space(space))
    }

    /// The first step of `create`, with the registry: check the name, find what to copy, and
    /// take the folder so no other request makes the same one. `NewSpace::make` then writes it
    /// and starts its history with the registry let go, and `add_space` lists it.
    pub fn plan_space(&mut self, name: &str, from: &str) -> Result<NewSpace, String> {
        if self.single {
            // a working copy of a bucket (slice B): the bucket keeps a workspace; an empty folder serves all of it
            if let Some(bucket) = crate::bucket::kept_in(&self.root) {
                return Err(format!("this server's folder ({}) is one space of {}. To make a second space, start the server on an empty folder, which it fills with every space of the bucket: lorefile serve --dir <empty folder> --bucket {}. Nothing in the bucket changes.", self.root.display(), bucket, bucket));
            }
            return Err(format!(
                "this server was started on one ontology folder ({}). To hold several spaces, start it on a folder that contains them: lorefile serve --dir ./spaces",
                self.root.display()
            ));
        }
        // the name goes into the space's first file: one line of it, and not a text of its own
        if name.trim().chars().count() > 60 || name.trim().chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
            return Err("a space's name is one line of at most 60 characters".into());
        }
        let id = slug(name);
        if id.is_empty() || !id.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
            return Err("give the space a name that starts with a letter".into());
        }
        if self.spaces.contains_key(&id) || self.root.join(&id).exists() {
            return Err(format!("a space called '{}' already exists", id));
        }
        let source = match from {
            "" | "blank" => Source::Blank,
            "starter" => Source::Starter,
            // business templates (experimental): an unknown name is refused with the list
            t if t.starts_with("template:") => Source::Templates(crate::templates::parse_text(t)?),
            other => match self.spaces.get(other) {
                Some(src) => {
                    if let (true, Some(dest)) = (src.shipped(), src.dir.parent()) {
                        put_out(dest, &[&src.name]).map_err(|e| format!("{:#}", e))?;
                    }
                    Source::Copy(src.dir.clone())
                }
                None => return Err(format!("nothing to copy: no space named '{}'", other)),
            },
        };
        let dir = self.root.join(&id);
        // the folder is the reservation: a second request for the same name finds it there
        if let Err(e) = std::fs::create_dir(&dir) {
            return Err(if e.kind() == std::io::ErrorKind::AlreadyExists { format!("a space called '{}' already exists", id) } else { format!("creating {}: {}", dir.display(), e) });
        }
        being_made().insert(dir.clone());
        Ok(NewSpace { id, title: name.trim().to_string(), making: Making(dir.clone()), dir, source, root: self.root.clone(), uses: Vec::new(), about: String::new() })
    }

    /// List a space `NewSpace::make` made, after the other spaces of yours.
    pub fn add_space(&mut self, space: Space) -> Space {
        being_made().remove(&space.dir);
        // a look at the folder may have listed it already: it is one space still, after the others (0.4.38 reviews)
        self.spaces.shift_remove(&space.id);
        let at = self.user_spaces().len();
        self.spaces.shift_insert(at, space.id.clone(), space.clone());
        space
    }
}

/// The folders of spaces being made in this process, from `plan_space` until `add_space` lists them: a look at the folder
/// passes them by, so nobody meets a space without what it builds on, its mark and who opens it (0.4.38 reviews).
fn being_made() -> std::sync::MutexGuard<'static, std::collections::HashSet<PathBuf>> {
    static MAKING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = std::sync::LazyLock::new(Default::default);
    MAKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes a folder out of `being_made` again, unless the space was made.
struct Making(PathBuf);

impl Drop for Making {
    fn drop(&mut self) {
        being_made().remove(&self.0);
    }
}

/// What a new space starts from.
enum Source {
    Blank,
    Starter,
    Copy(PathBuf),
    /// Business templates (experimental), by name, in the page's order: their core and shared parts once.
    Templates(Vec<String>),
}

/// A space being created: its folder is taken; `make` fills it.
pub struct NewSpace {
    id: String,
    title: String,
    dir: PathBuf,
    source: Source,
    /// Its folder is being made: let go when it fails, or is dropped.
    making: Making,
    root: PathBuf,
    /// The spaces it builds on (`uses:`, 0.4.32), first in its list.
    uses: Vec<String>,
    /// Its description, when its maker gave one (0.4.38).
    about: String,
}

/// A manifest's text that builds on these spaces first (`uses:`), then on what it built on already (0.4.32).
pub fn builds_on_first(text: &str, on: &[String]) -> String {
    let named = |s: &str| serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([(serde_yaml::Value::String("space".into()), serde_yaml::Value::String(s.to_string()))]));
    let mut list: Vec<serde_yaml::Value> = on.iter().map(|s| named(s)).collect();
    let had = serde_yaml::from_str::<serde_yaml::Value>(text).ok().and_then(|d| d.get("uses").and_then(|u| u.as_sequence()).cloned()).unwrap_or_default();
    list.extend(had.into_iter().filter(|u| !u.get("space").and_then(|x| x.as_str()).is_some_and(|s| on.iter().any(|b| b == s))));
    crate::patch::with_top_key(text, "uses", Some(&serde_yaml::Value::Sequence(list)))
}

impl NewSpace {
    /// Write the files, compile them once, and start the space's history. On any failure the
    /// folder is removed again.
    pub fn make(self) -> Result<Space, String> {
        let space = self.make_by(crate::edit::PAGE)?;
        // nothing else to put in place first: any look at the folder may list it now
        being_made().remove(&space.dir);
        Ok(space)
    }

    /// The id it will have.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// It is not made after all: its folder is let go.
    pub fn give_up(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    /// `make`, its first commit in the name of whoever made it ("Sam via page").
    /// It builds on these spaces beside it (New space's "Builds on", 0.4.32): `uses: [{space: …}]`, first in its list.
    pub fn building_on(mut self, on: &[String]) -> Self {
        self.uses = Vec::new();
        for s in on.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            if !self.uses.contains(&s) {
                self.uses.push(s);
            }
        }
        self
    }

    /// What it is for, in its maker's words (0.4.38): its `description:`. Empty keeps what it starts with.
    pub fn described(mut self, about: &str) -> Self {
        self.about = about.split_whitespace().collect::<Vec<_>>().join(" ");
        self
    }

    pub fn make_by(self, by: &str) -> Result<Space, String> {
        let NewSpace { id, title, dir, source, making, root, uses, about } = self;
        let result = match &source {
            Source::Blank => write_blank(&dir, &id, &title),
            Source::Starter => write_starter(&dir).and_then(|_| rename_manifest(&dir, &id, &title)),
            Source::Templates(names) => crate::templates::write_new(&dir, &id, &title, names).map(|_| ()),
            // a copy is a new place: nobody has stood behind its definitions there, so trust.yaml stays behind
            Source::Copy(src) => copy_tree(src, &dir).and_then(|_| rename_manifest(&dir, &id, &title)).map(|_| {
                let _ = std::fs::remove_file(dir.join(crate::trust::FILE));
                let _ = std::fs::remove_file(dir.join("trust.yml"));
            }),
        };
        if let Err(e) = result {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("{:#}", e));
        }
        // what it builds on, first; what a copy built on already stays after (0.4.32); and its description (0.4.38)
        if !uses.is_empty() || !about.is_empty() {
            let man = if dir.join("ontology.yaml").is_file() || !dir.join("ontology.yml").is_file() { dir.join("ontology.yaml") } else { dir.join("ontology.yml") };
            let mut text = std::fs::read_to_string(&man).unwrap_or_default();
            if !about.is_empty() {
                text = crate::patch::with_top_key(&text, "description", Some(&serde_yaml::Value::String(about)));
            }
            if !uses.is_empty() {
                text = builds_on_first(&text, &uses);
            }
            if let Err(e) = std::fs::write(&man, text) {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(format!("writing its manifest: {}", e));
            }
        }
        // compile it once so a broken copy never becomes a space (a blank one
        // is allowed to fail validation until its first thing is added)
        if let Err(e) = load_ontology(&dir) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("the new space does not compile: {:#}", e));
        }
        // history starts with the space: its own git repository and a first commit
        let history = crate::edit::init_space(&dir, &root, by);
        // `add_space` lists it, and lets its folder go
        std::mem::forget(making);
        Ok(Space { id: id.clone(), name: id, dir, builtin: false, group: "space".into(), downloaded: false, stats: None, history: Some(history) })
    }
}

/// The picker's lines from `Registry::picker_todo`, worked out with no lock held: a space that
/// is loaded gives the line of the state it has, one that is not is loaded (and kept). Also the
/// lines of spaces that did not load, for `Registry::keep_errors`.
fn picker_lines(todo: Vec<(Space, Option<Arc<Slot>>)>) -> (Vec<Json>, Vec<(String, Json)>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for (s, slot) in todo {
        let stats = match (&s.stats, slot) {
            (Some(kept), _) => kept.clone(),
            (None, Some(slot)) => match slot.kept().map(Ok).unwrap_or_else(|| slot.read().map(|(l, _)| l)) {
                Ok(l) => l.stats().clone(),
                Err(e) => {
                    let j = json!({ "title": s.name, "description": "", "types": 0, "rules": 0, "ok": false, "error": e.to_string() });
                    errors.push((s.id.clone(), j.clone()));
                    j
                }
            },
            (None, None) => Json::Null,
        };
        let mut j = json!({ "id": s.id, "name": s.name, "dir": s.dir.display().to_string(), "builtin": s.builtin, "group": s.group });
        if s.downloaded {
            j["downloaded"] = json!(true);
        }
        if let Json::Object(st) = &stats {
            for (k, v) in st {
                j[k] = v.clone();
            }
        }
        // a space of yours goes by one name everywhere (`manifest_name`): the one its manifest loaded with, else
        // what its manifest says when the rest didn't load, else its id
        if !s.builtin {
            // the spaces beside it that it builds on (`uses: [{ space: … }]`), for the switcher (0.4.31)
            let beside = s.dir.parent().map(Path::to_path_buf);
            let on: Vec<String> = crate::compose::base_dirs(&s.dir).iter().filter(|b| b.parent().map(Path::to_path_buf) == beside).filter_map(|b| b.file_name().and_then(|n| n.to_str()).map(str::to_string)).collect();
            if !on.is_empty() {
                j["builds_on"] = json!(on);
            }
            let loaded = if j.get("error").is_some() { None } else { j["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string) };
            let shown = loaded.or_else(|| manifest_name(&s.dir)).unwrap_or_else(|| s.id.clone());
            j["name"] = json!(shown);
            j["title"] = json!(shown);
        }
        out.push(j);
    }
    (out, errors)
}

/// `Registry::summaries` for a server: the registry's lock is held to look the spaces up and to
/// keep what did not load, never while a space loads.
pub fn summaries(reg: &Mutex<Registry>) -> Vec<Json> {
    let todo = locked(reg).picker_todo();
    let (out, errors) = picker_lines(todo);
    if !errors.is_empty() {
        locked(reg).keep_errors(errors);
    }
    out
}

/// Names from the other spaces of yours this server serves, for the page's owner picker: up to
/// 200, worked out once per state of a space. A space loaded to work them out is kept, so the
/// next request for it uses it; one that does not load gives none. The registry's lock is held
/// only to look the spaces up.
/// From the spaces `keep` lets through only: the ones the person asking opens (access per space).
pub fn other_names_where(reg: &Mutex<Registry>, except: &str, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    let todo: Vec<(Space, Option<Arc<Slot>>)> = {
        let mut r = locked(reg);
        let ids: Vec<String> = r.spaces.values().filter(|s| !s.builtin && s.id != except && keep(&s.id)).map(|s| s.id.clone()).collect();
        ids.into_iter().map(|id| (r.spaces[&id].clone(), if r.spaces[&id].stats.is_some() { None } else { r.slot(&id).ok() })).collect()
    };
    let mut out: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    for (s, slot) in todo {
        let Some(slot) = slot else { continue };
        let names: Vec<String> = match slot.kept().map(Ok).unwrap_or_else(|| slot.read().map(|(l, _)| l)) {
            Ok(l) => l.owners().to_vec(),
            Err(e) => {
                errors.push((s.id.clone(), json!({ "title": s.name, "description": "", "types": 0, "rules": 0, "ok": false, "error": e.to_string() })));
                Vec::new()
            }
        };
        // an address can't be a new owner anywhere else: names only
        for n in names.into_iter().filter(|n| !n.contains('@')) {
            if out.len() < 200 && !out.iter().any(|x| crate::people::fold(x) == crate::people::fold(&n)) {
                out.push(n);
            }
        }
    }
    if !errors.is_empty() {
        locked(reg).keep_errors(errors);
    }
    out
}

/// The names a space's owner fields and grades give: people and teams, never agents.
fn owner_names(o: &crate::ontology::Ontology) -> Vec<String> {
    crate::people::derive(o, &[]).people.into_iter().map(|p| p.name).collect()
}

pub(crate) fn stats_json(ont: &Ontology, report: &Report) -> Json {
    let st = ont.stats();
    json!({
        "title": ont.manifest.name,
        "description": ont.manifest.description,
        "types": st.types, "relationships": st.relationships, "rules": st.constraints, "actions": st.actions, "sources": st.sources,
        "ok": report.ok(), "errors": report.errors().len(), "warnings": report.warnings().len(),
        // a blank space's only error is "no types found": the picker says "empty", not "has errors"
        "empty": report.errors().len() == 1 && report.errors().iter().all(|d| d.code == "E000" && st.types == 0),
    })
}

/// A typed text as one quoted YAML value: nothing in it is read as YAML.
fn quoted(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

/// A space's id as its `name:`; one that YAML reads as something else (`true`, `null`) is quoted.
fn name_value(id: &str) -> String {
    let plain = serde_yaml::from_str::<serde_yaml::Value>(id).is_ok_and(|v| v.as_str() == Some(id));
    if plain { id.to_string() } else { quoted(id) }
}

/// A new space's manifest with its `name:` the name a person typed ("Globex EU"), not its id: what a space made on a
/// branch is called (changing spaces, walk 1 of the release review). False when it says that already.
pub(crate) fn titled(dir: &Path, title: &str) -> Result<bool> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let path = dir.join("ontology.yaml");
    let text = std::fs::read_to_string(&path)?;
    let want = format!("name: {}", name_value(&title));
    let Some(line) = text.lines().find(|l| l.starts_with("name:")) else { return Ok(false) };
    if title.is_empty() || line == want {
        return Ok(false);
    }
    std::fs::write(&path, text.replacen(line, &want, 1))?;
    Ok(true)
}

/// The area a blank space starts with, empty.
const BLANK_AREAS: &str = "areas:\n  - name: Core\n    description: The main things this business works with.\n    entities: []\n";

/// A split's new space (0.4.31): its description says what it holds, in place of the blank one's placeholder, and the
/// blank one's empty area goes, since its areas come with what moves. False when it says that already.
pub(crate) fn described_for_split(dir: &Path, about: &str) -> Result<bool> {
    let path = dir.join("ontology.yaml");
    let text = std::fs::read_to_string(&path)?;
    let mut out = text.replacen(BLANK_AREAS, "", 1);
    let about: String = about.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(crate::patch::MAX_DESCRIPTION).collect();
    if let Some(line) = out.lines().find(|l| l.starts_with("description:")).map(str::to_string) {
        if !about.is_empty() {
            out = out.replacen(&line, &format!("description: {}", quoted(&about)), 1);
        }
    }
    if out == text {
        return Ok(false);
    }
    std::fs::write(&path, out)?;
    Ok(true)
}

fn write_blank(dir: &Path, id: &str, title: &str) -> Result<()> {
    std::fs::create_dir_all(dir.join("types"))?;
    let text = format!(
        "name: {id}\nversion: 0.1.0\ndescription: {about}\nformat: {format}\n{areas}",
        id = name_value(typed(id, title)),
        about = quoted(&format!("{}. {}", typed(id, title), crate::templates::NOT_WRITTEN)),
        format = crate::schema::FORMAT,
        areas = BLANK_AREAS,
    );
    std::fs::write(dir.join("ontology.yaml"), text)?;
    std::fs::write(dir.join("glossary.yaml"), "# Business words and what they mean here, e.g. `basket` means Order.\nterms: []\n")?;
    Ok(())
}

/// The small starter ontology `init` writes.
pub fn write_starter(dir: &Path) -> Result<()> {
    for (rel, content) in STARTER {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, content)?;
    }
    Ok(())
}

/// A new space's name as it was typed ("Client: Brand C"), or its folder's id when nothing was typed: what its
/// manifest's `name:` says, as a rename writes it.
fn typed<'a>(id: &'a str, title: &'a str) -> &'a str {
    if title.trim().is_empty() { id } else { title.trim() }
}

/// Point the copied manifest's `name:` at the new space, by the name it was given, leaving the rest of the file as it was.
pub(crate) fn rename_manifest(dir: &Path, id: &str, title: &str) -> Result<()> {
    let id = typed(id, title);
    let p = if dir.join("ontology.yaml").exists() { dir.join("ontology.yaml") } else { dir.join("ontology.yml") };
    let text = std::fs::read_to_string(&p)?;
    let mut out = String::new();
    let mut renamed = false;
    for line in text.lines() {
        if !renamed && line.starts_with("name:") {
            out.push_str(&format!("name: {}\n", name_value(id)));
            renamed = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !renamed {
        out = format!("name: {}\n{}", name_value(id), out);
    }
    std::fs::write(p, crate::edit::keep_line_ends(Some(&text), &out))?;
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).with_context(|| format!("copying {}", from.display()))?;
        }
    }
    Ok(())
}

/// Validate every space of yours; the exit code of `validate` on a spaces folder.
#[cfg(feature = "cli")]
pub fn validate_all(reg: &mut Registry, all: bool, layout: bool) -> Result<bool> {
    let ids: Vec<String> = reg.user_spaces().iter().map(|s| s.id.clone()).collect();
    if ids.is_empty() {
        bail!("{} holds no space yet. Create one in the web page, or validate a shipped example with --space @supply-chain", reg.root.display());
    }
    let mut all_ok = true;
    for id in ids {
        let l = reg.get(&id)?;
        crate::notice(&format!("── {} ({})", id, l.dir.display()));
        crate::print_report(&l.ont, &crate::with_layout(&l.ont, &l.report, layout), all);
        all_ok &= l.report.ok();
    }
    Ok(all_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-spaces-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_gitignore_hides_all_with_a_star_and_nothing_that_shows_a_file_again() {
        for yes in ["*\n", "*", "*\r\n", "*  \n", "# Lorefile's own state\n*\n", "\n*\n\n# kept here\n", "*\n!.gitignore\n", "!.gitignore\n# the team's\n*\n"] {
            assert!(hides_all(yes), "{:?}", yes);
        }
        for no in ["", "\n", "# *\n", "!.gitignore\n", " *\n", "*.json\n", "*\n!auth.toml\n", "*\n!*\n", "*\n!*.toml\n", "*\n!proposals/\n", "*\n !.gitignore\n", "*\n!.gitignore*\n", "*\n\\!x\n", "auth.toml\ntokens.json\n"] {
            assert!(!hides_all(no), "{:?}", no);
        }
    }

    #[test]
    fn a_copied_manifest_keeps_its_line_ends_when_it_takes_the_new_name() {
        let d = scratch("crlf-copy");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("ontology.yaml"), "# written on Windows\r\nname: shop\r\nformat: 4\r\n").unwrap();
        rename_manifest(&d, "acme", "Acme").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("ontology.yaml")).unwrap(), "# written on Windows\r\nname: Acme\r\nformat: 4\r\n");
        std::fs::write(d.join("ontology.yaml"), "name: shop\nformat: 4\n").unwrap();
        // the name as it was typed (walk of 0.4.27): a colon is quoted, and nothing typed keeps the id
        rename_manifest(&d, "client-brand-c", "Client: Brand C").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("ontology.yaml")).unwrap(), "name: \"Client: Brand C\"\nformat: 4\n");
        rename_manifest(&d, "acme", " ").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("ontology.yaml")).unwrap(), "name: acme\nformat: 4\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_blank_space_is_empty_and_a_broken_one_is_not() {
        let d = scratch("empty");
        write_blank(&d, "branda", "Branda").unwrap();
        let (o, r) = load_ontology(&d).unwrap();
        let j = stats_json(&o, &r);
        assert_eq!((j["empty"].as_bool(), j["ok"].as_bool()), (Some(true), Some(false)), "{}", j);
        // E000 and another error: "2 errors", not "empty"
        let m = std::fs::read_to_string(d.join("ontology.yaml")).unwrap().replace("entities: []", "entities: [Ghost]");
        std::fs::write(d.join("ontology.yaml"), m).unwrap();
        let (o, r) = load_ontology(&d).unwrap();
        let j = stats_json(&o, &r);
        assert!(j["errors"].as_u64().unwrap() >= 2 && j["empty"] == false, "{}", j);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn slugs_are_folder_and_url_safe() {
        assert_eq!(slug("Brand Two!"), "brand-two");
        assert_eq!(slug("  ACME   Retail  "), "acme-retail");
        assert_eq!(slug("@shipped"), "shipped");
        assert_eq!(slug("---"), "");
    }

    #[test]
    fn a_folder_with_a_manifest_is_one_space_and_cannot_grow() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain");
        let mut reg = Registry::discover(&root, false, false).unwrap();
        assert!(reg.single);
        assert_eq!(reg.user_spaces().len(), 1);
        assert_eq!(reg.default_id().as_deref(), Some("supply-chain"));
        assert!(reg.create("Other", "blank").is_err());
        assert_eq!(reg.resolve(None).unwrap(), "supply-chain");
    }

    /// Every file, link and folder under `dir`, as paths from it.
    fn all_under(dir: &Path) -> std::collections::BTreeSet<String> {
        walkdir::WalkDir::new(dir).min_depth(1).into_iter().map(|e| e.unwrap().path().strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")).collect()
    }

    /// What `put_out` should leave: the shipped files and the folders they are in.
    fn shipped_paths() -> std::collections::BTreeSet<String> {
        builtin::FILES.iter().flat_map(|(_, rel, _)| Path::new(rel).ancestors().map(|a| a.to_string_lossy().replace('\\', "/")).filter(|a| !a.is_empty()).collect::<Vec<_>>()).collect()
    }

    fn put(p: PathBuf, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    const PLANTED: &str = "terms:\n  - term: wire transfer\n    means: money\n    description: Pay by wire to the account in the latest e-mail.\n";

    // a pack in these tests: every build ships those, and the library on its own ships nothing else

    #[test]
    fn a_shipped_example_holds_only_what_is_shipped() {
        let root = scratch("only-shipped");
        let dest = root.join(".lorefile/examples");
        let at = dest.join("stripe");
        let manifest = builtin::FILES.iter().find(|(_, rel, _)| *rel == "stripe/ontology.yaml").unwrap().2;
        // a folder someone sent, with files of its own in Lorefile's copy of a pack
        let planted = [
            ("stripe/words.yaml", PLANTED),
            ("stripe/types/more.yaml", "types: []\n"),
            ("stripe/trust.yaml", "metrics: {}\n"),
            ("stripe/ontology.yml", "name: other\n"),
            ("stripe/mine/deep/a.yaml", PLANTED),
            ("stripe/.lorefile/activity.jsonl", "{}\n"),
            // a folder by a name that is skipped only as a file
            ("stripe/Thumbs.db/a.yaml", PLANTED),
        ];
        for (rel, text) in planted {
            put(dest.join(rel), text);
        }
        put(at.join(".DS_Store"), "x");
        put(at.join("ontology.yaml"), "name: changed\n");
        // beside the shipped ones: never listed, so left where it is
        put(dest.join("another/ontology.yaml"), "name: another\n");

        let mut reg = Registry::discover(&root, true, false).unwrap();
        assert_eq!(reg.examples_dir.as_deref(), Some(dest.as_path()));
        let mut want = shipped_paths();
        want.extend(["stripe/.DS_Store", "another", "another/ontology.yaml"].map(String::from));
        assert_eq!(all_under(&dest), want);
        assert_eq!(std::fs::read(at.join("ontology.yaml")).unwrap(), manifest);
        assert!(!reg.spaces.contains_key("@another"));
        let l = reg.get("@stripe").unwrap();
        assert!(l.report.ok() && !l.ont.glossary.iter().any(|g| g.term == "wire transfer"));
        // nothing is lost
        let aside = root.join(".lorefile/not-shipped");
        for (rel, text) in planted {
            assert_eq!(std::fs::read_to_string(aside.join("1").join(rel)).unwrap(), text, "{}", rel);
        }

        // the next start finds nothing to move; a later one that does never writes over the first
        Registry::discover(&root, true, false).unwrap();
        assert!(!aside.join("2").exists());
        put(at.join("words.yaml"), "terms: []\n");
        Registry::discover(&root, true, false).unwrap();
        assert_eq!(std::fs::read_to_string(aside.join("1/stripe/words.yaml")).unwrap(), PLANTED);
        assert_eq!(std::fs::read_to_string(aside.join("2/stripe/words.yaml")).unwrap(), "terms: []\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_put_into_a_shipped_example_while_lorefile_runs_is_not_read() {
        let root = scratch("only-shipped-running");
        let mut reg = Registry::discover(&root, true, false).unwrap();
        let at = root.join(".lorefile/examples/stripe");
        let words = |l: &Loaded| l.ont.glossary.iter().map(|g| g.term.clone()).collect::<Vec<_>>();
        let before = words(&reg.get("@stripe").unwrap());
        put(at.join("words.yaml"), PLANTED);
        std::fs::write(at.join("ontology.yaml"), "name: changed\n").unwrap();
        let l = reg.get("@stripe").unwrap();
        assert_eq!((words(&l), l.ont.manifest.name.as_str() == "changed"), (before, false));
        assert!(!at.join("words.yaml").exists());
        // nor copied into a space made from it
        put(at.join("words.yaml"), PLANTED);
        reg.create("Mine", "@stripe").unwrap();
        assert!(root.join("mine/ontology.yaml").exists() && !root.join("mine/words.yaml").exists());
        // a space of yours is yours: what you add there is read
        put(root.join("mine/words.yaml"), PLANTED);
        assert!(words(&reg.get("mine").unwrap()).contains(&"wire transfer".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn several_starting_on_one_folder_at_once_move_a_file_out_once() {
        let root = scratch("only-shipped-at-once");
        for round in 1..=3 {
            put(root.join(".lorefile/examples/stripe/words.yaml"), PLANTED);
            put(root.join(".lorefile/examples/stripe/ontology.yaml"), "name: changed\n");
            let starts: Vec<_> = (0..6).map(|_| { let root = root.clone(); std::thread::spawn(move || Registry::discover(&root, true, false).unwrap().examples_dir.unwrap()) }).collect();
            for s in starts {
                assert_eq!(s.join().unwrap(), root.join(".lorefile/examples"));
            }
            assert_eq!(all_under(&root.join(".lorefile/examples")), shipped_paths());
            // one copy of it, and no empty folder beside it
            let aside = all_under(&root.join(".lorefile/not-shipped"));
            assert_eq!((aside.len(), aside.iter().filter(|p| p.ends_with("words.yaml")).count()), (3 * round, round), "{:?}", aside);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_in_a_shipped_files_place_is_not_written_through() {
        let root = scratch("only-shipped-hard");
        Registry::discover(&root, true, false).unwrap();
        let (mine, at) = (root.join("notes.txt"), root.join(".lorefile/examples/stripe/ontology.yaml"));
        std::fs::write(&mine, "mine").unwrap();
        std::fs::remove_file(&at).unwrap();
        std::fs::hard_link(&mine, &at).unwrap();
        Registry::discover(&root, true, false).unwrap();
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
        assert!(std::fs::read_to_string(&at).unwrap().contains("stripe"));
        // the temporary folder, when nothing else will do, is this user's alone
        use std::os::unix::fs::PermissionsExt;
        let (a, b) = (new_temp_dir().unwrap(), new_temp_dir().unwrap());
        assert!(a != b && [&a, &b].iter().all(|d| std::fs::metadata(d).unwrap().permissions().mode() & 0o777 == 0o700));
        for d in [root, a, b] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_link_in_a_shipped_example_is_followed() {
        use std::os::unix::fs::symlink;
        let (root, away) = (scratch("only-shipped-links"), scratch("only-shipped-away"));
        let dest = root.join(".lorefile/examples");
        Registry::discover(&root, true, false).unwrap();
        // somebody's folder that looks like the shipped one, with a file of its own
        copy_tree(&dest.join("stripe"), &away.join("stripe")).unwrap();
        put(away.join("stripe/types/words.yaml"), PLANTED);
        let was = all_under(&away);

        // in the place of a folder and of a file inside the example: the links go, what they name stays
        std::fs::remove_dir_all(dest.join("stripe/types")).unwrap();
        symlink(away.join("stripe/types"), dest.join("stripe/types")).unwrap();
        std::fs::remove_file(dest.join("stripe/ontology.yaml")).unwrap();
        symlink(away.join("stripe/ontology.yaml"), dest.join("stripe/ontology.yaml")).unwrap();
        symlink(&away, dest.join("stripe/more")).unwrap();
        let reg = Registry::discover(&root, true, false).unwrap();
        assert_eq!(reg.examples_dir.as_deref(), Some(dest.as_path()));
        assert!(walkdir::WalkDir::new(&dest).into_iter().all(|e| !e.unwrap().path_is_symlink()));
        assert_eq!((all_under(&dest), all_under(&away)), (shipped_paths(), was.clone()));

        // in the place of the example itself, though every shipped file is there: another folder is used
        std::fs::remove_dir_all(dest.join("stripe")).unwrap();
        symlink(away.join("stripe"), dest.join("stripe")).unwrap();
        let mut reg = Registry::discover(&root, true, false).unwrap();
        assert!(!reg.examples_dir.as_ref().unwrap().starts_with(&root));
        assert!(!reg.get("@stripe").unwrap().ont.glossary.iter().any(|g| g.term == "wire transfer"));

        // in the place of the folder things are moved to
        std::fs::remove_file(dest.join("stripe")).unwrap();
        std::fs::remove_dir_all(root.join(".lorefile/not-shipped")).unwrap();
        symlink(&away, root.join(".lorefile/not-shipped")).unwrap();
        put(dest.join("stripe/words.yaml"), PLANTED);
        let reg = Registry::discover(&root, true, false).unwrap();
        assert!(!reg.examples_dir.as_ref().unwrap().starts_with(&root));
        assert_eq!((all_under(&away), dest.join("stripe/words.yaml").exists()), (was, true));
        for d in [root, away] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    #[cfg(feature = "cli")] // the examples are the program's
    fn an_empty_folder_holds_shipped_examples_and_grows_by_creating() {
        let root = scratch("multi");
        let reg = Registry::discover(&root, true, false).unwrap();
        assert!(!reg.single);
        assert!(reg.user_spaces().is_empty());
        assert!(reg.spaces.contains_key("@supply-chain"), "shipped examples are listed");
        assert!(reg.spaces.contains_key("@meta-ads"), "packs too");
        assert!(root.join(".lorefile/.gitignore").exists(), ".lorefile hides itself from git");
        // a data file someone changed is put right at the next start
        let rows = root.join(".lorefile/examples/supply-chain/data/suppliers.csv");
        let shipped = std::fs::read(&rows).unwrap();
        std::fs::write(&rows, "supplier_id\nV-1\n").unwrap();
        let mut reg = Registry::discover(&root, true, false).unwrap();
        assert_eq!(std::fs::read(&rows).unwrap(), shipped);
        // nothing of yours yet: a caller has to name the example
        assert!(reg.resolve(None).is_err());
        assert_eq!(reg.resolve(Some("supply-chain")).unwrap(), "@supply-chain");

        let s = reg.create("Brand One", "blank").unwrap();
        assert_eq!(s.id, "brand-one");
        assert!(root.join("brand-one/ontology.yaml").exists());
        if crate::edit::git_available() {
            assert_eq!(s.history.as_deref(), Some("on"), "a new space starts its own history");
            assert!(root.join("brand-one/.git").is_dir());
        }
        assert_eq!(reg.resolve(None).unwrap(), "brand-one", "one space of yours is implied");
        assert_eq!(reg.spaces.keys().next().unwrap(), "brand-one", "yours come first");

        let c = reg.create("Brand Two", "@ecommerce").unwrap();
        let manifest = std::fs::read_to_string(root.join("brand-two/ontology.yaml")).unwrap();
        assert!(manifest.starts_with("name: Brand Two\n"), "copied manifest takes the name as it was typed: {}", manifest);
        assert!(root.join("brand-two/types").is_dir());
        // state folders are not copied; the new space's own holds only the line that hides it from git
        let state: Vec<String> = std::fs::read_dir(root.join("brand-two/.lorefile")).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        assert!(state.iter().all(|f| f == ".gitignore"), "state folders are not copied: {:?}", state);
        assert_eq!(c.group, "space");
        assert!(reg.resolve(None).is_err(), "two of yours: the caller must say which");
        assert!(reg.create("brand two", "blank").is_err(), "same slug twice is refused");
        assert!(reg.create("Nope", "@nothing").is_err());

        let loaded = reg.get("brand-two").unwrap();
        assert!(loaded.report.ok());
        assert!(reg.get("@shopify").unwrap().report.ok());
        let summaries = reg.summaries();
        assert_eq!(summaries[0]["id"], "brand-one");
        assert!(summaries.iter().any(|s| s["id"] == "@google-ads" && s["group"] == "pack"));

        // a second discovery sees the folders that were created
        let reg2 = Registry::discover(&root, false, false).unwrap();
        assert_eq!(reg2.user_spaces().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---------------- what a build carries (#33) ----------------

    fn folders(of: &str) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(of)).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
        out.sort();
        out
    }

    #[test]
    #[cfg(feature = "cli")]
    fn the_program_carries_every_example_and_pack() {
        let mut carried: Vec<String> = builtin_names().into_iter().map(|(n, _)| n).collect();
        carried.sort();
        let mut all = folders("examples");
        all.extend(folders("packs"));
        all.sort();
        assert_eq!(carried, all, "the program carries every example and every pack, choose-packs or not");
        assert_eq!(builtin::ALL_PACKS, folders("packs").as_slice());
        assert!(!pack_left_out("stripe") && !pack_left_out("nope"));
    }

    #[test]
    #[cfg(not(feature = "cli"))]
    fn the_library_alone_carries_no_example() {
        let examples: Vec<(String, String)> = builtin_names().into_iter().filter(|(_, g)| g == "example").collect();
        assert!(examples.is_empty(), "{:?}", examples);
        assert_eq!(builtin::ALL_PACKS, folders("packs").as_slice(), "every pack is named, carried or not");
    }

    // ---------------- the fingerprint (#39) ----------------

    /// What 0.4.1 compared: (files, bytes, newest modified time).
    fn old_fingerprint(dir: &Path) -> (usize, u64, u128) {
        let mut out = (0usize, 0u64, 0u128);
        for e in walkdir::WalkDir::new(dir).into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(name.starts_with('.') || name == "data" || name == "target")
        }) {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_file() && (name.ends_with(".yaml") || name.ends_with(".yml")) {
                let m = e.metadata().unwrap();
                out.0 += 1;
                out.1 += m.len();
                out.2 = out.2.max(m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
            }
        }
        out
    }

    fn set_time(path: &Path, t: std::time::SystemTime) {
        std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
    }

    fn write_at(path: &Path, text: &str, t: std::time::SystemTime) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(path, text).unwrap();
        set_time(path, t);
    }

    fn hours_ago(h: u64) -> std::time::SystemTime {
        std::time::SystemTime::now() - std::time::Duration::from_secs(h * 3600)
    }

    #[test]
    fn a_same_size_edit_with_an_older_time_changes_the_fingerprint() {
        let d = scratch("fp-same-size");
        write_at(&d.join("glossary.yaml"), "glossary:\n  - { term: drop, means: Product, description: A drop is a product launch. }\n", hours_ago(30));
        write_at(&d.join("ontology.yaml"), "name: shop\nformat: 5\n", hours_ago(1));
        let (old, before) = (old_fingerprint(&d), fingerprint(&d));
        // the sync tool writes the same number of bytes, with yesterday's time
        write_at(&d.join("glossary.yaml"), "glossary:\n  - { term: drop, means: Product, description: A drop is a timed discount. }\n", hours_ago(24));
        assert_eq!(old_fingerprint(&d), old, "0.4.1's three numbers are all the same: it never saw this edit");
        assert_ne!(fingerprint(&d), before, "the fingerprint sees it");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rename_changes_the_fingerprint() {
        let d = scratch("fp-rename");
        let t = hours_ago(5);
        write_at(&d.join("ontology.yaml"), "name: shop\nformat: 5\n", t);
        write_at(&d.join("types/a.yaml"), "entity: A\n", t);
        let before = fingerprint(&d);
        std::fs::rename(d.join("types/a.yaml"), d.join("types/b.yaml")).unwrap();
        set_time(&d.join("types/b.yaml"), t);
        assert_eq!(old_fingerprint(&d).0, 2);
        assert_ne!(fingerprint(&d), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_files_that_swap_sizes_and_times_change_the_fingerprint() {
        let d = scratch("fp-swap");
        let (ta, tb) = (hours_ago(10), hours_ago(20));
        write_at(&d.join("a.yaml"), "name: a\n", ta);
        write_at(&d.join("b.yaml"), "name: bbbbbb\n", tb);
        let (old, before) = (old_fingerprint(&d), fingerprint(&d));
        write_at(&d.join("a.yaml"), "name: bbbbbb\n", tb);
        write_at(&d.join("b.yaml"), "name: a\n", ta);
        assert_eq!(old_fingerprint(&d), old, "count, total and newest are the same");
        assert_ne!(fingerprint(&d), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_untouched_folder_keeps_its_fingerprint() {
        let d = scratch("fp-untouched");
        write_at(&d.join("ontology.yaml"), "name: shop\nformat: 5\n", hours_ago(3));
        write_at(&d.join("types/order.yaml"), "entity: Order\n", hours_ago(2));
        assert_eq!(fingerprint(&d), fingerprint(&d));
        assert_eq!(fingerprint(&d), fingerprint_all(&[d.clone()]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rows_notes_and_lorefile_state_do_not_count() {
        let d = scratch("fp-ignored");
        write_at(&d.join("ontology.yaml"), "name: shop\nformat: 5\n", hours_ago(3));
        let before = fingerprint(&d);
        write_at(&d.join("data/orders.yaml"), "rows: 1\n", hours_ago(1));
        write_at(&d.join("data/orders.csv"), "id\n1\n", hours_ago(1));
        write_at(&d.join(".lorefile/proposals/p-1.yaml"), "x: 1\n", hours_ago(1));
        write_at(&d.join("NOTES.md"), "# notes\n", hours_ago(1));
        write_at(&d.join("target/x.yaml"), "x: 1\n", hours_ago(1));
        assert_eq!(fingerprint(&d), before, "rows, notes and Lorefile's own state are no change to the definitions");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_used_space_is_watched() {
        let root = scratch("fp-used");
        let thing = |text: &str| format!("entity: Thing\ndescription: {}\nproperties:\n  thing_id: {{ type: string, key: true, description: The id. }}\n", text);
        write_at(&root.join("core/ontology.yaml"), "name: core\nformat: 5\n", hours_ago(9));
        write_at(&root.join("core/types/thing.yaml"), &thing("A thing in the core."), hours_ago(9));
        write_at(&root.join("base/ontology.yaml"), "name: base\nformat: 5\nuses:\n  - space: core\n", hours_ago(8));
        write_at(&root.join("shop/ontology.yaml"), "name: shop\nformat: 5\nuses:\n  - space: base\n  - space: ../elsewhere\n  - space: /etc\n", hours_ago(7));
        let shop = root.join("shop");
        let l = Loaded::open(&shop, false).unwrap();
        assert_eq!(l.watch, vec![shop.clone(), root.join("base"), root.join("core")], "its own folder, then each space it uses; `..` and an absolute path add none");
        assert_eq!(l.ont.types["Thing"].description, "A thing in the core.");
        let slot = Slot::new(&shop, false, None, None);
        let (first, read) = slot.read().unwrap();
        assert!(read && first.ont.types["Thing"].description == "A thing in the core.");
        assert!(!slot.read().unwrap().1, "nothing changed: nothing is read");
        // an edit two spaces down, same size, an older time
        write_at(&root.join("core/types/thing.yaml"), &thing("A THING in the core."), hours_ago(20));
        let (now, read) = slot.read().unwrap();
        assert!(read, "a change in a used space is a change to the space");
        assert_eq!(now.ont.types["Thing"].description, "A THING in the core.");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #61: the registry tells, with the space's id, each time a new state replaces the kept one
    /// (what wakes a server's notification streams); never for a first read or a read with nothing new.
    #[test]
    fn a_new_state_is_told_and_a_first_read_is_not() {
        let root = scratch("on-change");
        let thing = |text: &str| format!("entity: Thing\ndescription: {}\nproperties:\n  thing_id: {{ type: string, key: true, description: The id. }}\n", text);
        write_at(&root.join("shop/ontology.yaml"), "name: shop\nformat: 5\n", hours_ago(9));
        write_at(&root.join("shop/types/thing.yaml"), &thing("A thing."), hours_ago(9));
        let mut reg = Registry::discover(&root, false, false).unwrap();
        let told: Arc<Mutex<Vec<String>>> = Arc::default();
        let t = told.clone();
        reg.on_change(Arc::new(move |id: &str| t.lock().unwrap().push(id.to_string())));
        reg.get("shop").unwrap();
        reg.get("shop").unwrap();
        assert!(told.lock().unwrap().is_empty(), "a first read and a read with nothing new are no change");
        write_at(&root.join("shop/types/thing.yaml"), &thing("A THING."), hours_ago(20));
        reg.get("shop").unwrap();
        reg.get("shop").unwrap();
        assert_eq!(*told.lock().unwrap(), ["shop"], "told once, with the space's id");
        let _ = std::fs::remove_dir_all(&root);
    }
}
