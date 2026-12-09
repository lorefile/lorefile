# Storage plug-in: keep a space in a store other than files and git (#72)

Status: build spec, written 2026-12-07 against main at a798749 (Lorefile 0.4.3, format 5). Covers issue #72 and its two open questions. Its own lane (lane W), after lane G (#54), whose `src/history/` module becomes the history half of the folder store. Decisions are recommended defaults for the owner to confirm at the pre-tag reviews.

Examples are made up (a 40-person company whose host app keeps 300 spaces in a database).

## Why

A space is a folder of YAML files in a git repository and the library reads and writes that folder directly: `Space::load` takes a folder (`src/api.rs:64-75`), the loader canonicalizes the root and walks it with `WalkDir` (`src/loader.rs:100-171`), `compose::apply` reads bases from disk, an edit writes a temp file and renames it (`edit::write_atomic`, `src/edit.rs:1013-1025`) and then runs git, proposals are JSON files under `.lorefile/proposals/` and the activity log is `.lorefile/activity.jsonl`. A host that keeps data in a database copies each space to a temp folder per request, loads it, copies changes back, and two requests at once can lose one.

Part of the idea exists: `Overrides` (`loader.rs:90-93`, a map of relative path → text or deletion) lets the loader read text from memory in place of a file, and the Ossie and RDF imports load a whole space from memory this way, against an empty scratch folder (`src/ossie.rs:2245-2255`, `src/rdf.rs:3205-3216`). What a store must also replace: cross-process mutual exclusion (today `.lorefile/decide.lock`, `trust.lock`, create_new files; `repo_lock` in-process), an atomic multi-file commit (temp+rename, the `writing` marker, one git commit), a change token (today the mtime fingerprint `fingerprint_all`), and compare-and-swap on the head (`update-ref` with the old value).

Rules kept: the YAML files stay the format (a store holds the same files as a folder would); the save gate stays the only writer (compile on today's text, refuse on error, write as one change, record); rule 11 (the library writes only through the gate; a store the host wrote is the host's); `.lorefile/` state stays out of the space's files; format 5 and verdicts untouched.

## Before and after

```rust
// before: a temp folder per request
let dir = tempdir()?; db.dump_space("acme", &dir)?; let space = Space::load(&dir)?; …; db.load_space("acme", &dir)?;

// after
let space = Space::open(Arc::new(MyDbStore::new(pool, "acme")))?;    // reads through the store
let check = space.check("refund_order", &inputs)?;                   // same answer as the folder
space.accept(&w, &Decider::person("Sam"))?;                          // store.commit(files, note) as one change
```

```
$ lorefile export --dir acme-shop --to acme.tar
Wrote 14 YAML files, 3 proposals, 220 history entries.
$ lorefile import --from acme.tar --into-store …   (the host's own program, through the library)
```

## 1. The change

### 1a. The trait (`[experimental]`, `src/api.rs`)

```rust
pub trait Store: Send + Sync + 'static {
    fn read(&self, rel: &str) -> Result<Option<String>, Error>;                  // a space file by relative path
    fn list(&self) -> Result<Vec<String>, Error>;                                // every YAML file, relative paths
    fn version(&self) -> Result<Rev, Error>;                                     // a change token for the whole space
    fn commit(&self, files: &[(String, Option<String>)], note: &CommitNote, expect: Option<&Rev>) -> Result<Rev, Error>;
    fn history(&self, rel: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> { Ok(vec![]) }   // optional
    fn state(&self) -> &dyn StateStore;                                          // proposals, activity, locks
}
pub trait StateStore: Send + Sync {
    fn proposals(&self) -> Result<Vec<String>, Error>; fn proposal(&self, id: &str) -> Result<Option<String>, Error>;
    fn put_proposal(&self, id: &str, json: &str, expect_new: bool) -> Result<(), Error>;
    fn append_activity(&self, line: &str) -> Result<(), Error>; fn activity(&self, limit: usize) -> Result<Vec<String>, Error>;
    fn lock(&self, name: &str) -> Result<LockGuard, Error>;                       // decide, trust; a named guard type, released on drop (clippy refuses `dyn Drop`)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct Rev(pub String);
#[derive(Debug, Clone)] pub struct CommitNote { pub author: String, pub summary: String, pub reason: String, pub accepted_by: Option<String>, pub at: String }
#[derive(Debug, Clone, Serialize)] #[non_exhaustive] pub struct HistoryEntry { pub rev: Rev, pub at: String, pub author: String, pub summary: String, pub files: Vec<String> }   // a public mirror of #54's crate-private `history::Entry`
pub struct LockGuard(..);   // private field; releases the lock on drop
impl Space { pub fn open(store: Arc<dyn Store>) -> Result<Space, Error>; }
pub struct FolderStore { .. }  impl FolderStore { pub fn new(dir: impl AsRef<Path>) -> Result<FolderStore, Error>; }   // files + history::current()
```

### 1b. How the code reaches it

- The loader gets a `Source` behind which `load_with` lists and reads (`std::fs` for `FolderStore`, the trait for others); `Overrides` stays as the in-memory layer on top. `compose::apply` reads a base's files through the same `Source`; a base must be in the same store (`uses: {space: …}` across stores is out of scope, as the issue says, and refused with a sentence).
- `Loaded` keeps `Rev` from `store.version()` in place of the mtime fingerprint; `is_stale`/`refresh` compare revisions.
- The save gate: `apply_files` compiles with `Overrides` (unchanged), then calls `store.commit(files, note, Some(&rev_loaded_from))` instead of temp+rename+git; a `Conflict` from the store becomes the existing "the space changed since you looked" refusal (decision 2).
- Proposals and activity go through `StateStore`; `decide::accept` takes `state.lock("decide")`.
- `FolderStore` is today's behaviour: `std::fs` reads, `write_atomic` + `history::current().commit`, JSON files, `activity.jsonl`, `SpaceLock` files. Nothing changes for the command line, the page or `Space::load` (which is `Space::open(Arc::new(FolderStore::new(dir)?))`).
- Branch-based review stays folder-only (decision 1): on another store, a proposal waits without a branch and Accept writes without a merge, as `--no-commit-edits` does today; the page says so on the proposal.
- Export and import between stores: `lorefile export --to <tar>` writes the YAML files, the proposals and the history entries a store gives; `Space::import_tar` reads one into an *empty* store through the save gate (every file compiled together, refused if the space would have an error, then one `commit`), and is added to rule 11's list of library write paths (section 4).

## 2. Decisions

1. **Does branch-based review stay folder-only?** (Issue question 1.) Chosen: yes in this release; a store without branches queues proposals without one. Alternative: a `BranchStore` extension trait. Reason: branches are git plumbing (`src/branch.rs`) and every other store will have its own idea of a draft; the page's area-by-area accept works without a branch today for a folder with history off.
2. **Does `commit` return a conflict, or does the store lock?** (Issue question 2.) Chosen: compare-and-swap: `commit` takes the revision the caller loaded and returns `Error::Conflict` when the store has moved; the store serializes its own writers however it likes. Alternative: a lock the library takes. Reason: a database already serializes; a lock held across a network is what loses changes.
3. **Stage it.** Chosen: three steps that each ship on their own: read-only `Space::open` (load, validate, summary, check, where_is, plan); then writes (`propose`, `accept`, `dismiss`, proposals and activity through `StateStore`); then `history` on the page for a store that offers it. Reason: the first step alone removes the temp-folder copy for every read.
4. **No database store in this crate.** The issue says so; `FolderStore` and an in-memory `MemoryStore` (for tests and for the import path) are the two shipped.

## 3. Tests

- `MemoryStore` in `tests/support/`: load the `format5-everything` fixture from memory and compare every answer (`validate`, `summary`, `check` on the pinned verdict spaces, `where_is`) with `Space::load` on the folder: identical, byte for byte where text, value for value where JSON.
- Writes: `propose` → a proposal in the state store; `accept` → one `commit` call with every file of the change and the note; a `Conflict` from the store surfaces as the stale refusal and writes nothing; two accepts at once on a `MemoryStore` with a real mutex both end consistently.
- `FolderStore` is byte-identical to today: every existing test passes untouched (it is the default under `Space::load`).
- Export to tar and import into a `MemoryStore` round-trips files, proposals and history entries.
- `stability/api.txt` regenerated (additions only); the surface test's "no internal type leaks" holds (`Rev`, `HistoryEntry`, `CommitNote`, `LockGuard` are the library's own).

## 4. Docs

README "Use it from Rust" (a "Where the files live" paragraph), PRODUCTION.md §2 (a fourth option: a store the host provides), STABILITY.md rule 11 (a store the library writes through is the host's; `FolderStore` keeps every sentence about git; `Space::import_tar` joins the list of write paths, through the gate, into an empty store only), ARCHITECTURE.md (the loader's `Source`), CHANGELOG ("Added", library, experimental).

## 5. Build steps (after #54 is on main)

1. `Source` in the loader and compose; `FolderStore`; every test green and `stability/*.txt` unchanged (a pure refactor commit).
2. `Store`, `Rev`, `Space::open`, `MemoryStore`; the read-only comparison tests.
3. `StateStore`, writes through `commit` with CAS, locks; the write tests.
4. `history` on the page; export/import tar.
5. Docs, `api.txt`.

## 6. Watch out

1. `load_with` canonicalizes the root and `safe_rel_path` fences paths; a store's `list()` must be fenced the same way (no `..`, no absolute paths) before any `read`.
2. `spaces::lorefile_dir` creates `.lorefile/` on read paths today (library spec watch-out 5); a store must never be asked to create state on a read.
3. The `writing` marker and `wait_for_writes` are how a second process sees a save whole; with a store, the CAS revision is that guarantee; `Slot` must not call `fingerprint_all` on a store-backed space.
4. `Space` is `Clone + Send + Sync` (asserted in `src/surface.rs:1723-1729`); `Arc<dyn Store>` keeps that.
5. `#54`'s `History` trait is the folder store's history; do not define a second git abstraction. If #54 is not merged when this lane starts, build `FolderStore` on today's `edit::` functions and switch in one commit when it lands.

## 7. Out of scope

A database store in this crate; `uses:` across two stores; branches and drafts on a non-folder store; the hosted service.
