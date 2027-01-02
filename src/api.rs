//! The library's whole public API (`specs/2026-12-03-library-crate.md`). Every public item of the
//! crate is defined here, and `stability/api.txt` lists them, generated from this file.
//!
//! Each function wraps what the program does today. `check`, `summary`, `where_is`, `propose` and
//! `learn_run` go through MCP's own tool path (`mcp::Server::call_tool`), so a private definition
//! is held back by the same code that holds it back for MCP; `plan` and `validate` call the internals
//! with the same guards; `accept` and `dismiss` call `decide`, the page's own Accept (and Accept all) and Set aside;
//! `export_markdown`, `markdown_notes` and `import_markdown` call what `lorefile export --markdown`
//! and `import --from-markdown` call.
//! The answers are the library's own types, filled from those answers, so the internal types can
//! keep changing.

use serde::Serialize;
use serde_json::{json, Value as Json};
use std::sync::Arc;

/// The version of this copy of Lorefile (its `Cargo.toml` version), and so of the packs compiled into it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The file format this copy reads and writes: 5 in every 0.4.x release.
pub const FORMAT: u32 = crate::schema::FORMAT;

/// One compiled space: a folder holding `ontology.yaml`, read and checked once.
///
/// Load it once, share it across threads (it is cheap to clone), and ask it many times. Its
/// definitions are a snapshot: to see a changed YAML file, call [`Space::refresh`] (or load it
/// again). Rows are read from the space's files at each check, and [`Space::plan`] and
/// [`Space::propose`] read a file's text when they are called.
///
/// By default every answer reads the space as an agent does: private definitions (format 5) are
/// left out, and a check holds back a private guardrail's name and words, never its result.
/// [`Space::include_private`] gives the same space answering with them shown.
///
/// A folder that is the working copy of a bucket (`ServeOptions::bucket`) is read as any other, and
/// what would change it is [`Error::Refused`]: only its server writes there, and the message says where
/// to send the change instead. An app that writes into that folder some other way, such as a store of
/// its own wrapped around it or `FolderStore` called directly, gets past the refusal and loses its writes
/// the same way: send them to the server's page or `/mcp`.
#[derive(Clone)]
pub struct Space {
    loaded: Arc<crate::spaces::Loaded>,
    private: bool,
    /// The host's callback ([`Space::on_event`]) and whether it asked for private detail
    /// ([`Space::events_private`]), kept through `include_private` and `refresh`.
    events: Option<crate::events::Sink>,
    events_private: bool,
    /// The files as this space's own last accept left them, shared by its clones: `refresh` tells
    /// no outside change for what it wrote itself.
    own: Arc<std::sync::Mutex<Option<crate::spaces::Fingerprint>>>,
    // lane B: rule functions
    /// The functions a guardrail reads with `app("name", …)` ([`Space::function`], #114), kept
    /// through `include_private` and `refresh`.
    functions: crate::rules::AppFunctions,
}

impl std::fmt::Debug for Space {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Space").field("dir", &self.loaded.dir).field("includes_private", &self.private).field("on_event", &self.events.is_some()).field("events_private", &self.events_private).field("functions", &self.functions.keys().collect::<Vec<_>>()).finish()
    }
}

impl Space {
    /// Read and compile one space folder (the one holding `ontology.yaml`).
    ///
    /// `uses:` bases resolve as in the program: a pack from the ones compiled into this crate, a
    /// space from the folder beside it. A space with errors still loads (see
    /// [`Space::validate`]). A format 4 space is read as format 5 in memory and keeps its
    /// verdicts; nothing is saved to it. While another process is saving the space, `load` waits
    /// for it (up to about 10 seconds) so it never reads half a save.
    ///
    /// ```
    /// let space = lorefile::Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
    /// assert!(space.validate().ok());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] when the folder holds no `ontology.yaml`, [`Error::NewerFormat`] when
    /// the space (or a base it uses) needs a newer Lorefile, [`Error::Io`] when it can't be read,
    /// [`Error::Refused`] when it uses a pack this build left out (the `choose-packs` feature):
    /// a space is never read without a pack it uses.
    pub fn load(dir: impl AsRef<std::path::Path>) -> Result<Space, Error> {
        let dir = dir.as_ref();
        if !dir.join("ontology.yaml").is_file() && !dir.join("ontology.yml").is_file() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        // the data path `lorefile check` takes (a DuckDB opened for the check that needs one), not the
        // servers' shared one, which says on stderr when DuckDB won't open: the library prints nothing
        let loaded = crate::spaces::Loaded::open(dir, false).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        if let Some(e) = refusal_of(&loaded) {
            return Err(e);
        }
        Ok(Space { loaded: Arc::new(loaded), private: false, events: None, events_private: false, own: Arc::default(), functions: Arc::default() })
    }

    /// \[experimental\] Read and compile a space kept in a [`Store`] (#72): your app's database, an
    /// object store, memory. The answers are [`Space::load`]'s for a folder holding the same files,
    /// byte for byte; every file is read at one [`Store::version`]. A [`FolderStore`] is read as
    /// [`Space::load`] reads its folder, the same code.
    ///
    /// The space then works as one loaded from a folder: [`Space::check`], [`Space::summary`],
    /// [`Space::plan`] and the rest answer the same; [`Space::propose`] keeps a proposal in the
    /// store's [`StateStore`]; [`Space::accept`] passes the change through the save gate and hands
    /// the store one [`Commit`], refused with nothing written if the store moved since the space was
    /// read for the accept. [`Space::is_stale`] compares the store's version. What only a folder
    /// has is refused in a sentence: `uses: {space: ..}` (a space in a store uses packs only), Push
    /// and Pull. A proposal never waits on a branch, and an accept never merges one.
    /// [`Space::dir`] is a name Lorefile gives the space, never a folder: nothing is read or written
    /// there.
    ///
    /// ```
    /// use lorefile::{MemoryStore, Space};
    /// use std::sync::Arc;
    /// let store = MemoryStore::new()
    ///     .with_file("ontology.yaml", "name: shop\nformat: 5\n")
    ///     .with_file("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n");
    /// let space = Space::open(Arc::new(store))?;
    /// assert!(space.validate().ok());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`Space::load`]: [`Error::NotFound`] when the store holds no `ontology.yaml` (its `dir` is
    /// the name Lorefile gave the space), [`Error::NewerFormat`], [`Error::Refused`] for a pack
    /// this build left out; the store's own error when it could not be read.
    pub fn open(store: Arc<dyn Store>) -> Result<Space, Error> {
        let any: &dyn std::any::Any = store.as_ref();
        if let Some(folder) = any.downcast_ref::<FolderStore>() {
            return Space::load(&folder.dir);
        }
        // a store that can't be read says so in its own words; one with no manifest holds no space
        let manifest = match store.read("ontology.yaml")? {
            Some(t) => Some(t),
            None => store.read("ontology.yml")?,
        };
        let bound = crate::store::bind(store, manifest.as_deref());
        if manifest.is_none() {
            return Err(Error::NotFound { dir: bound.root.clone() });
        }
        let loaded = crate::store::call(|| crate::spaces::Loaded::open(&bound.root, false).map_err(|e| Error::Io { message: format!("{:#}", e) }))?;
        if let Some(e) = refusal_of(&loaded) {
            return Err(e);
        }
        Ok(Space { loaded: Arc::new(loaded), private: false, events: None, events_private: false, own: Arc::default(), functions: Arc::default() })
    }

    /// \[experimental\] The space's past changes, newest first, at most `limit` (#72): a folder's
    /// own git history as the page's History lists it (none for a folder with no history of its
    /// own), or what its store's [`Store::history`] gives. Without [`Space::include_private`], a
    /// private name in a summary or a file reads `(private)`, as in every other answer.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when git or the store could not be read.
    pub fn history(&self, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        let entries = match &self.loaded.store {
            Some((b, _)) => b.store.history(None, limit)?,
            None => crate::store::folder::history(&self.loaded.dir, None, limit)?,
        };
        if self.private {
            return Ok(entries);
        }
        let l = &*self.loaded;
        Ok(entries.into_iter().map(|e| HistoryEntry { summary: l.scrub().generated(&e.summary), files: e.files.iter().map(|f| l.scrub().text(f)).collect(), ..e }).collect())
    }

    /// \[experimental\] Copy this space into an empty store (#72): your app's own, a
    /// [`MemoryStore`], or a [`FolderStore`] on an empty folder. Every YAML file this space is read
    /// from, as it is now, goes through the save gate as one change: compiled together as the
    /// space they make, refused if that space would have an error, then handed to the store as one
    /// [`Commit`] by the person who decides (a folder that is its own git repository gets one
    /// commit). The grades go as they are. Then each proposal still waiting is kept in the new
    /// store's [`StateStore`] under its id (one that waited on a branch waits without one), and
    /// the list of past changes this space came with, if it was loaded from a file or copied itself
    /// ([`StateStore::earlier`]; without [`Space::include_private`], a name in it that was private here
    /// once reads `(private)`). Its own history and its activity log stay where they are. Returns
    /// the space read from the new store.
    ///
    /// A space with private definitions, or with a waiting proposal that would add one, is copied only
    /// through [`Space::include_private`]: a copy carries every file and every waiting proposal,
    /// private ones too, so it is asked for by name.
    ///
    /// ```
    /// use lorefile::{Decider, MemoryStore, Space};
    /// use std::sync::Arc;
    /// let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce");
    /// let folder = Space::load(dir)?;
    /// // its rows stay in the folder: the store reads them there
    /// let store = Arc::new(MemoryStore::new().with_rows(dir));
    /// let copy = folder.copy_to(store.clone(), &Decider::person("Sam"))?;
    /// assert!(store.files().contains_key("ontology.yaml"));
    /// assert_eq!(copy.validate().diagnostics().len(), folder.validate().diagnostics().len());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name that is not a person's, a store that holds a file already, a
    /// space in an older format (W157: migrate it first), a space with private definitions asked
    /// (or with a waiting proposal that would add one) without [`Space::include_private`], or a store
    /// that did not take the change. [`Error::Invalid`] when the space has an error (nothing is
    /// written). [`Error::Io`] when this space or the store can't be read: nothing is written, unless
    /// the message says the files were copied. Then the store took the files and failed on a
    /// proposal or on the list of past changes, and the message names what did not come along; a second copy into that
    /// store is refused, since it holds files.
    pub fn copy_to(&self, to: Arc<dyn Store>, decider: &Decider) -> Result<Space, Error> {
        let (by, _) = decider.by()?;
        // always watched: the store is this space's, or the one it is copied to
        self.scoped(|| crate::store::call(|| self.copy_now(to, &by)))
    }

    fn copy_now(&self, to: Arc<dyn Store>, by: &str) -> Result<Space, Error> {
        let now = self.read_again()?;
        if let Some(message) = now.ont.older_refusal() {
            return Err(Error::Refused { message });
        }
        if !self.private && !now.private_set().is_empty() {
            return Err(Error::Refused { message: "This space has private definitions, and a copy carries every file, private ones too: copy it through include_private(). Nothing was written.".into() });
        }
        if to.list()?.iter().any(|f| f.ends_with(".yaml") || f.ends_with(".yml")) {
            return Err(Error::Refused { message: "That store holds files already: a space is copied into an empty store only, so nothing is written over. Nothing was written.".into() });
        }
        // every YAML file this space is read from, as it is now, through its own store or folder
        let names = match &now.store {
            Some((b, _)) => crate::store::listed(b).map_err(|message| Error::Io { message })?,
            None => crate::store::folder::list(&now.dir)?,
        };
        let mut files: Vec<(String, Option<String>)> = Vec::new();
        for rel in names {
            let text = crate::store::read(&now.dir, &rel).map_err(|e| Error::Io { message: format!("reading {}: {}", rel, e) })?;
            if !text.trim().is_empty() {
                files.push((rel, Some(text)));
            }
        }
        if files.is_empty() {
            return Err(Error::Refused { message: "This space has no file to copy. Nothing was written.".into() });
        }
        // what still waits, oldest first, without a branch the new store doesn't hold. Read before
        // anything is written: a read that fails after it would leave them behind without a word
        let waiting: Vec<crate::proposals::Proposal> = crate::proposals::waiting(&now.dir).into_iter().rev().filter(|p| p.status == "pending").map(|p| crate::proposals::Proposal { branch: None, ..p }).collect();
        let mut earlier = match &now.store {
            Some((b, _)) => b.store.state().earlier()?,
            None => crate::store::folder::earlier(&now.dir)?,
        };
        // the list as the export masks it: it may name what was private here once
        if !self.private && !earlier.is_empty() {
            let once = crate::edit::once_private(&now.dir).map_err(|why| Error::Refused { message: format!("The past changes this space came with could not be checked for names that were private once ({}): copy the space through include_private(), which carries the list as it is. Nothing was written.", why.trim_end_matches('.')) })?;
            for e in earlier.iter_mut() {
                crate::store::past::hide(&mut e.summary, &mut e.files, now.scrub(), &once);
            }
        }
        if !self.private {
            for p in &waiting {
                if private_proposal(&now, p) {
                    return Err(Error::Refused { message: format!("The waiting proposal {} would add a private definition, and a copy carries every proposal that waits: copy the space through include_private(), or decide on that one first. Nothing was written.", p.id) });
                }
            }
        }
        // a folder is not written through a store's commit, which would ask this itself
        if let Some(message) = crate::store::failure() {
            return Err(Error::Io { message });
        }
        // the target, as the save gate writes it: a folder by its path, any other store by its anchor
        let any: &dyn std::any::Any = to.as_ref();
        let folder = any.downcast_ref::<FolderStore>().map(|f| f.dir.clone());
        if let Some(dir) = &folder {
            if dir.canonicalize().ok() == now.dir.canonicalize().ok() {
                return Err(Error::Refused { message: "That is this space's own folder. Nothing was written.".into() });
            }
        }
        let bound = match &folder {
            Some(_) => None,
            None => Some(crate::store::bind(to.clone(), files.iter().find(|(f, _)| f == "ontology.yaml" || f == "ontology.yml").and_then(|(_, t)| t.as_deref()))),
        };
        let root = match (&folder, &bound) {
            (Some(dir), _) => dir.clone(),
            (None, Some(b)) => b.root.clone(),
            _ => unreachable!("a folder or a store"),
        };
        let edit = accept_edit(&root);
        let summary = format!("Copy the space {} ({} files)", crate::events::folder_name(&now.dir), files.len());
        let note = crate::edit::Note { via: by, summary: &summary, reason: "", keep_grades: true, ..Default::default() };
        let n = files.len().to_string();
        let out = crate::edit::apply_files(&root, edit, &crate::validate::Report::default(), &files, &note, Some(("copy", &format!("{} files", n))));
        if let Some(why) = &out.refused {
            return Err(Error::Refused { message: why.clone() });
        }
        if !out.written {
            return Err(Error::Invalid { diagnostics: diagnostics(&json!(out.diagnostics)) });
        }
        // the files are in: from here an error says what came along and what did not
        let (mut left, mut why): (Vec<&str>, Option<String>) = (Vec::new(), None);
        for p in &waiting {
            let kept = serde_json::to_string_pretty(p).map_err(|e| e.to_string()).and_then(|t| to.state().put_proposal(&p.id, &t, true).map_err(|e| e.to_string()));
            if let Err(e) = kept {
                left.push(&p.id);
                why.get_or_insert(e);
            }
        }
        let again = if left.is_empty() { "use it without that list" } else { "open it with Space::open and propose these again" };
        let proposals = waiting.len() - left.len();
        if !earlier.is_empty() {
            if let Err(e) = to.state().put_earlier(&earlier) {
                left.push("the past changes it came with");
                why.get_or_insert(e.to_string());
            }
        }
        // event: space_changed, from the save (edit::apply_files)
        crate::proposals::log(&root, by, &format!("copied the space here from {} ({} files)", crate::events::folder_name(&now.dir), n), "ontology.yaml");
        drop(bound);
        let moved = format!("The space's files ({}) were copied, and {} of its {} waiting proposals", n, proposals, waiting.len());
        if let Some(why) = why {
            return Err(Error::Io { message: format!("{}. Not copied: {} ({}). The new store holds the files now, so a second copy into it is refused: {}, or empty it and copy once more.", moved, left.join(", "), why, again) });
        }
        let copy = Space::open(to).map_err(|e| Error::Io { message: format!("{}, all of it, but the new store could not be read back ({}): open it with Space::open.", moved, e) })?;
        Ok(Space { private: self.private, events: self.events.clone(), events_private: self.events_private, functions: self.functions.clone(), ..copy })
    }

    /// The same space, answering with its private definitions shown and tagged, as MCP answers a
    /// caller who asks with `include_private: true`. Nothing is read again.
    pub fn include_private(&self) -> Space {
        Space { private: true, ..self.clone() }
    }

    /// \[experimental\] The same space, telling `f` each [`Event`] its calls cause (#74): a
    /// proposal queued ([`Space::propose`], [`Space::learn_run`], [`Space::import_markdown`]),
    /// accepted ([`Space::accept`]) or set aside ([`Space::dismiss`]), a check
    /// ([`Space::check`]), a save, and a change made outside that [`Space::refresh`] found.
    /// Nothing is read again, and [`Space::include_private`] and [`Space::refresh`] keep it.
    ///
    /// `f` is called on the caller's thread, once the call's write or answer is complete and
    /// before the call returns, never while Lorefile holds a lock: queue the event and return (a
    /// slow `f` makes the call slow). An event reads the space as a caller who may not see private
    /// definitions does, even through [`Space::include_private`]: a file that holds or names one
    /// reads `(private)`, and so on ([`Event`]); [`Space::events_private`] asks for the names.
    /// `.lorefile/activity.jsonl` is written as before; an event is a second, typed record beside
    /// it.
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-on-event-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # std::fs::create_dir_all(tmp.join("types")).unwrap();
    /// # std::fs::write(tmp.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(tmp.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    /// use lorefile::{Change, Event, Note, Space};
    /// use std::sync::{mpsc, Arc, Mutex};
    /// let (tx, rx) = mpsc::channel::<Event>();
    /// let tx = Mutex::new(tx);
    /// let space = Space::load(&tmp)?.on_event(Arc::new(move |e: &Event| {
    ///     let _ = tx.lock().unwrap().send(e.clone());
    /// }));
    /// let change = Change::ops([serde_json::json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." })]);
    /// space.propose(&change, &Note::new("Support says purchase").from_agent("shop-assistant"))?;
    /// let event = rx.try_recv().unwrap();
    /// assert_eq!(event.kind(), "proposal_created");
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    pub fn on_event(&self, f: Arc<dyn Fn(&Event) + Send + Sync>) -> Space {
        Space { events: Some(f), ..self.clone() }
    }

    /// \[experimental\] The same space, its events ([`Space::on_event`]) carrying private
    /// definitions' names and words when `yes`: a summary as written, each file named, a private
    /// action by its name. Off by default: an event may be shipped to a log or a collector that
    /// is not the person who may see private definitions. Nothing is read again.
    pub fn events_private(&self, yes: bool) -> Space {
        Space { events_private: yes, ..self.clone() }
    }

    /// Whether this space answers with private definitions shown ([`Space::include_private`]).
    pub fn includes_private(&self) -> bool {
        self.private
    }

    /// The folder it was read from. For a space kept in a store ([`Space::open`]), a name Lorefile
    /// gives it, never a folder: nothing is read or written there.
    pub fn dir(&self) -> &std::path::Path {
        &self.loaded.dir
    }

    /// Whether a file this space was read from looks different on disk now: a YAML file of its
    /// folder, or of a space it uses, was added, removed, renamed, or changed in size or in
    /// modified time. Reads no file's contents and starts no process. Rows (`data/`) and
    /// `.lorefile/` don't count: rows are read at each check, and a proposal changes no
    /// definition. It can say `true` when no answer would change (a file saved again as it was),
    /// and it does not see a file rewritten with the same name, size and modified time.
    ///
    /// For a space kept in a store, whether [`Store::version`] says another version now (true too
    /// when the store can't say).
    pub fn is_stale(&self) -> bool {
        self.loaded.fp != self.print_now()
    }

    /// The fingerprint of the files as they are now: the folders' (`watch`), or the store's version.
    fn print_now(&self) -> crate::spaces::Fingerprint {
        match self.loaded.store_version() {
            None => crate::spaces::fingerprint_all(&self.loaded.watch),
            Some(Ok(rev)) => crate::spaces::rev_print(&rev),
            // the store can't say: never the version this space holds
            Some(Err(_)) => (0, 0, 0),
        }
    }

    /// This space as its files are now. When nothing changed ([`Space::is_stale`] is false) it
    /// reads nothing and returns this same space. Otherwise it reads the folder again, as
    /// [`Space::load`] does, and answers with private definitions shown only if this one does.
    /// This space is not changed: it keeps answering from what it read.
    ///
    /// ```
    /// let mut space = lorefile::Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
    /// if space.is_stale() {
    ///     space = space.refresh()?;
    /// }
    /// # assert!(!space.is_stale());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`Space::load`]: [`Error::NotFound`] when the folder or its `ontology.yaml` is gone,
    /// [`Error::NewerFormat`] when it now needs a newer Lorefile, [`Error::Io`] when a file can't
    /// be read.
    pub fn refresh(&self) -> Result<Space, Error> {
        if !self.is_stale() {
            return Ok(self.clone());
        }
        let now = self.print_now();
        self.scoped(|| self.watched(|| {
            let fresh = self.reload()?;
            // a change this space's own accept made was told when it was saved; compared, never
            // taken, so a second handle on the space (a clone, `include_private()`) agrees
            let own = *self.own.lock().unwrap_or_else(|e| e.into_inner());
            if own != Some(now) {
                crate::events::emit(&self.loaded.dir, crate::events::outside()); // event: no activity line (an edit outside Lorefile)
            }
            Ok(Space { loaded: fresh.loaded, ..self.clone() })
        }))
    }

    /// This space read again, as it was first read: its folder as [`Space::load`] reads it, or its
    /// store through the binding this space holds.
    fn reload(&self) -> Result<Space, Error> {
        if self.loaded.store.is_none() {
            return Space::load(&self.loaded.dir);
        }
        let dir = &self.loaded.dir;
        if !crate::store::is_file(dir, "ontology.yaml") && !crate::store::is_file(dir, "ontology.yml") {
            return Err(Error::NotFound { dir: dir.clone() });
        }
        let loaded = crate::spaces::Loaded::open(dir, false).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        if let Some(e) = refusal_of(&loaded) {
            return Err(e);
        }
        Ok(Space { loaded: Arc::new(loaded), private: false, events: None, events_private: false, own: Arc::default(), functions: Arc::default() })
    }

    /// Run `f` with this space's callback collecting what it emits, told once `f` is done.
    fn scoped<T>(&self, f: impl FnOnce() -> T) -> T {
        let hook = self.events.as_ref().map(|sink| crate::events::Hook { sink: sink.clone(), private: self.events_private });
        // lane B: rule functions (the ones `app(…)` may call during this call)
        crate::events::scoped(hook.as_ref(), None, || crate::rules::with_app_functions(Some(&self.functions), f))
    }

    /// Run one call that reads this space again: for a space kept in a store (#72), a store call that
    /// fails inside it fails the call in the store's words, with nothing written after it
    /// (`store::call`). A folder's call runs as it is.
    fn watched<T>(&self, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        match &self.loaded.store {
            Some(_) => crate::store::call(f),
            None => f(),
        }
    }

    /// Every E and W code, as `lorefile validate` gives them. Without
    /// [`Space::include_private`], a diagnostic about a private definition keeps its code and
    /// level and holds back its words.
    pub fn validate(&self) -> Report {
        let l = &*self.loaded;
        // lane B: rule functions (no W170 for a function this space was given)
        let mut j = json!({ "diagnostics": crate::validate::without_known_app_functions(&l.ont, &l.report.diags, &self.function_names()) });
        hold_back_private_files(&mut j, self.private, true);
        if !self.private {
            crate::private::hold_back_diags(&mut j, l.private_set(), l.scrub());
            // and MCP's last guard over all of it: a `pair` side, a file under `private/`
            j["diagnostics"] = l.scrub().json_generated(j["diagnostics"].take(), &[]);
            // there is no change in a `validate()`: the held-back line says so in its own words
            for d in j["diagnostics"].as_array_mut().into_iter().flatten() {
                for error in [true, false] {
                    if d["message"].as_str() == Some(crate::private::held_back_diag(error)) {
                        d["message"] = json!(held_back_in_space(error));
                    }
                }
            }
        }
        Report { diagnostics: diagnostics(&j["diagnostics"]) }
    }

    /// The Markdown an agent loads into its context, as MCP `summary` answers (without the
    /// History line, which reads git).
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with the sentence MCP says, for an area that isn't there or an empty
    /// task.
    pub fn summary(&self, ask: &SummaryAsk) -> Result<String, Error> {
        let mut args = json!({});
        if let Some(a) = &ask.area {
            args["area"] = json!(a);
        }
        if let Some(t) = &ask.task {
            args["task"] = json!(t);
        }
        if let Some(n) = ask.max_words {
            args["max_words"] = json!(n);
        }
        self.call("summary", args, crate::mcp::LIBRARY_VIA)
    }

    /// May this action run with these inputs? The answer `lorefile check` and MCP `validate`
    /// give. Rows are read where the program reads them: inline, from the space's `instances:`
    /// and csv files, and from its parquet and duckdb files with the `duckdb` feature; never from
    /// a remote system. `LOREFILE_NOW` sets the clock `today()` and `now()` read, as in the
    /// program.
    ///
    /// ```
    /// use lorefile::{Inputs, Space, Verdict};
    /// let space = Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
    /// let order = serde_json::json!({ "order_id": "O-9", "status": "delivered", "total_usd": 50.0, "is_first_order": true });
    /// let check = space.check("cancel_order", &Inputs::new().set("order", order))?;
    /// assert_eq!(check.verdict, Verdict::Fail);
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for an action that isn't there, or an input it doesn't take. Without
    /// [`Space::include_private`], a private action is answered as one that isn't there.
    pub fn check(&self, action: &str, inputs: &Inputs) -> Result<Check, Error> {
        let mut args = json!({ "action": action, "inputs": inputs.values, "kinds": inputs.kinds, "metrics": inputs.metrics });
        if let Some(c) = &inputs.caller {
            args["caller"] = json!(c);
        }
        let text = self.call_as("validate", args, crate::mcp::LIBRARY_VIA, inputs.verified.as_ref())?;
        let j = parse(&text)?;
        Ok(Check::of(&j))
    }

    /// Where an entity's rows live, as `lorefile where` and MCP `where_is` answer.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for an entity that isn't there. Without [`Space::include_private`], a
    /// private one is answered as one that isn't there.
    pub fn where_is(&self, entity: &str) -> Result<WhereIs, Error> {
        let text = self.call("where_is", json!({ "type": entity }), crate::mcp::LIBRARY_VIA)?;
        let j = parse(&text)?;
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
        Ok(WhereIs { entity: s("type").unwrap_or_else(|| entity.to_string()), connection: s("connection"), source_kind: s("kind"), table: s("table"), readable_here: j.get("readable_here").and_then(|v| v.as_bool()), hint: s("hint"), detail: j })
    }

    /// What a change would write, compiled and checked with the space. Writes nothing: the folder
    /// is byte for byte the same afterwards, and no `.lorefile/` appears.
    ///
    /// Without [`Space::include_private`], a file that holds or names a private definition shows
    /// no text ([`PlannedFile::held_back`]), and a refusal or the summary says `(private)` where
    /// [`Space::propose`] does. Either way, a value `validate` flags as a possible secret (W130)
    /// never shows.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for an op that doesn't plan, a space in an older format (W157), or
    /// (without [`Space::include_private`]) an op that touches a private definition.
    pub fn plan(&self, change: &Change) -> Result<Plan, Error> {
        self.watched(|| self.plan_now(change))
    }

    fn plan_now(&self, change: &Change) -> Result<Plan, Error> {
        let l = &*self.loaded;
        let ont = &l.ont;
        // what MCP's last guard does to every answer (`Server::scrubbed`): a private name in Lorefile's
        // own words reads `(private)`, for a caller who didn't ask to see them
        let say = |m: String| if self.private { m } else { l.scrub().generated(&m) };
        if !self.private {
            if let Some(n) = change.ops.iter().find_map(|op| crate::private::touched_by_op(ont, l.private_set(), op)) {
                return Err(Error::Refused { message: crate::private::not_shown(&n) });
            }
        }
        if let Some(message) = ont.older_refusal() {
            return Err(Error::Refused { message });
        }
        let plan = crate::patch::plan_many(ont, &change.ops).map_err(|e| Error::Refused { message: say(format!("{} (nothing was written)", e)) })?;
        let sentences = plan.sentences();
        let summary = if sentences.len() == 1 { sentences[0].clone() } else { format!("{} changes: {}", sentences.len(), sentences.join("; ")) };
        let label = if plan.kinds.len() == 1 { Some((plan.kinds[0].0.as_str(), plan.kinds[0].1.as_str())) } else { None };
        let line = crate::edit::agent_line(crate::mcp::LIBRARY_VIA, &summary);
        // edits off: compiled and checked, never written
        let note = crate::edit::Note { via: crate::mcp::LIBRARY_VIA, summary: &line, reason: "", loaded: Some(ont), ..Default::default() };
        let out = crate::edit::apply_many(&ont.root, crate::edit::EditConfig::default(), &l.report, &plan.files, &note, label);
        if let Some(why) = &out.refused {
            return Err(Error::Refused { message: say(format!("{}: {}", out.file, why)) });
        }
        let mut j = json!({ "diagnostics": out.diagnostics });
        hold_back_private_files(&mut j, self.private, false);
        if !self.private {
            crate::private::hold_back_diags(&mut j, l.private_set(), l.scrub());
            j["diagnostics"] = l.scrub().json_generated(j["diagnostics"].take(), &[]);
        }
        let files = plan.files.iter().map(|(path, after)| planned_file(l, self.private, path, after)).collect();
        Ok(Plan { ok: out.ok, summary: if self.private { summary } else { l.scrub().text(&summary) }, files, diagnostics: diagnostics(&j["diagnostics"]) })
    }

    /// Queue the change for a person to accept on the page (`lorefile serve`, Agents › To
    /// review) or in your app ([`Space::accept`]). Writes one proposal under `.lorefile/proposals/`, one line in
    /// `.lorefile/activity.jsonl`, and never the space's YAML files. The proposal is an agent's:
    /// it reads `agent via library`, with the name [`Note::from_agent`] gave in brackets.
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-propose-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # std::fs::create_dir_all(tmp.join("types")).unwrap();
    /// # std::fs::write(tmp.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(tmp.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    /// use lorefile::{Change, Note, Space};
    /// let space = Space::load(&tmp)?;
    /// let change = Change::ops([serde_json::json!({
    ///     "op": "add_term", "term": "purchase", "means": "Order",
    ///     "description": "What Support calls an order."
    /// })]);
    /// let queued = space.propose(&change, &Note::new("Support says purchase").from_agent("shop-assistant"))?;
    /// assert!(queued.path.is_file());
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when the space would have errors with the change (nothing is queued),
    /// [`Error::Refused`] for an op that doesn't plan, a space in an older format (W157), a name
    /// [`Note::from_agent`] can't take, or (without [`Space::include_private`]) an op that
    /// touches a private definition.
    pub fn propose(&self, change: &Change, note: &Note) -> Result<Queued, Error> {
        self.may_write()?;
        let via = via_of(&note.agent)?;
        let text = self.call("propose_patch", json!({ "ops": change.ops, "reason": note.reason }), &via)?;
        let j = parse(&text)?;
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(id) = j.get("queued").and_then(|q| q.as_str()).filter(|q| !q.is_empty()) {
            let mut files: Vec<String> = j.get("files").and_then(|f| f.as_array()).into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect();
            if files.is_empty() && !s("file").is_empty() {
                files.push(s("file"));
            }
            return Ok(Queued { id: id.to_string(), summary: s("summary"), files, note: s("note"), path: self.loaded.dir.join(".lorefile").join("proposals").join(format!("{}.json", id)), changes: Vec::new(), not_read: Vec::new() });
        }
        if j.get("ok").and_then(|o| o.as_bool()) == Some(false) {
            return Err(Error::Invalid { diagnostics: diagnostics(&j["diagnostics"]) });
        }
        Err(Error::Refused { message: s("note") })
    }

    /// \[experimental\] Save what a run of your app's own agent taught, as MCP `learn_run` does,
    /// through the tool's own code: each claim beside the step that showed it, checked and queued
    /// as one proposal for a person to accept on the page (`lorefile serve`, Agents › To review).
    ///
    /// Without [`Run::answers`] nothing is saved: the answer's [`Learned::questions`] are what to
    /// ask the person (whose run it was, and a yes for each claim that changes what agents may
    /// do). With them, one proposal is queued under `.lorefile/proposals/`, with the cited steps
    /// in its record only, never in a YAML file. It is always queued, never written. A run of the
    /// same name still waiting is replaced by a changed one ([`Learned::replaced`]); sent again
    /// unchanged, nothing new is queued. The proposal is an agent's: it reads `agent via
    /// library`, with the name [`Run::from_agent`] gave in brackets. Claims are checked against
    /// this space as it was loaded ([`Space::refresh`] reads it again).
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-learn-run-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # std::fs::create_dir_all(tmp.join("types")).unwrap();
    /// # std::fs::write(tmp.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(tmp.join("types/post.yaml"), "entity: Post\ndescription: One post on the social page.\nproperties:\n  post_id: { type: string, key: true, description: The post's id. }\n").unwrap();
    /// use lorefile::{Run, Space};
    /// let space = Space::load(&tmp)?;
    /// let run = Run::new("weekly post, 4 Dec", "2026-12-04")
    ///     .step(2, "click new post", "composer opened under the drafts tab")
    ///     .claim(serde_json::json!({ "op": "set_type_description", "type": "Post",
    ///         "text": "One post on the social page. A new post starts as a draft.", "evidence_step": 2 }))
    ///     .from_agent("shop-assistant");
    /// let asked = space.learn_run(&run)?;
    /// assert!(!asked.saved && asked.questions[0].starts_with("Who was this run for?"));
    /// // ask the person, then send their answers
    /// let learned = space.learn_run(&run.answers("Sam", []))?;
    /// assert!(learned.saved && learned.path.as_ref().is_some_and(|p| p.is_file()));
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with the sentence MCP says, for a call the tool refuses whole (its
    /// sentence ends "(nothing was saved)"): a step with an address or a secret, a run day after
    /// today, more than 20 claims, a space in an older format (W157) once answers are sent, a name
    /// [`Run::from_agent`] can't take, or (without [`Space::include_private`]) a claim that
    /// touches a private definition. [`Error::Invalid`] when the change would leave the space with
    /// errors (nothing is queued). A single claim the tool refuses is not an error: it is in
    /// [`Learned::refused`].
    pub fn learn_run(&self, run: &Run) -> Result<Learned, Error> {
        self.may_write()?;
        let via = via_of(&run.agent)?;
        let mut args = json!({ "run_name": run.name, "run_at": run.at, "steps": run.steps, "claims": run.claims });
        if let Some(r) = &run.reason {
            args["reason"] = json!(r);
        }
        if let Some((by, confirmed)) = &run.answers {
            args["answers"] = json!({ "by": by, "confirmed": confirmed });
        }
        let text = self.call("learn_run", args, &via)?;
        let j = parse(&text)?;
        let saved = j.get("saved").and_then(|v| v.as_bool()).unwrap_or(false);
        // the change would leave the space with errors: nothing was queued, as `propose` says it
        if !saved && j.get("ok").and_then(|o| o.as_bool()) == Some(false) && j.get("diagnostics").is_some() {
            return Err(Error::Invalid { diagnostics: diagnostics(&j["diagnostics"]) });
        }
        let claims = |k: &str| -> Vec<LearnedClaim> { j.get(k).and_then(|v| v.as_array()).into_iter().flatten().map(LearnedClaim::of).collect() };
        let queued = opt_text(&j, "queued").filter(|q| !q.is_empty());
        Ok(Learned {
            saved,
            path: queued.as_ref().map(|id| self.loaded.dir.join(".lorefile").join("proposals").join(format!("{}.json", id))),
            queued,
            replaced: opt_text(&j, "replaced"),
            questions: texts(&j, "questions"),
            would_save: claims("would_save"),
            claims: claims("claims"),
            already_known: claims("already_known"),
            refused: j.get("refused").and_then(|v| v.as_array()).into_iter().flatten().map(|r| RefusedClaim { n: r.get("n").and_then(|n| n.as_u64()).unwrap_or(0) as usize, why: text_of(r, "why") }).collect(),
            ask: opt_text(&j, "ask"),
            notes: texts(&j, "notes"),
            say: opt_text(&j, "say").or_else(|| opt_text(&j, "next")).unwrap_or_default(),
            detail: j,
        })
    }

    /// \[experimental\] The proposals waiting for a person, oldest first, each as the page shows it:
    /// what it would write today, who proposed it and why, and whether [`Space::accept`] can take
    /// it. The folder is read again for it, whatever this `Space` holds. Without
    /// [`Space::include_private`], a file that holds or names a private definition shows no text,
    /// as [`Space::plan`] holds it back, and such a proposal can't be accepted here; nor can one
    /// that would add a private definition, which is held back whole. A value
    /// `validate` flags as a possible secret (W130) never shows.
    ///
    /// # Errors
    ///
    /// [`Error::NewerFormat`] when the space now needs a newer Lorefile, [`Error::Io`] when it
    /// can't be read.
    pub fn proposals(&self) -> Result<Vec<Waiting>, Error> {
        self.watched(|| self.proposals_now())
    }

    fn proposals_now(&self) -> Result<Vec<Waiting>, Error> {
        let dir = &self.loaded.dir;
        let now = crate::spaces::Loaded::open(dir, false).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        if let Some(message) = now.ont.newer_refusal() {
            return Err(Error::NewerFormat { message });
        }
        let all = crate::proposals::list(dir);
        let space = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let ctx = crate::review::Ctx { editable: true, history_on: accept_edit(dir).commit, space: &space, all: &all };
        // the list is newest first
        Ok(all.iter().rev().filter(|p| p.status == "pending").map(|p| self.waiting(&now, p, &ctx)).collect())
    }

    /// \[experimental\] Accept a proposal for a named person, as the page's Accept does, through the
    /// same code (`decide::accept`): on today's files, one decision at a time, the change compiled
    /// again and refused if the space would have an error, written, committed as one commit when
    /// the space's folder is its own git repository (the agent as author, the person as
    /// committer), and recorded with who accepted (`Sam via library`). This `Space` is not
    /// changed ([`Space::is_stale`] says so afterwards).
    ///
    /// **A folder with no history of its own** (not a git repository, or one inside a larger
    /// repository such as your app's): the accept writes the YAML and makes no commit
    /// ([`Accepted::commit`] is `None`), so there is nothing to `git revert`. The page's "Take it
    /// back" can restore the files from the record while nothing has changed them since; after
    /// that, an accept can only be undone by hand. Check `commit` if your app promises an undo.
    /// `commit` is `None` too when git was asked to commit and did not (a hook said no, signing
    /// failed): then [`Accepted::commit_error`] says why, and the change is written and staged.
    ///
    /// **Git runs.** An accept that commits runs `git commit` in the space's folder, so the
    /// folder's git hooks and git config (a `core.fsmonitor` program, say) run, inside your app's
    /// process, as they do for the page's Accept. Accept only in folders you trust.
    ///
    /// Lorefile records the name it is given and can't see who pressed the button: putting a
    /// person in front of `accept` is your app's job. Take `waiting` from [`Space::proposals`]: if
    /// the space changed since, in a way that changes what the proposal writes, the accept is
    /// refused, and you list again and show the person the new text. A proposal that touches a
    /// private definition is accepted only from a listing made through
    /// [`Space::include_private`]: listed without it, it showed no text.
    ///
    /// **An import or a bundle is accepted whole**, as the page's "Accept all" takes it, through the
    /// same code: an import from notes ([`Space::import_markdown`], `lorefile import
    /// --from-markdown`) or from sheets, a bundle (MCP `propose_bundle`), or a proposal of many
    /// files. On a folder with its own history, an import or a bundle waits on its own branch
    /// (`imports/<id>`): the accept merges it into `main` as one merge commit and closes the
    /// branch, so the folder's git hooks run for the merge too under the git program (the built-in,
    /// `git-builtin`, runs none). With no history, the files are
    /// written, no commit is made, and the record keeps what the page's "Take it back" needs. One
    /// record and one activity line either way. The page can also accept such a proposal area by
    /// area; the library takes it whole, and [`Waiting::areas`] and [`Waiting::definitions`] say how
    /// large it is before you show it. No size limit is added here: what was allowed to wait (a
    /// bundle of up to 500 files, an import of up to 100 changes) may be accepted.
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-accept-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # std::fs::create_dir_all(tmp.join("types")).unwrap();
    /// # std::fs::write(tmp.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(tmp.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    /// use lorefile::{Change, Decider, Note, Space};
    /// let space = Space::load(&tmp)?;
    /// let change = Change::ops([serde_json::json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." })]);
    /// space.propose(&change, &Note::new("Support says purchase").from_agent("shop-assistant"))?;
    /// let waiting = space.proposals()?;
    /// // show waiting[0].files to the person; they press Accept
    /// let accepted = space.accept(&waiting[0], &Decider::person("Sam").app("shop-assistant"))?;
    /// assert_eq!(accepted.by, "Sam via library (shop-assistant)");
    /// assert!(std::fs::read_to_string(tmp.join("glossary.yaml")).unwrap().contains("purchase"));
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with the sentence the page says, and nothing written: a name that reads
    /// as an agent's or a stand-in; a proposal that is gone, already decided, or changed since it
    /// was listed; one that touches a private definition, without [`Space::include_private`]; one
    /// that waits on a branch of a history this folder doesn't own (accept it on the page); a space
    /// in an older format (W157). [`Error::Invalid`] when the
    /// space would have an error with it. [`Error::NewerFormat`] when the space now needs a newer
    /// Lorefile.
    pub fn accept(&self, waiting: &Waiting, decider: &Decider) -> Result<Accepted, Error> {
        let done = self.scoped(|| self.watched(|| self.accept_now(waiting, decider)));
        if done.as_ref().is_ok_and(|a| a.written) {
            let now = self.print_now();
            *self.own.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
        }
        done
    }

    fn accept_now(&self, waiting: &Waiting, decider: &Decider) -> Result<Accepted, Error> {
        let (by, name) = decider.by()?;
        let dir = &self.loaded.dir;
        let (_lock, now, p) = self.decision(&waiting.id)?;
        if private_proposal(&now, &p) {
            if !self.private {
                return Err(Error::Refused { message: private_sentence(&p.id) });
            }
            // a person can't approve what they were not shown: a listing without private showed no text
            if !waiting.shown_private {
                return Err(Error::Refused { message: format!("{} touches a private definition and was listed without private definitions, so the person was not shown it. List it again through include_private(), show it, and accept that.", p.id) });
            }
        }
        let edit = accept_edit(dir);
        if let (Some(b), false) = (&p.branch, edit.commit && edit.own) {
            return Err(Error::Refused { message: format!("{} waits on its own branch ({}) in a history this space's folder doesn't hold, so the library can't merge it. Accept it on the page (lorefile serve, Agents › To review).", p.id, b) });
        }
        let ask = crate::decide::AcceptAsk { seen: &waiting.seen, verified_by: decider.verified_by.as_deref(), ..Default::default() };
        // a space kept in a store (#72): the save commits only against the version read for this
        // decision, under its lock
        let _expect = crate::store::expecting(dir, now.store.as_ref().map(|(_, rev)| rev));
        let d = crate::decide::accept(&now, edit, dir, &p, &ask, &by, &name);
        let j = &d.body;
        if d.written {
            let mut files: Vec<String> = texts(j, "files");
            if files.is_empty() && !text_of(j, "file").is_empty() {
                files.push(text_of(j, "file"));
            }
            // a commit git refused: the page says so (`git_error`), and so does the library (R5)
            let commit_error = opt_text(j, "git_error");
            let mut notes = d.notes;
            if let Some(e) = &commit_error {
                notes.push(format!("saved, but git did not commit it: {}", e));
            }
            // a store (#72) that took the change and then failed to keep the decision's record
            if now.store.is_some() && crate::proposals::get(dir, &p.id).is_none_or(|q| q.status == "pending") {
                notes.push(format!("the change is written, but the store did not keep the record of this decision: {} may still show as waiting", p.id));
            }
            return Ok(Accepted { id: p.id.clone(), summary: text_of(j, "summary"), files, commit: opt_text(j, "commit"), commit_error, by, notes, written: true, approvers: approvers_of(j) });
        }
        // one approver of several (preview origin-policy, #76): recorded, nothing written yet
        if d.status == 200 && j["approved"] == json!(true) {
            return Ok(Accepted { id: p.id.clone(), summary: text_of(j, "summary"), files: Vec::new(), commit: None, commit_error: None, by, notes: d.notes, written: false, approvers: approvers_of(j) });
        }
        let errors = j.get("diagnostics").and_then(|v| v.as_array()).is_some_and(|ds| ds.iter().any(|d| d["level"].as_str() == Some("error")));
        if j.get("stale").is_none() && j.get("error").is_none() && errors {
            return Err(Error::Invalid { diagnostics: diagnostics(&j["diagnostics"]) });
        }
        Err(Error::Refused { message: opt_text(j, "error").unwrap_or_else(|| format!("{} was not accepted.", p.id)) })
    }

    /// \[experimental\] Set a proposal aside for a named person, as the page's "Set aside" does
    /// ([`Decider::reason`] is why). No file of the space is written; the proposal waits no more.
    /// It works with or without [`Space::include_private`].
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name that reads as an agent's or a stand-in, a proposal that is
    /// gone or already decided, or a space in an older format (W157); [`Error::NewerFormat`] as
    /// [`Space::accept`].
    pub fn dismiss(&self, waiting: &Waiting, decider: &Decider) -> Result<(), Error> {
        self.scoped(|| self.watched(|| {
            let (by, name) = decider.by()?;
            let (_lock, now, p) = self.decision(&waiting.id)?;
            let d = crate::decide::set_aside(&now, &p, &by, &name, decider.reason.as_deref().unwrap_or(""), decider.verified_by.as_deref());
            if d.status == 200 {
                return Ok(());
            }
            Err(Error::Refused { message: opt_text(&d.body, "error").map(|e| format!("{}.", e)).unwrap_or_else(|| format!("{} was not set aside.", p.id)) })
        }))
    }

    /// \[experimental\] Write this space as Markdown notes, one per entity, action, word and website,
    /// with front matter and `[[links]]`, into a folder outside the space, as `lorefile export
    /// --markdown --out <dir>` writes them, byte for byte. For a notes app such as Obsidian: the
    /// person reads and edits there, and [`Space::import_markdown`] reads their edits back.
    ///
    /// The folder is read again for it, whatever this `Space` holds, as [`Space::proposals`] reads
    /// it, so the notes are the files on disk now. A note is created where nothing is, written over
    /// only when it is a generated note for the same definition that nobody edited (or whose edits
    /// are in the space already), and otherwise kept as the person left it ([`Exported::kept`]): a
    /// note the person edited is never written over, and a note of their own (no `lorefile:` front
    /// matter) is never touched. Nothing is ever deleted. A note is written through a new temporary
    /// file renamed into place, and never through a symbolic link. It writes Markdown files under
    /// `dir` only: no YAML file, nothing in the space.
    ///
    /// Without [`Space::include_private`], a private definition gets no note (counted in
    /// [`Exported::left_out`]), and a private name another note's text mentions reads `(private)`.
    /// With it, every private definition is written, marked `private: true`: keep that folder out
    /// of anything you share or sync.
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-export-md-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # let shop = tmp.join("shop");
    /// # std::fs::create_dir_all(shop.join("types")).unwrap();
    /// # std::fs::write(shop.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(shop.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    /// use lorefile::{MarkdownOptions, Space};
    /// let space = Space::load(&shop)?;
    /// let vault = tmp.join("vault/Lore");
    /// let done = space.export_markdown(&vault, &MarkdownOptions::new())?;
    /// assert!(done.written.contains(&std::path::PathBuf::from("entities/Order.md")));
    /// // again: nothing changed, nothing written
    /// let again = space.export_markdown(&vault, &MarkdownOptions::new())?;
    /// assert!(again.written.is_empty() && again.unchanged == done.written.len());
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with the program's sentence: `dir` is a file, or a folder inside the
    /// space's own folder (a notes folder is yours, and Share pushes the space's), or a folder a
    /// `kind: markdown` source of the space reads its notes from (or one inside it or holding it:
    /// the export would write over its rows), or it holds more than 5,000 `.md` files. [`Error::Io`] when the folder can't be made or the space can't be
    /// read; [`Error::NewerFormat`] when the space now needs a newer Lorefile. A note that can't be
    /// written is no error: it is in [`Exported::skipped`].
    pub fn export_markdown(&self, dir: impl AsRef<std::path::Path>, options: &MarkdownOptions) -> Result<Exported, Error> {
        let MarkdownOptions {} = options;
        self.watched(|| self.export_now(dir.as_ref()))
    }

    fn export_now(&self, out: &std::path::Path) -> Result<Exported, Error> {
        if out.is_file() {
            return Err(Error::Refused { message: format!("{} is a file; the notes go in a folder", out.display()) });
        }
        let now = self.read_again()?;
        let ont = &now.ont;
        let root = ont.root.canonicalize().unwrap_or_else(|_| ont.root.clone());
        let at = crate::markdown::resolved(out);
        if at.starts_with(&root) {
            return Err(Error::Refused { message: format!("write the notes outside the space's folder ({}): a notes folder is yours, and Share pushes the space's", root.display()) });
        }
        // a folder of notes the space reads as rows (#70) is never written to, as the program refuses it
        if let Some(message) = crate::markdown::source_folder(ont, &at) {
            return Err(Error::Refused { message });
        }
        let shown = crate::private::for_export(ont, self.private);
        let view = shown.as_ref().map(|(o, _)| o).unwrap_or(ont);
        let scan = if at.exists() {
            crate::markdown::scan(&at).ok_or_else(|| Error::Refused { message: format!("more than {} notes under {}; export into a folder of its own", crate::ontology::grouped(crate::markdown::MAX_NOTES), at.display()) })?
        } else {
            crate::markdown::Scan::default()
        };
        std::fs::create_dir_all(&at).map_err(|e| Error::Io { message: format!("making {}: {}", at.display(), e) })?;
        let done = crate::markdown::export(view, &at, &scan);
        let paths = |v: &[String]| v.iter().map(std::path::PathBuf::from).collect::<Vec<_>>();
        Ok(Exported {
            written: paths(&done.written),
            unchanged: done.unchanged,
            kept: paths(&done.kept),
            left_out: left_out(ont, view),
            not_in_export: paths(&done.not_in_export),
            skipped: done.skipped.iter().map(|(f, why)| format!("{}: {}", f, why)).collect(),
        })
    }

    /// \[experimental\] The notes [`Space::export_markdown`] would write into an empty folder, as
    /// data: each note's path inside the folder and its text, in the order the export writes them.
    /// Reads no notes folder and writes nothing; for an app or a plugin that writes the notes
    /// itself (a notes app's own storage, a web page). The space's folder is read again for it, and
    /// private definitions follow [`Space::include_private`], as for the export.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the space can't be read, [`Error::NewerFormat`] when it now needs a newer
    /// Lorefile.
    pub fn markdown_notes(&self, options: &MarkdownOptions) -> Result<Vec<MarkdownNote>, Error> {
        let MarkdownOptions {} = options;
        let now = self.watched(|| self.read_again())?;
        let ont = &now.ont;
        let shown = crate::private::for_export(ont, self.private);
        let view = shown.as_ref().map(|(o, _)| o).unwrap_or(ont);
        let space = view.manifest.name.clone();
        let ids = crate::markdown::ids(view);
        let lay = crate::markdown::layout(&space, &ids, &crate::markdown::Scan::default());
        Ok(ids.iter().map(|id| MarkdownNote { path: std::path::PathBuf::from(&lay.paths[id]), text: crate::markdown::render(view, id, &lay.names).text(&space, "") }).collect())
    }

    /// \[experimental\] Read what a person edited in a notes folder [`Space::export_markdown`] wrote,
    /// and queue it as **one proposal** for a person to accept (on the page, or in your app with
    /// [`Space::accept`], which takes it whole), as `lorefile import --from-markdown <dir> --into
    /// <space> --by <name>` does, through the same code. Nothing is written to the space's YAML: one
    /// proposal of kind `import` under `.lorefile/proposals/` and one activity line.
    ///
    /// A note reads back five edits: an entity's, a field's and a link's description, a new word
    /// for an entity, and a new link. Every other edit is not read, and [`Queued::not_read`] says
    /// which and why. The proposal is the person's own edits, not an agent's: it reads `Sam via
    /// library (assistant)` and is graded as a person's, as `--by Sam` makes it `Sam via CLI`.
    ///
    /// **On a folder with its own history** (the space's folder is its own git repository) the
    /// proposal waits on its own branch, `imports/<id>`, as `lorefile import` makes it: opening it
    /// runs the folder's `reference-transaction` and `post-index-change` hooks, inside your app,
    /// under the git program (with `git-builtin` no hook runs). Import only into folders you trust. The space's folder is read again for it, whatever this
    /// `Space` holds. Without [`Space::include_private`] the notes are read as the export without
    /// it writes them: a private definition has no note, and an edited text that still shows
    /// `(private)` where the space names a private definition is not read.
    ///
    /// ```
    /// # let tmp = std::env::temp_dir().join(format!("lorefile-doc-import-md-{}", std::process::id()));
    /// # let _ = std::fs::remove_dir_all(&tmp);
    /// # let shop = tmp.join("shop");
    /// # std::fs::create_dir_all(shop.join("types")).unwrap();
    /// # std::fs::write(shop.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    /// # std::fs::write(shop.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    /// use lorefile::{Decider, Import, MarkdownOptions, Space};
    /// let space = Space::load(&shop)?;
    /// let vault = tmp.join("vault");
    /// space.export_markdown(&vault, &MarkdownOptions::new())?;
    /// // the person edits a note in their notes app
    /// let note = vault.join("entities/Order.md");
    /// let text = std::fs::read_to_string(&note).unwrap().replace("One checkout.", "One checkout, paid or not.");
    /// std::fs::write(&note, text).unwrap();
    /// let queued = space.import_markdown(&vault, &Import::by("Sam").app("assistant"))?;
    /// assert_eq!(queued.changes, ["described Order"]);
    /// // shown in the app's review screen, and accepted whole
    /// let waiting = space.proposals()?.into_iter().find(|w| w.id == queued.id).unwrap();
    /// space.accept(&waiting, &Decider::person("Sam").app("assistant"))?;
    /// assert!(std::fs::read_to_string(shop.join("types/order.yaml")).unwrap().contains("paid or not"));
    /// # std::fs::remove_dir_all(&tmp).unwrap();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with the program's sentence, and nothing queued: `dir` is not a folder;
    /// it holds more than 5,000 `.md` files; the notes carry more than 100 changes; a change would
    /// write under `private/`; nothing to propose (the space already has everything the notes say,
    /// or none of their edits could be read: each reason follows the sentence, one per line); a
    /// name [`Import::by`] can't take; a space in an older format (W157); the space would have new
    /// errors with the changes. The same changes already waiting are no error: the answer is that
    /// proposal, and its [`Queued::note`] says nothing new was queued. [`Error::Io`] when the space
    /// can't be read, [`Error::NewerFormat`] when it now needs a newer Lorefile.
    pub fn import_markdown(&self, dir: impl AsRef<std::path::Path>, who: &Import) -> Result<Queued, Error> {
        let folder = dir.as_ref();
        self.scoped(|| self.watched(|| self.import_now(folder, who)))
    }

    fn import_now(&self, folder: &std::path::Path, who: &Import) -> Result<Queued, Error> {
        let (by, _) = person_by(&who.by, who.app.as_deref(), "an import from notes names the person whose edits they are. Nothing was queued.")?;
        if !folder.is_dir() {
            return Err(Error::Refused { message: format!("{} is not a folder of notes", folder.display()) });
        }
        self.may_write()?;
        let now = self.read_again()?;
        if let Some(message) = now.ont.older_refusal() {
            return Err(Error::Refused { message });
        }
        let ont = &now.ont;
        let include_private = self.private;
        let scrub = |s: &str| if include_private { s.to_string() } else { now.scrub().generated(s) };
        let shown = crate::private::for_export(ont, include_private);
        let view = shown.as_ref().map(|(o, _)| o).unwrap_or(ont);
        let at = crate::markdown::resolved(folder);
        let scan = crate::markdown::scan(&at).ok_or_else(|| Error::Refused { message: format!("more than {} notes under {}; import one sub-folder at a time. Nothing was queued", crate::ontology::grouped(crate::markdown::MAX_NOTES), at.display()) })?;
        let reading = crate::markdown::read_notes(ont, view, &scan);
        if reading.changes.len() > crate::markdown::MAX_CHANGES {
            return Err(Error::Refused { message: format!("these notes carry {} changes; one import takes at most {}. Import one sub-folder at a time. Nothing was queued", reading.changes.len(), crate::markdown::MAX_CHANGES) });
        }
        let planned = crate::markdown::plan_changes(ont, &reading.changes, include_private);
        let mut not_read = reading.not_read.clone();
        not_read.extend(planned.not_read.iter().cloned());
        not_read.sort_by(|a, b| a.0.cmp(&b.0));
        let not_read: Vec<String> = not_read.iter().map(|(f, why)| format!("{}: {}", f, why)).collect();
        let files = planned.files;
        if files.iter().any(|(f, _)| crate::private::under_private(f)) {
            return Err(Error::Refused { message: "a change here would write under private/, which never enters a proposal. Nothing was queued".into() });
        }
        let changes: Vec<String> = planned.done.iter().map(|(_, s)| s.clone()).collect();
        if files.is_empty() {
            let said = if not_read.is_empty() { "Nothing to propose: the space already has everything these notes say." } else { "Nothing to propose: none of the edits in these notes could be read." };
            let mut message = said.to_string();
            for line in &not_read {
                message.push_str(&format!("\n  not read: {}", line));
            }
            return Err(Error::Refused { message });
        }
        let path = |id: &str| self.loaded.dir.join(".lorefile").join("proposals").join(format!("{}.json", id));
        // the same changes already waiting: nothing new
        let mut mine: Vec<(String, String)> = files.clone();
        mine.sort();
        let waiting = crate::proposals::waiting(&ont.root).into_iter().find(|p| p.status == "pending" && p.kind == crate::bundle::IMPORT && {
            let mut theirs: Vec<(String, String)> = p.files.iter().map(|f| (f.file.clone(), f.content.clone())).collect();
            theirs.sort();
            theirs == mine
        });
        if let Some(w) = waiting {
            return Ok(Queued { summary: w.summary.clone(), files: w.files.iter().map(|f| f.file.clone()).collect(), note: format!("Already waiting as {}, exactly as these notes say: nothing new was queued.", w.id), path: path(&w.id), id: w.id, changes, not_read });
        }
        let count = |op: &str| planned.done.iter().filter(|(o, _)| o == op || (op == "set_description" && o.starts_with("set_"))).count();
        let parts: Vec<String> = [("set_description", "description", "descriptions"), ("add_term", "word", "words"), ("add_relationship", "link", "links")]
            .iter()
            .filter_map(|(op, one, many)| {
                let n = count(op);
                (n > 0).then(|| format!("{} {}", n, if n == 1 { one } else { many }))
            })
            .collect();
        let summary = format!("Import from notes: {}", parts.join(" \u{b7} "));
        let reason = match who.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            Some(r) => r.to_string(),
            None => {
                let first: Vec<&str> = changes.iter().take(5).map(|s| s.as_str()).collect();
                let more = if changes.len() > 5 { format!(" and {} more", changes.len() - 5) } else { String::new() };
                // the notes folder by its own name: its full path (a home folder) never goes into a proposal or the history
                let name = at.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "notes".into());
                format!("Imported from notes ({}): {}{}", name, first.join("; "), more)
            }
        };
        // on its own branch only in a history the library can merge it back from (`accept`)
        let branch = accept_edit(&now.dir).commit;
        let q = crate::bundle::queue(ont, &now.report, &now.dir, &files, &reason, &by, &summary, crate::bundle::IMPORT, branch).map_err(|e| Error::Refused { message: scrub(&e) })?;
        let p = &q.proposal;
        let note = match &p.branch {
            Some(b) => format!("Queued as one proposal, {} ({} files), on its own branch {}: main and the folder are untouched until a person accepts it; Accept merges it.", p.id, q.files, b),
            None => format!("Queued as one proposal, {} ({} files). Nothing was written; a person accepts it.", p.id, q.files),
        };
        Ok(Queued { id: p.id.clone(), summary: q.summary.clone(), files: p.files.iter().map(|f| f.file.clone()).collect(), note, path: path(&p.id), changes, not_read })
    }

    /// The space's folder read again, as [`Space::proposals`] reads it: what the Markdown view writes
    /// and reads is the files on disk now.
    fn read_again(&self) -> Result<crate::spaces::Loaded, Error> {
        let now = crate::spaces::Loaded::open(&self.loaded.dir, false).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        if let Some(message) = now.ont.newer_refusal() {
            return Err(Error::NewerFormat { message });
        }
        Ok(now)
    }

    /// A folder that is the working copy of a bucket (#110) is its server's alone to write: what another
    /// hand wrote could go away again when a save of that server's is put back.
    fn may_write(&self) -> Result<(), Error> {
        match &self.loaded.store {
            Some(_) => Ok(()),
            None => crate::bucket::refuse_elsewhere(&self.loaded.dir).map_err(|message| Error::Refused { message }),
        }
    }

    /// A decision's first steps, the page's: the space's decision lock, today's files, the
    /// proposal read again.
    fn decision(&self, id: &str) -> Result<(crate::edit::SpaceLock, crate::spaces::Loaded, crate::proposals::Proposal), Error> {
        self.may_write()?;
        let dir = &self.loaded.dir;
        let lock = crate::edit::SpaceLock::take(dir, crate::edit::DECIDE_LOCK).map_err(|message| Error::Refused { message })?;
        let now = crate::spaces::Loaded::open(dir, false).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        if let Some(message) = now.ont.newer_refusal() {
            return Err(Error::NewerFormat { message });
        }
        if let Some(message) = now.ont.older_refusal() {
            return Err(Error::Refused { message });
        }
        let p = crate::proposals::get(dir, id).ok_or_else(|| Error::Refused { message: format!("There is no proposal {} in this space.", id) })?;
        Ok((lock, now, p))
    }

    /// One waiting proposal as the page reviews it, with what this caller may see.
    fn waiting(&self, now: &crate::spaces::Loaded, p: &crate::proposals::Proposal, ctx: &crate::review::Ctx) -> Waiting {
        // a proposal that touches a private definition, for a caller who may not see one: held back
        // whole, before anything is reviewed (a review or a stale sentence quotes the private text)
        if !self.private && private_proposal(now, p) {
            return held_back(now, p);
        }
        let mut blocked = now.ont.older_refusal();
        let (prepared, seen) = match &p.check {
            Some(_) => (Vec::new(), String::new()),
            None => match crate::review::prepare(&now.ont, p) {
                crate::review::Prepared::Fresh { files, .. } | crate::review::Prepared::Replayed { files, .. } => {
                    let seen = if p.run.is_some() { crate::review::run_fingerprint(&now.dir, &files) } else { crate::review::fingerprint(&files) };
                    (files, seen)
                }
                crate::review::Prepared::Stale { why } => {
                    blocked = blocked.or(Some(why));
                    (Vec::new(), String::new())
                }
            },
        };
        let files: Vec<PlannedFile> = prepared.iter().map(|(path, after)| planned_file(now, self.private, path, after)).collect();
        // a file the accept refuses to write (outside the folder, hidden, Lorefile's own trust.yaml):
        // said here, with the accept's reason, so an app sees it before the person presses Accept
        if blocked.is_none() {
            let people = p.kind == crate::bundle::IMPORT;
            blocked = prepared.iter().find_map(|(path, text)| unwritable(&now.dir, path, text, people)).map(|why| if self.private { why } else { now.scrub().text(&why) });
        }
        let by_shape = crate::review::big::large_by_shape(p);
        let mut detail = if by_shape { crate::review::big::slim(p) } else { crate::review::review(&now.ont, &now.report, p, ctx) };
        // an import or a bundle: the page's groups and total, from the page's own check, compiled here
        // once for this listing and never kept for the next one (the space may change in between)
        let (mut areas, mut definitions) = (None, None);
        if blocked.is_none() && p.check.is_none() && (p.kind == crate::bundle::IMPORT || p.kind == crate::bundle::BUNDLE) {
            let big = crate::review::big::fresh(&now.ont, &now.report, p);
            let can = &crate::review::big::summary(&big, p, ctx)["can"];
            match &big.stale {
                Some(why) => blocked = Some(why.clone()),
                None => {
                    let name = |n: &str| if self.private { n.to_string() } else { now.scrub().text(n) };
                    areas = Some(big.areas.iter().map(|g| WaitingArea { name: name(&g.name), definitions: g.things }).collect());
                    definitions = Some(big.changes.len());
                    if can["accept"] == json!(false) {
                        blocked = can["why_not"].as_str().map(str::to_string);
                    }
                }
            }
        }
        if detail["can"]["accept"] == json!(false) {
            if let Some(why) = detail["can"]["why_not"].as_str() {
                blocked = blocked.or(Some(why.to_string()));
            }
        }
        // the review's file texts are what `files` shows: held back, and a secret never shown
        for f in detail.get_mut("files").and_then(|v| v.as_array_mut()).into_iter().flatten() {
            let shown = prepared.iter().zip(&files).find(|((path, _), _)| Some(path.as_str()) == f["file"].as_str()).map(|(_, pf)| pf);
            match shown {
                Some(pf) if !pf.held_back => {
                    f["before"] = json!(pf.before);
                    f["after"] = json!(pf.after);
                }
                _ => {
                    f["before"] = json!("");
                    f["after"] = json!("");
                    f["held_back"] = json!(true);
                }
            }
            if !self.private {
                f["file"] = json!(now.scrub().text(f["file"].as_str().unwrap_or("")));
            }
        }
        // a caller who may not read what is private: none of its values, the names go below
        if !self.private {
            let set = now.private_set();
            let hidden = |kind: &str, name: &str| {
                use crate::private::Kind as P;
                let k = match kind {
                    "entity" => P::Entity,
                    "field" => P::Field,
                    "link" => P::Link,
                    "rule" => P::Guardrail,
                    "word" => P::Word,
                    other => match P::of_hit_word(other) {
                        Some(k) => k,
                        None => return false,
                    },
                };
                set.is_private(k, name)
            };
            for c in detail.get_mut("changes").and_then(|v| v.as_array_mut()).into_iter().flatten() {
                let (kind, name) = (c["kind"].as_str().unwrap_or("").to_string(), c["name"].as_str().unwrap_or("").to_string());
                if hidden(&kind, &name) || hidden(&kind, c["from"].as_str().unwrap_or("")) {
                    for k in ["diffs", "fields", "said"] {
                        if c.get(k).is_some() {
                            c[k] = json!([]);
                        }
                    }
                    c["held_back"] = json!(true);
                }
                // under the name its entity has now, or had
                let was = c["from"].as_str().unwrap_or(&name).to_string();
                if let Some(f) = c.get_mut("fields").and_then(|v| v.as_array_mut()) {
                    f.retain(|f| !["name", "from"].iter().any(|k| f[*k].as_str().is_some_and(|n| [&name, &was].iter().any(|e| hidden("field", &format!("{}.{}", e, n))))));
                }
            }
        }
        let summary = detail["headline"].as_str().map(str::to_string).unwrap_or_else(|| p.summary.clone());
        if !self.private {
            if let Some(all) = detail.get_mut("changes").and_then(|v| v.as_array_mut()) {
                now.scrub().picked_in_changes(all);
            }
            // (the same sentences, each after its entity's name)
            for s in detail["counts"].get_mut("changes").and_then(|v| v.as_array_mut()).into_iter().flatten() {
                *s = json!(now.scrub().picked(s.as_str().unwrap_or(""), true));
            }
        }
        let (summary, reason, detail) = if self.private { (summary, p.reason.clone(), detail) } else { (now.scrub().generated(&summary), now.scrub().text(&p.reason), now.scrub().json_generated(detail, &[])) };
        Waiting { id: p.id.clone(), summary, reason, via: p.via.clone(), caller: p.caller.clone(), created_at: p.created_at.clone(), files, acceptable: blocked.is_none(), blocked, detail, areas, definitions, seen, shown_private: self.private }
    }

    /// One tool of MCP's own path, answered for this library: a local caller (it may ask for
    /// private definitions), edits off, no history, never cut to MCP's size ceiling. Returns the
    /// answer's text; an answer MCP marks as an error is [`Error::Refused`].
    fn call(&self, tool: &str, args: Json, via: &str) -> Result<String, Error> {
        self.call_as(tool, args, via, None)
    }

    /// `call`, for a caller the host verified ([`Inputs::verified`], #73): the name is the
    /// connection's, as a person's binding is (`known_by: connection`), with who verified it and
    /// when; never the `caller` argument, which is ignored with a note when it names another.
    fn call_as(&self, tool: &str, mut args: Json, via: &str, who: Option<&Verified>) -> Result<String, Error> {
        let l = &*self.loaded;
        if self.private {
            args["include_private"] = json!(true);
        }
        let server = crate::mcp::Server::with_data(&l.ont, l.data()).with_private(l).with_via(via).with_whole(true);
        let server = match who {
            Some(v) => server.with_connection(Some(v.name.clone())).with_verified(Some(v.fact())),
            None => server,
        };
        let out = self.scoped(|| self.watched(|| Ok(server.call_tool(tool, &args))))?;
        let text = out["content"][0]["text"].as_str().unwrap_or("").to_string();
        if out["isError"].as_bool() == Some(true) {
            return Err(Error::Refused { message: text });
        }
        Ok(text)
    }
}

// 0.4.25: the MCP read tools from an app (decision 10 of the Python and Node libraries' plan)
impl Space {
    /// \[experimental\] Ask one of MCP's tools that only read, by name, with the arguments MCP
    /// takes (`search`, `list`, `describe`, `neighbors`, `path`, `constraints_for`, `validate`,
    /// `check`, `where_is`, `instances`, `summary`, `query`, `tables`, `match_file`, `needs_you`,
    /// `can_answer`, `releases`): the answer an agent gets, for the tools [`Space::check`],
    /// [`Space::summary`] and the rest don't wrap. It is the path those take (a local caller, edits
    /// off, never cut to MCP's size ceiling, private definitions left out unless
    /// [`Space::include_private`]). An answer that is JSON comes back as JSON; one in words (a
    /// `summary`'s Markdown, `search`'s "No matches for …") as a JSON string. Its fields are the
    /// tool's, as `stability/answers.txt` pins them for the stable tools. The arguments are taken
    /// as a local caller's: a `caller` is taken as said, as `lorefile check --caller` takes it,
    /// so an app that passes on an agent's arguments sets `caller` itself (or checks with
    /// [`Inputs::verified`]).
    ///
    /// ```
    /// let space = lorefile::Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
    /// let found = space.tool("describe", serde_json::json!({ "name": "Order" }))?;
    /// assert_eq!(found["name"], "Order");
    /// assert!(space.tool("propose_patch", serde_json::json!({ "ops": [] })).is_err()); // writes: Space::propose
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a tool that writes (`propose_patch` and the other propose tools: use
    /// [`Space::propose`] or [`Space::learn_run`]) or isn't one; for an `include_private` argument
    /// on a space not asked with [`Space::include_private`] (whether private definitions show is
    /// the space's own switch, never an argument's); and for an answer MCP marks as an error, in
    /// MCP's words: an unknown name, a private one asked without [`Space::include_private`].
    pub fn tool(&self, name: &str, args: serde_json::Value) -> Result<serde_json::Value, Error> {
        let reads: Vec<&str> = crate::mcp::READ_TOOLS.iter().copied().filter(|t| *t != "spaces").collect();
        if !reads.contains(&name) {
            return Err(Error::Refused { message: format!("`{}` is not a tool that only reads, so Space::tool doesn't call it: it answers {}. A change goes through Space::plan, Space::propose or Space::learn_run.", name, reads.join(", ")) });
        }
        let args = match args {
            Json::Null => json!({}),
            Json::Object(o) => Json::Object(o),
            other => return Err(Error::Refused { message: format!("a tool's arguments are a JSON object, not {}", other) }),
        };
        // MCP lets a local caller ask for private definitions with `include_private: true`; here the
        // space decides, so an argument (which an app may pass on from an agent) never turns them on
        if !self.private && args.get("include_private").is_some_and(|v| !matches!(v, Json::Null | Json::Bool(false))) {
            return Err(Error::Refused { message: "`include_private` is not an argument here: private definitions show only on a space asked with Space::include_private()".to_string() });
        }
        let text = self.call(name, args, crate::mcp::LIBRARY_VIA)?;
        Ok(serde_json::from_str(&text).unwrap_or(Json::String(text)))
    }
}

// lane B: rule functions
impl Space {
    /// The same space, with `f` as the function a guardrail reads by `name` (#114): a rule calls it
    /// as `app("fraud_score", order.order_id)`, and `f` gets the values after the name as JSON and
    /// gives back one value. Given again under one name, the later `f` is used. Every check and
    /// validate of this space (and of its clones made after) can call it.
    ///
    /// The function only computes a value from what it is given: it is your app's own code, in
    /// your app's process. Lorefile hands it no file, no credential and no way to write, and runs
    /// no action for it (STABILITY.md, rule 11). It runs on a thread of its own.
    ///
    /// A guardrail whose function says `Err`, panics, or takes longer than 2 seconds answers
    /// unknown, with a sentence that names the function, and never passes. So does one that calls
    /// a function this space wasn't given, and `validate` warns about it (W170).
    ///
    /// ```
    /// use lorefile::{Inputs, MemoryStore, Space, Verdict};
    /// use serde_json::json;
    /// use std::sync::Arc;
    /// let store = MemoryStore::new()
    ///     .with_file("ontology.yaml", "name: shop\nformat: 5\n")
    ///     .with_file("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n")
    ///     .with_file("actions/refund.yaml", "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n")
    ///     .with_file("constraints/refunds.yaml", "constraints:\n  - id: RF-010\n    name: No refund on a risky order\n    applies_to: refund\n    rule: app(\"fraud_score\", order.order_id) <= 80\n    severity: block\n    rationale: The fraud model says this order is likely fraud.\n");
    /// let space = Space::open(Arc::new(store))?;
    /// let risky = Inputs::new().set("order", json!({ "order_id": "O-1" }));
    /// // without the function the guardrail can't be checked here
    /// assert_eq!(space.check("refund", &risky)?.verdict, Verdict::Unknown);
    /// let space = space.function("fraud_score", |args| Ok(json!(if args[0] == "O-1" { 95 } else { 10 })));
    /// assert_eq!(space.check("refund", &risky)?.verdict, Verdict::Fail);
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    pub fn function(&self, name: &str, f: impl Fn(&[serde_json::Value]) -> Result<serde_json::Value, String> + Send + Sync + 'static) -> Space {
        let mut functions = (*self.functions).clone();
        functions.insert(name.to_string(), Arc::new(f));
        Space { functions: Arc::new(functions), ..self.clone() }
    }

    /// The names [`Space::function`] gave this space, in the order given.
    fn function_names(&self) -> Vec<String> {
        self.functions.keys().cloned().collect()
    }
}

/// \[experimental\] A business template a new space can start from: the shape of a kind of
/// business (a D2C brand, SaaS, services, an agency), definitions only. Each brings the core
/// (Customer, Person, Offer), its own entities with their keys, links, words, a few guardrails and
/// the questions only the owner can answer, as open decisions. No rows, no sources, no made-up
/// company: a space made from one is its own to rename or delete. Packs are suggested, never added.
/// A template's contents may change between releases; a space made from one never does.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Template {
    /// The name [`Space::create_from_templates`] and `lorefile init --template` take: `saas`.
    pub name: String,
    /// What the page calls it: "SaaS".
    pub title: String,
    /// One line on the business it fits.
    pub summary: String,
    /// Its version, written into a new space's `extra: {started_from: [saas@1]}`.
    pub version: u32,
    /// The entities a space starts with from this template alone, the core and shared parts included.
    pub entities: Vec<String>,
    /// Its guardrails' ids, the core's included.
    pub guardrails: Vec<String>,
    /// Its words, the core's included.
    pub words: Vec<String>,
    /// Its open questions, in words, the core's included.
    pub questions: Vec<String>,
    /// Packs worth adding afterwards, if the business uses that tool. Never added by the template.
    pub suggested_packs: Vec<String>,
    /// What picking another template with this one means, by that template's name: Agency's `d2c` says that a
    /// client brand's own shop goes in a space of its own.
    pub with: std::collections::BTreeMap<String, String>,
}

impl Template {
    /// \[experimental\] Every template this copy of Lorefile carries, in the order the page shows
    /// them (`d2c`, `saas`, `services`, `agency`), so an app can offer the same cards on its own
    /// "Create workspace" screen. Templates are compiled into every build, `choose-packs` or not.
    ///
    /// ```
    /// let names: Vec<String> = lorefile::Template::list().into_iter().map(|t| t.name).collect();
    /// assert_eq!(names, ["d2c", "saas", "services", "agency"]);
    /// ```
    pub fn list() -> Vec<Template> {
        let list = crate::templates::list_json();
        let strings = |v: &Json| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect() };
        list["templates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| Template {
                name: t["name"].as_str().unwrap_or("").to_string(),
                title: t["title"].as_str().unwrap_or("").to_string(),
                summary: t["summary"].as_str().unwrap_or("").to_string(),
                version: t["version"].as_u64().unwrap_or(0) as u32,
                entities: strings(&t["entities"]),
                guardrails: strings(&t["guardrails"]),
                words: strings(&t["words"]),
                questions: strings(&t["questions"]),
                suggested_packs: strings(&t["suggested_packs"]),
                with: t["with"].as_object().into_iter().flatten().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect(),
            })
            .collect()
    }
}

impl Space {
    /// \[experimental\] Write a new space from business templates into `dir` and load it: one
    /// template or more ([`Template::list`] names them), with the core and each shared part
    /// written once, the areas and words merged, and `extra: {started_from: [saas@1, …]}` in the
    /// manifest. `name` is the space's name. `dir` is made when missing and must hold no
    /// `ontology.yaml`. It writes nothing else and starts no history; a server started on the
    /// folder starts one as for any space. For a space kept in a [`Store`], write it to a folder
    /// first and [`Space::copy_to`] the store.
    ///
    /// ```
    /// let dir = std::env::temp_dir().join(format!("lorefile-doc-templates-{}", std::process::id()));
    /// let space = lorefile::Space::create_from_templates(&dir, "sam-co", &["saas", "services"])?;
    /// assert!(space.validate().ok());
    /// # std::fs::remove_dir_all(&dir).ok();
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name that is no template (the sentence lists them), a `name` that
    /// can't be a space's, or a folder that holds a space already; [`Error::Io`] when a file can't
    /// be written.
    pub fn create_from_templates(dir: impl AsRef<std::path::Path>, name: &str, templates: &[&str]) -> Result<Space, Error> {
        let dir = dir.as_ref();
        let names = crate::templates::parse(&templates.iter().map(|t| t.to_string()).collect::<Vec<_>>()).map_err(|message| Error::Refused { message })?;
        let id = crate::spaces::slug(name);
        if !id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || name.trim().chars().count() > 60 || name.chars().any(|c| c.is_control()) {
            return Err(Error::Refused { message: "a space's name is one line of at most 60 characters that starts with a letter".into() });
        }
        if dir.join("ontology.yaml").exists() || dir.join("ontology.yml").exists() {
            return Err(Error::Refused { message: format!("{} holds a space already; nothing was written", dir.display()) });
        }
        crate::templates::write_new(dir, &id, name.trim(), &names).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        Space::load(dir)
    }
}

/// The edit settings an accept saves with: edits on, committed when the space's folder is its own
/// git repository (its top is this folder), never into a repository around it. Built here only.
fn accept_edit(dir: &std::path::Path) -> crate::edit::EditConfig {
    // a space kept in a store (#72): written through its commit, never into a git history
    if crate::store::is_bound(dir) {
        return crate::edit::EditConfig { allow: true, commit: false, policy: crate::edit::CommitPolicy::Never, git_silent: false, own: false, reviewed: false };
    }
    crate::edit::EditConfig { allow: true, commit: false, policy: crate::edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(dir, dir)
}

/// The refusal for a proposal that touches a private definition, asked without `include_private()`.
fn private_sentence(id: &str) -> String {
    format!("{} touches a private definition. Show it to the person through include_private() and accept it there.", id)
}

/// A proposal that touches a private definition, as a caller who may not see one lists it: who
/// proposed it and when, and nothing of what it says (no text, no reason, no review, no sentence
/// that quotes it). It can't be accepted here; it can be set aside.
fn held_back(now: &crate::spaces::Loaded, p: &crate::proposals::Proposal) -> Waiting {
    let why = private_sentence(&p.id);
    // a file that holds or names a private definition goes unnamed too: its path may be one
    let files = p.parts().iter().map(|(f, t, _)| PlannedFile { path: if file_touches_private(now, f, t) || crate::private::marks_private(t) { "(private)".into() } else { now.scrub().text(f) }, before: String::new(), after: String::new(), held_back: true }).collect();
    let detail = json!({ "id": p.id, "status": p.status, "held_back": true, "context": { "via": p.via, "at": p.created_at }, "can": { "accept": false, "dismiss": true, "why_not": why } });
    Waiting { id: p.id.clone(), summary: "A change that touches a private definition (held back)".into(), reason: String::new(), via: p.via.clone(), caller: p.caller.clone(), created_at: p.created_at.clone(), files, acceptable: false, blocked: Some(why), detail, areas: None, definitions: None, seen: String::new(), shown_private: false }
}

/// Whether a proposal is private to a caller who may not see private definitions: it touches or names
/// one (`touches_private`), or would add one. Its files as they would be written today, and as sent.
fn private_proposal(now: &crate::spaces::Loaded, p: &crate::proposals::Proposal) -> bool {
    let sent: Vec<(String, String)> = p.parts().into_iter().map(|(f, t, _)| (f, t)).collect();
    let today = match crate::review::prepare(&now.ont, p) {
        crate::review::Prepared::Fresh { files, .. } | crate::review::Prepared::Replayed { files, .. } => files,
        crate::review::Prepared::Stale { .. } => sent.clone(),
    };
    touches_private(now, p, &sent) || touches_private(now, p, &today) || (p.check.is_none() && crate::private::would_add(&now.dir, now.private_set(), &today))
}

/// Whether a proposal holds or names a private definition: a file under `private/`, a file that
/// holds one, a text that names one (the test `plan` holds a file back by), or a check of one.
fn touches_private(now: &crate::spaces::Loaded, p: &crate::proposals::Proposal, files: &[(String, String)]) -> bool {
    let names = |t: &str| now.scrub().generated(t) != t;
    if let Some(c) = &p.check {
        return names(&c.name);
    }
    files.iter().any(|(path, after)| file_touches_private(now, path, after))
}

/// Whether one file of a change holds or names a private definition, today or after it.
fn file_touches_private(now: &crate::spaces::Loaded, path: &str, after: &str) -> bool {
    let names = |t: &str| now.scrub().generated(t) != t;
    let before = crate::store::read(&now.dir, path).unwrap_or_default();
    crate::private::under_private(path) || !crate::private::in_file(now.private_set(), path).is_empty() || names(path) || names(&before) || names(after)
}

/// One file a change would write, as a caller sees it: without `private` (include_private), a
/// file that holds a private definition, or names one anywhere (a comment, an input's type),
/// shows no text; and a value W130 flags never shows, to anyone: Lorefile never shows a secret.
/// Why the accept would refuse to write this file: the per-file checks of `edit::apply_files`
/// (which `decide::accept` calls), in its order and its words, with the path first; `None` for a
/// file it writes. `people`: an import may write people.yaml (its owners, as teams).
fn unwritable(root: &std::path::Path, path: &str, text: &str, people: bool) -> Option<String> {
    let why = match crate::edit::safe_rel_path(path) {
        Err(why) => why,
        Ok(rel) if crate::edit::is_trust_file(&rel) => crate::trust::REFUSED.to_string(),
        Ok(rel) if crate::edit::is_people_file(&rel) && !people => crate::edit::PEOPLE_REFUSED.to_string(),
        Ok(rel) => match crate::edit::resolve_in_root(root, &rel).and_then(|_| crate::onename::check(root, &Default::default(), [rel.as_str()])) {
            Err(why) => why,
            Ok(_) if text.trim().is_empty() => "content is empty; to remove a file use delete".to_string(),
            Ok(_) => return None,
        },
    };
    Some(format!("`{}`: {}", path, why))
}

fn planned_file(l: &crate::spaces::Loaded, private: bool, path: &str, after: &str) -> PlannedFile {
    // a path outside the folder (`..`, absolute, hidden, a link that leads out) is never read, and
    // shows no text: the accept refuses it too
    let safe = crate::edit::safe_rel_path(path).is_ok_and(|rel| crate::edit::resolve_in_root(&l.ont.root, &rel).is_ok());
    let before = if safe { crate::store::read(&l.ont.root, path).unwrap_or_default() } else { String::new() };
    let names_private = |t: &str| l.scrub().generated(t) != t;
    let held = !safe || (!private && (crate::private::under_private(path) || !crate::private::in_file(l.private_set(), path).is_empty() || names_private(&before) || names_private(after)));
    let secrets = crate::sources::secret_values(&before).zip(crate::sources::secret_values(after)).map(|(mut b, a)| {
        b.extend(a);
        b
    });
    let masked = match secrets {
        Some(secrets) if !held => crate::sources::mask_secrets(&before, &secrets).zip(crate::sources::mask_secrets(after, &secrets)),
        _ => None,
    };
    let path = if private { path.to_string() } else { l.scrub().text(path) };
    match masked {
        Some((before, after)) => PlannedFile { path, before, after, held_back: false },
        None => PlannedFile { path, before: String::new(), after: String::new(), held_back: true },
    }
}

/// Who a proposal is from: `agent via library`, with the agent's name in brackets when one was
/// given. A name outside the rule is refused, so a proposal never reads as a person's.
fn via_of(agent: &Option<String>) -> Result<String, Error> {
    match agent {
        None => Ok(crate::mcp::LIBRARY_VIA.to_string()),
        Some(name) => match crate::mcp::client_name(&json!({ "clientInfo": { "name": name } })) {
            Some(n) => Ok(format!("{} ({})", crate::mcp::LIBRARY_VIA, n)),
            None => Err(Error::Refused { message: format!("`{}` can't name an agent: at most 40 letters, digits, spaces and . - _ +, and not the word \"connection\"", name) }),
        },
    }
}

/// A diagnostic about a file under `private/` (one that doesn't parse names no definition, so
/// `hold_back_diags` can't know it is private) keeps its code and level and holds back its words
/// and its path, for a caller who didn't ask to see private definitions. `validate` says it with
/// no change in it.
fn hold_back_private_files(j: &mut Json, private: bool, validate: bool) {
    if private {
        return;
    }
    for d in j["diagnostics"].as_array_mut().into_iter().flatten() {
        let file = d["file"].as_str().is_some_and(crate::private::under_private);
        let message = d["message"].as_str().is_some_and(crate::private::under_private);
        if file || message {
            let error = d["level"].as_str() == Some("error");
            d["message"] = json!(if validate { held_back_in_space(error) } else { crate::private::held_back_diag(error) });
            if file {
                d["file"] = json!(crate::private::PLACEHOLDER);
            }
            if let Some(o) = d.as_object_mut() {
                o.remove("subject");
                o.remove("pair");
            }
        }
    }
}

/// What `validate` says in place of a private definition's diagnostic.
fn held_back_in_space(error: bool) -> &'static str {
    if error {
        "A private definition has an error; ask the owner."
    } else {
        "A private definition has a warning; ask the owner."
    }
}

/// The JSON a tool answered with.
fn parse(text: &str) -> Result<Json, Error> {
    serde_json::from_str(text).map_err(|_| Error::Refused { message: text.to_string() })
}

fn text_of(j: &Json, k: &str) -> String {
    j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn opt_text(j: &Json, k: &str) -> Option<String> {
    j.get(k).and_then(|v| v.as_str()).map(str::to_string)
}

fn texts(j: &Json, k: &str) -> Vec<String> {
    j.get(k).and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
}

fn diagnostics(j: &Json) -> Vec<Diagnostic> {
    j.as_array()
        .into_iter()
        .flatten()
        .map(|d| Diagnostic {
            level: if d["level"].as_str() == Some("error") { Level::Error } else { Level::Warning },
            code: text_of(d, "code"),
            message: text_of(d, "message"),
            file: text_of(d, "file"),
            subject: d.get("subject").filter(|s| s.is_object()).map(|s| Subject { kind: text_of(s, "kind"), name: text_of(s, "name") }),
            pair: match texts(d, "pair").as_slice() {
                [a, b] => Some([a.clone(), b.clone()]),
                _ => None,
            },
        })
        .collect()
}

/// \[experimental\] One thing that happened in a space, for a host (#74): what
/// [`Space::on_event`], [`ServeOptions::on_event`], [`McpOptions::on_event`] and `lorefile serve
/// --events-log` give. It serializes to one JSON object whose `kind` is the case's name in
/// `snake_case` (`proposal_created`, `check_blocked`, …), then its fields; `at` is when it
/// happened, RFC 3339 in UTC. More cases and fields may come in a 0.4.x release; match with `..`
/// and a `_` arm.
///
/// Every line `.lorefile/activity.jsonl` gets about a proposal has its event beside it, and every
/// save of the space's files sends one [`Event::SpaceChanged`]; the activity log itself is
/// unchanged. A check writes no activity line and still sends one event.
///
/// **Private definitions stay out by default.** An event reads the space as a caller who may not
/// see private definitions reads it, whoever caused it: a file that holds or names a private
/// definition reads `(private)`, a summary that would name one reads "a change to a private
/// definition", and a check of a private action names the action `(private)`. Guardrails are named
/// by id only. A host that wants the names asks for them ([`Space::events_private`],
/// [`ServeOptions::events_private`], [`McpOptions::events_private`], `lorefile serve
/// --events-private`): then what its callback, its file or its webhook receives carries them.
///
/// ```
/// use lorefile::Event;
/// fn audit(e: &Event) {
///     match e {
///         Event::CheckBlocked { action, failed, actor, .. } => println!("{} asked {} and was blocked by {}", actor.name, action, failed.join(", ")),
///         Event::ProposalCreated { id, summary, .. } => println!("{} waits for a person: {}", id, summary),
///         _ => {}
///     }
///     // one line of `lorefile serve --events-log`
///     println!("{}", serde_json::to_string(e).unwrap());
/// }
/// # let _ = audit;
/// ```
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Event {
    /// A proposal was queued for a person: by an agent (MCP `propose_patch`, `propose_change`,
    /// `propose_bundle`, a reported check, `learn_file`, `learn_run`, [`Space::propose`]) or as an
    /// import ([`Space::import_markdown`], `lorefile import` through a server). `files` are the
    /// files it would write.
    #[non_exhaustive]
    ProposalCreated {
        /// The space's id: its name in the server's addresses (`/s/<id>/`); in the library, the
        /// folder's name.
        space: String,
        /// The proposal's id (`p-20261207-1402-1`).
        id: String,
        /// Who proposed it.
        actor: Actor,
        /// The files it would write.
        files: Vec<String>,
        /// What it changes, in one sentence.
        summary: String,
        /// \[experimental\] `for` in JSON (0.4.23): who it waits for, by name as the space writes them ("Sam
        /// Lee"), each once: the owner of each definition it changes, else that definition's area's owner and
        /// reviewer. A team is nobody. Empty when nobody in particular, and when it is about a private
        /// definition (unless private detail was asked for).
        #[serde(rename = "for")]
        waits_for: Vec<String>,
        /// \[experimental\] Where it is on the page, as an address's fragment (`#review/p-20261216-1`): put the
        /// page's own address in front.
        page: String,
        /// When.
        at: String,
    },
    /// \[experimental\] A person asked for a review of their branch (Ask for review, 0.4.23): it waits for
    /// everyone who may accept it but them. Told at once: a person waits on a person.
    #[non_exhaustive]
    ReviewAsked {
        /// The space's id.
        space: String,
        /// The review's id (`draft-priya`), as Needs you and [`Event::ReviewAnswered`] name it.
        id: String,
        /// Whose branch it is, by the name they go by ("Priya Shah", or the name your app's sign-in gave).
        person: String,
        /// Who asked.
        by: Actor,
        /// How many saves it holds.
        saves: usize,
        /// What they said about it, in their words; a note that names a private definition reads
        /// "A note on a private definition: not shown here.", unless private detail was asked for.
        says: String,
        /// `for` in JSON: empty, which means everyone who may accept it but the person who asked.
        #[serde(rename = "for")]
        waits_for: Vec<String>,
        /// Where to review it on the page (`#publish/of:priya`).
        page: String,
        /// When.
        at: String,
    },
    /// \[experimental\] A person answered an Ask for review (0.4.23): accepted all of it (`accepted`), part of it
    /// (`part`, the rest stays on the branch), or said Not now (`not_now`). It waits for the person who asked.
    #[non_exhaustive]
    ReviewAnswered {
        /// The space's id.
        space: String,
        /// The review's id (`draft-priya`).
        id: String,
        /// Whose branch it is, as [`Event::ReviewAsked`] named them.
        person: String,
        /// Who answered.
        by: Actor,
        /// `accepted`, `part` or `not_now`.
        answer: String,
        /// How many saves stayed on the branch.
        left: usize,
        /// Why, in the reviewer's words (empty when none was given); masked as `says` is.
        why: String,
        /// `for` in JSON: the person who asked, by name as the space writes them when People knows them.
        #[serde(rename = "for")]
        waits_for: Vec<String>,
        /// Where they see it on the page: `#publish` (their branch) or, all accepted, `#history`.
        page: String,
        /// When.
        at: String,
    },
    /// A person accepted a proposal, and its files were written (on the page, or
    /// [`Space::accept`]). `partial` is true when the page accepted some areas of an import or a
    /// bundle and the rest still waits; the last part accepted says `false`.
    #[non_exhaustive]
    ProposalAccepted {
        /// The space's id.
        space: String,
        /// The proposal's id.
        id: String,
        /// Who accepted it.
        by: Actor,
        /// The commit the accept made, when the space's folder keeps its own history.
        commit: Option<String>,
        /// The files written.
        files: Vec<String>,
        /// Some of it still waits.
        partial: bool,
        /// When.
        at: String,
    },
    /// One person of several a space's policy asks for approved a proposal (preview
    /// `origin-policy@1`): nothing is written until the last of them accepts.
    #[non_exhaustive]
    ProposalApproved {
        /// The space's id.
        space: String,
        /// The proposal's id.
        id: String,
        /// Who approved it.
        by: Actor,
        /// How many people have approved it so far.
        approvals: usize,
        /// How many the policy asks for.
        needed: usize,
        /// When.
        at: String,
    },
    /// A person set a proposal aside ("Not now"): it waits no more, and nothing was written.
    #[non_exhaustive]
    ProposalDismissed {
        /// The space's id.
        space: String,
        /// The proposal's id.
        id: String,
        /// Who set it aside.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] A person's own AI saved to that person's branch (My branch, specs/2026-12-15-my-branch.md):
    /// they and their AIs read it at once; `main`, which everyone else reads, has not changed. A
    /// Publish of the branch sends [`Event::SpaceChanged`]. Before 0.4.20 such a save sent
    /// [`Event::ProposalCreated`].
    #[non_exhaustive]
    BranchSaved {
        /// The space's id.
        space: String,
        /// The save's id (`s-3f2a91c0d4`).
        save: String,
        /// The AI that saved it.
        actor: Actor,
        /// The person whose branch it is, by name.
        person: String,
        /// The files it changed.
        files: Vec<String>,
        /// What it changes, in one sentence.
        summary: String,
        /// When.
        at: String,
    },
    /// A person made a proposal they had set aside wait again ("Look again"). Nothing was written.
    #[non_exhaustive]
    ProposalReopened {
        /// The space's id.
        space: String,
        /// The proposal's id.
        id: String,
        /// Who looked again.
        by: Actor,
        /// When.
        at: String,
    },
    /// A person undid an accepted proposal ("Take it back"): its files were put back as they were
    /// before the accept, and it waits for review again. An [`Event::SpaceChanged`] says the save.
    #[non_exhaustive]
    ProposalTakenBack {
        /// The space's id.
        space: String,
        /// The proposal's id.
        id: String,
        /// Who took it back.
        by: Actor,
        /// The commit that put the files back, when the space's folder keeps its own history.
        commit: Option<String>,
        /// The files put back.
        files: Vec<String>,
        /// When.
        at: String,
    },
    /// A check said no (`verdict` is `fail`) or could not be worked out (`unknown`): MCP
    /// `validate`, [`Space::check`], the page's check. `lorefile check` sends none.
    #[non_exhaustive]
    CheckBlocked {
        /// The space's id.
        space: String,
        /// The action checked; `(private)` for a private action, unless private detail was asked for.
        action: String,
        /// Who asked: the token, connection, agent, app or person that sent the check.
        actor: Actor,
        /// The caller the check named, when one was said or a person bound one to the connection.
        caller: Option<String>,
        /// How that name is known: `said` or `connection`.
        known_by: Option<String>,
        /// `fail` or `unknown`.
        verdict: String,
        /// The ids of the blocking guardrails that failed or could not be worked out, each once.
        failed: Vec<String>,
        /// The ids of the guardrails that only warned, each once.
        warned: Vec<String>,
        /// Who approves, for these inputs, as the answer says it (empty when nobody does).
        requires_approval_from: String,
        /// When.
        at: String,
    },
    /// A check said the action may go ahead (`verdict` is `pass`, or `warn` with the ids of the
    /// guardrails that warned in `warned`). Ask whoever `requires_approval_from` names first.
    #[non_exhaustive]
    CheckPassed {
        /// The space's id.
        space: String,
        /// The action checked; `(private)` for a private action, unless private detail was asked for.
        action: String,
        /// Who asked: the token, connection, agent, app or person that sent the check.
        actor: Actor,
        /// The caller the check named, when one was said or a person bound one to the connection.
        caller: Option<String>,
        /// How that name is known: `said` or `connection`.
        known_by: Option<String>,
        /// `pass` or `warn`.
        verdict: String,
        /// Empty: a check that passed has no failed blocking guardrail.
        failed: Vec<String>,
        /// The ids of the guardrails that warned, each once.
        warned: Vec<String>,
        /// Who approves, for these inputs, as the answer says it (empty when nobody does).
        requires_approval_from: String,
        /// When.
        at: String,
    },
    /// The space's files changed: saved by Lorefile (`outside: false`, with who, which files, what
    /// in one sentence and the commit: an accept, a page edit, an agent's change written straight
    /// in, Undo, Take it back), or changed outside it and noticed (`outside: true`, with none of
    /// those: Lorefile doesn't know which files or who). A server notices when a request reads the
    /// space, the library when [`Space::refresh`] reads it again. One event per save, and one per
    /// change noticed.
    #[non_exhaustive]
    SpaceChanged {
        /// The space's id.
        space: String,
        /// The files a save wrote or removed; empty for a change made outside.
        files: Vec<String>,
        /// Who saved it; `None` for a change made outside.
        by: Option<Actor>,
        /// What the save changed, in one sentence (the commit's subject); `None` for a change made
        /// outside.
        summary: Option<String>,
        /// The commit the save made, when the space's folder keeps its own history.
        commit: Option<String>,
        /// It was changed outside Lorefile.
        outside: bool,
        /// When.
        at: String,
    },
    /// A server took a named token, an OAuth connection, or a caller your app's sign-in verified
    /// ([`ServeOptions::identify`], named by its `verified_by`): at the first request of each MCP
    /// session, then at most once every 300 seconds for the same one. The owner's agent token sends
    /// none.
    #[non_exhaustive]
    TokenUsed {
        /// The token's name (`lorefile token add`), the connection's name, or the sign-in that
        /// verified a host's caller (its `verified_by`).
        token: String,
        /// `token`, `connection` or `host`, as [`Actor::via`] says them.
        via: String,
        /// What it may do: `read`, `propose` or `direct`.
        level: String,
        /// When.
        at: String,
    },
    /// \[experimental\] A person said an AI's answer built on these definitions was wrong ("This answer is
    /// wrong", specs/2026-12-16-usage-and-flags.md): a flag waits in Needs you for whoever may edit. It carries
    /// the definitions' names, never the person's note. A second note on the same person's open flag sends one too.
    #[non_exhaustive]
    AnswerFlagged {
        /// The space's id.
        space: String,
        /// The flag's id (`f-20261216-1`).
        id: String,
        /// Who flagged it: a person on the page.
        by: Actor,
        /// The definitions, each `kind name` (`source globex_weekly`); `(private)` for a private one, unless
        /// private detail was asked for.
        about: Vec<String>,
        /// When.
        at: String,
    },
    /// \[experimental\] A person closed a flag: `fixed`, `right` (as it is: the why was saved as a decision on the
    /// definition) or `aside` (not about a definition).
    #[non_exhaustive]
    FlagClosed {
        /// The space's id.
        space: String,
        /// The flag's id.
        id: String,
        /// Who closed it.
        by: Actor,
        /// `fixed`, `right` or `aside`.
        state: String,
        /// When.
        at: String,
    },
    /// \[experimental\] A person marked a release on the page (specs/2026-12-16-releases-and-email.md, Part
    /// A): a name on `main` as it is now. Nothing in the space changed. `name` reads `(private)` and `note` is
    /// left out when they name a private definition, unless private detail was asked for.
    #[non_exhaustive]
    ReleaseMarked {
        /// The space's id.
        space: String,
        /// As the person typed it: `December release`.
        name: String,
        /// Its id: `december-release`.
        id: String,
        /// The commit of `main` it marks.
        commit: String,
        /// Who marked it: a person on the page.
        by: Actor,
        /// What the person wrote beside it, if anything.
        note: Option<String>,
        /// When.
        at: String,
    },
    /// \[experimental\] A person removed a release's name. `main` and its history keep every commit.
    #[non_exhaustive]
    ReleaseRemoved {
        /// The space's id.
        space: String,
        /// Its name, read as in [`Event::ReleaseMarked`].
        name: String,
        /// Its id.
        id: String,
        /// Who removed it.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] Who opens which space changed (specs/2026-12-18-access-per-space-in-workspace.md, Part
    /// 8): a person added or removed, or given another role or list of spaces, by the workspace's owner or by an
    /// Owner of a space, on the page. It is the server's, not one space's: [`Event::space`] is `None`. The same
    /// change is a line in `.lorefile/team-log.jsonl`.
    #[non_exhaustive]
    AccessChanged {
        /// The person whose access changed, by name.
        person: String,
        /// Who changed it.
        by: Actor,
        /// The spaces the change touches, by id; empty when it was every space.
        spaces: Vec<String>,
        /// The change in words, as the log keeps it: `gave Priya client-northwind as Reader`.
        said: String,
        /// When.
        at: String,
    },
    /// \[experimental\] The workspace's owner archived a space (specs/2026-12-18-access-per-space-in-workspace.md,
    /// Part 14): hidden from everybody but them, read-only, nothing deleted. A line in `team-log.jsonl` too.
    #[non_exhaustive]
    SpaceArchived {
        /// The space's id.
        space: String,
        /// Who archived it: the owner on the page.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] The workspace's owner restored an archived space: everybody who opens it sees it again.
    #[non_exhaustive]
    SpaceRestored {
        /// The space's id.
        space: String,
        /// Who restored it.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] The workspace's owner deleted an archived space for good: its folder and its history left the
    /// workspace, and its id may be used again.
    #[non_exhaustive]
    SpaceDeleted {
        /// The space's id.
        space: String,
        /// Who deleted it.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] A person's branch that changes the workspace's spaces was published
    /// (specs/2026-12-18-changing-spaces-on-your-branch.md, Part 6): spaces made, definitions moved, spaces merged,
    /// renamed and archived, said once, beside each space's [`Event::SpaceChanged`]. It is the workspace's, not one
    /// space's: [`Event::space`] is `None`.
    #[non_exhaustive]
    StructurePublished {
        /// Whose branch it was, by name.
        person: String,
        /// Who published it: the person, or whoever accepted it.
        by: Actor,
        /// The review card's first line: `Priya: new space globex-eu, 12 definitions moved from client-globex`.
        said: String,
        /// The spaces made on the branch, now live, by id.
        made: Vec<String>,
        /// Each definition moved: `entity Order: client-globex → globex-eu`.
        moved: Vec<String>,
        /// Each merge: `client-globex-eu → client-globex`.
        merged: Vec<String>,
        /// Each rename: `client-globex: Globex US`.
        renamed: Vec<String>,
        /// The spaces a merge archived, by id.
        archived: Vec<String>,
        /// When.
        at: String,
    },
    /// \[experimental\] A customer key was made (specs/2026-12-19-client-data-with-context.md, Part 3.2), through a
    /// running server: by a key-making key on `/api/keys`, or by the owner on the page. The command line and the library
    /// write the line in `team-log.jsonl` only, as no server is there to send an event. It is the workspace's:
    /// [`Event::space`] is `None`, and the space it reads is named here. Never the key itself.
    #[non_exhaustive]
    KeyMade {
        /// The key's name.
        key: String,
        /// The one space it reads, by id.
        reads: String,
        /// Who made it: the key-making key by its name, or a person.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] A customer key was revoked: its next call is refused.
    #[non_exhaustive]
    KeyRevoked {
        /// The key's name.
        key: String,
        /// The one space it read, by id.
        reads: String,
        /// Who revoked it.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] A key-making key was made (specs/2026-12-19-client-data-with-context.md, Part 3.2) by the owner,
    /// through a running server: the page or `POST /api/keys/makers`. The command line and the library write the line in
    /// `team-log.jsonl` only, as no server is there to send an event. It is the workspace's: [`Event::space`] is `None`.
    /// Never the key itself.
    #[non_exhaustive]
    KeyMakerMade {
        /// The key's name.
        key: String,
        /// The spaces it makes customer keys for, by id; `None` (`null`): every space that isn't internal; an empty
        /// list: none (its spaces were all taken off its list).
        spaces: Option<Vec<String>>,
        /// Who made it: the owner.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] A key-making key was revoked: its next call is refused, and the customer keys it made go on
    /// working.
    #[non_exhaustive]
    KeyMakerRevoked {
        /// The key's name.
        key: String,
        /// The spaces it made customer keys for, by id; `None` (`null`): every space that isn't internal; an empty
        /// list: none (its spaces were all taken off its list).
        spaces: Option<Vec<String>>,
        /// Who revoked it.
        by: Actor,
        /// When.
        at: String,
    },
    /// \[experimental\] Somebody's AI app, or an app key, called one of the team's other tools
    /// (`lorefile serve --team-tools`): one for each call, also one that was refused. The same facts are a line in the log
    /// on the Tools page. Never what was asked or answered, and never a key. It is the workspace's: [`Event::space`] is
    /// `None`.
    #[non_exhaustive]
    TeamToolCalled {
        /// Whose AI app called, or the app key's name.
        who: String,
        /// The AI app; `None` for an app key.
        app: Option<String>,
        /// The MCP, by the name the owner gave it; `None` when there is none of the name that was asked for.
        mcp: Option<String>,
        /// The tool; `None` when the MCP has none of the name that was asked for.
        tool: Option<String>,
        /// How it ended: `went through`, `refused`, `the tool failed`, `timed out`, `key refused`, `not supported` or
        /// `couldn't be done`.
        ended: String,
        /// Why, when it didn't go through, in Lorefile's own words.
        why: Option<String>,
        /// The arguments' names, never their values.
        args: Vec<String>,
        /// How long it took, in milliseconds.
        ms: u64,
        /// When.
        at: String,
    },
    /// \[experimental\] The server's owner changed the team's other tools, or who may use them
    /// (`lorefile serve --team-tools`). It is the workspace's: [`Event::space`] is `None`.
    #[non_exhaustive]
    TeamToolsChanged {
        /// Who changed it: the owner, by the name they typed.
        by: String,
        /// The change in words, as the log keeps it: `gave orders-app-qa: find on acme-mongodb-qa`.
        said: String,
        /// When.
        at: String,
    },
    /// The webhook fell behind (the `webhook` feature): this many events were dropped, the oldest
    /// first, because 1,000 were waiting to be sent. Only the webhook sends it.
    #[non_exhaustive]
    EventsDropped {
        /// How many were dropped.
        count: u64,
        /// When.
        at: String,
    },
}

impl Event {
    /// \[experimental\] The `kind` word it serializes with: `proposal_created`, `check_blocked`, ….
    pub fn kind(&self) -> &'static str {
        match self {
            Event::ProposalCreated { .. } => "proposal_created",
            Event::ProposalAccepted { .. } => "proposal_accepted",
            Event::ProposalApproved { .. } => "proposal_approved",
            Event::ProposalDismissed { .. } => "proposal_dismissed",
            Event::ProposalReopened { .. } => "proposal_reopened",
            Event::BranchSaved { .. } => "branch_saved",
            Event::ProposalTakenBack { .. } => "proposal_taken_back",
            Event::CheckBlocked { .. } => "check_blocked",
            Event::CheckPassed { .. } => "check_passed",
            Event::SpaceChanged { .. } => "space_changed",
            Event::TokenUsed { .. } => "token_used",
            Event::EventsDropped { .. } => "events_dropped",
            Event::AnswerFlagged { .. } => "answer_flagged",
            Event::FlagClosed { .. } => "flag_closed",
            Event::ReleaseMarked { .. } => "release_marked",
            Event::ReleaseRemoved { .. } => "release_removed",
            Event::ReviewAsked { .. } => "review_asked",
            Event::ReviewAnswered { .. } => "review_answered",
            Event::AccessChanged { .. } => "access_changed",
            Event::SpaceArchived { .. } => "space_archived",
            Event::SpaceRestored { .. } => "space_restored",
            Event::SpaceDeleted { .. } => "space_deleted",
            Event::StructurePublished { .. } => "structure_published",
            Event::KeyMade { .. } => "key_made",
            Event::KeyRevoked { .. } => "key_revoked",
            Event::KeyMakerMade { .. } => "key_maker_made",
            Event::KeyMakerRevoked { .. } => "key_maker_revoked",
            Event::TeamToolCalled { .. } => "team_tool_called",
            Event::TeamToolsChanged { .. } => "team_tools_changed",
        }
    }

    /// \[experimental\] The space it happened in; `None` for [`Event::TokenUsed`],
    /// [`Event::AccessChanged`], [`Event::StructurePublished`], [`Event::KeyMade`], [`Event::KeyRevoked`],
    /// [`Event::KeyMakerMade`], [`Event::KeyMakerRevoked`], [`Event::TeamToolCalled`],
    /// [`Event::TeamToolsChanged`] and [`Event::EventsDropped`], which are the server's.
    pub fn space(&self) -> Option<&str> {
        match self {
            Event::ProposalCreated { space, .. }
            | Event::ProposalAccepted { space, .. }
            | Event::ProposalApproved { space, .. }
            | Event::ProposalDismissed { space, .. }
            | Event::ProposalReopened { space, .. }
            | Event::BranchSaved { space, .. }
            | Event::ProposalTakenBack { space, .. }
            | Event::CheckBlocked { space, .. }
            | Event::CheckPassed { space, .. }
            | Event::SpaceChanged { space, .. }
            | Event::AnswerFlagged { space, .. }
            | Event::FlagClosed { space, .. }
            | Event::ReleaseMarked { space, .. }
            | Event::ReleaseRemoved { space, .. }
            | Event::ReviewAsked { space, .. }
            | Event::ReviewAnswered { space, .. }
            | Event::SpaceArchived { space, .. }
            | Event::SpaceRestored { space, .. }
            | Event::SpaceDeleted { space, .. } => Some(space),
            Event::TokenUsed { .. } | Event::EventsDropped { .. } | Event::AccessChanged { .. } | Event::StructurePublished { .. } | Event::KeyMade { .. } | Event::KeyRevoked { .. } | Event::KeyMakerMade { .. } | Event::KeyMakerRevoked { .. } | Event::TeamToolCalled { .. } | Event::TeamToolsChanged { .. } => None,
        }
    }

    /// \[experimental\] When it happened, RFC 3339 in UTC.
    pub fn at(&self) -> &str {
        match self {
            Event::ProposalCreated { at, .. }
            | Event::ProposalAccepted { at, .. }
            | Event::ProposalApproved { at, .. }
            | Event::ProposalDismissed { at, .. }
            | Event::ProposalReopened { at, .. }
            | Event::BranchSaved { at, .. }
            | Event::ProposalTakenBack { at, .. }
            | Event::CheckBlocked { at, .. }
            | Event::CheckPassed { at, .. }
            | Event::SpaceChanged { at, .. }
            | Event::TokenUsed { at, .. }
            | Event::AnswerFlagged { at, .. }
            | Event::FlagClosed { at, .. }
            | Event::ReleaseMarked { at, .. }
            | Event::ReleaseRemoved { at, .. }
            | Event::ReviewAsked { at, .. }
            | Event::ReviewAnswered { at, .. }
            | Event::AccessChanged { at, .. }
            | Event::SpaceArchived { at, .. }
            | Event::SpaceRestored { at, .. }
            | Event::SpaceDeleted { at, .. }
            | Event::StructurePublished { at, .. }
            | Event::KeyMade { at, .. }
            | Event::KeyRevoked { at, .. }
            | Event::KeyMakerMade { at, .. }
            | Event::KeyMakerRevoked { at, .. }
            | Event::TeamToolCalled { at, .. }
            | Event::TeamToolsChanged { at, .. }
            | Event::EventsDropped { at, .. } => at,
        }
    }

    /// Its space, named once it is told (`events::settle`).
    pub(crate) fn set_space(&mut self, name: &str) {
        match self {
            Event::ProposalCreated { space, .. }
            | Event::ProposalAccepted { space, .. }
            | Event::ProposalApproved { space, .. }
            | Event::ProposalDismissed { space, .. }
            | Event::ProposalReopened { space, .. }
            | Event::BranchSaved { space, .. }
            | Event::ProposalTakenBack { space, .. }
            | Event::CheckBlocked { space, .. }
            | Event::CheckPassed { space, .. }
            | Event::SpaceChanged { space, .. }
            | Event::AnswerFlagged { space, .. }
            | Event::FlagClosed { space, .. }
            | Event::ReleaseMarked { space, .. }
            | Event::ReleaseRemoved { space, .. }
            | Event::ReviewAsked { space, .. }
            | Event::ReviewAnswered { space, .. }
            | Event::SpaceArchived { space, .. }
            | Event::SpaceRestored { space, .. }
            | Event::SpaceDeleted { space, .. } => *space = name.to_string(),
            Event::TokenUsed { .. } | Event::EventsDropped { .. } | Event::AccessChanged { .. } | Event::StructurePublished { .. } | Event::KeyMade { .. } | Event::KeyRevoked { .. } | Event::KeyMakerMade { .. } | Event::KeyMakerRevoked { .. } | Event::TeamToolCalled { .. } | Event::TeamToolsChanged { .. } => {}
        }
    }

    /// The files it names, for `events::settle` to read a file under `private/` as `(private)`.
    pub(crate) fn files_mut(&mut self) -> Option<&mut Vec<String>> {
        match self {
            Event::ProposalCreated { files, .. } | Event::ProposalAccepted { files, .. } | Event::ProposalTakenBack { files, .. } | Event::SpaceChanged { files, .. } | Event::BranchSaved { files, .. } => Some(files),
            _ => None,
        }
    }
}

/// \[experimental\] Who did something, in an [`Event`]: built from the author the activity log
/// records (`agent via MCP (token "nightly", made 5 Dec) as support-agent`, `Kim via page`), cut
/// into what a host joins on, so no host parses the sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Actor {
    /// The caller a person bound to the connection (`lorefile mcp --as`, a token's `--as`, an
    /// OAuth connection's "Acts as"), else the name the agent or app gave itself (`Claude Code`,
    /// `shop-assistant`) or its token's or connection's name, or the person's name (`Kim`);
    /// `agent` or `person` when none was given.
    pub name: String,
    /// How it came, one word: `token` (a named token), `connection` (an OAuth connection),
    /// `client` (an agent on the agent token or stdio), `library` (an app's
    /// [`Space`] or [`McpSession`]), `page` (a person on the page), `cli` (the command line),
    /// `api` (the page's tool runner), `host` (a caller the app running the server vouched for),
    /// or `other`.
    pub via: String,
    /// The named token's or OAuth connection's name when `via` is `token` or `connection`, or the
    /// sign-in that verified a `host` caller, as [`Event::TokenUsed`] names it; `None` otherwise.
    pub token: Option<String>,
    /// The author as the activity log records it, in full, for a person to read.
    pub label: String,
    /// `connection` when a person bound `name` to the connection, `said` otherwise.
    pub known_by: String,
}

/// What an action is checked with: its inputs (a row's key, a value, or a whole row), the kinds
/// an input is, the metrics a rule reads, and who is asking.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    values: serde_json::Map<String, Json>,
    kinds: serde_json::Map<String, Json>,
    metrics: serde_json::Map<String, Json>,
    caller: Option<String>,
    verified: Option<Verified>,
}

impl Inputs {
    /// No inputs yet.
    pub fn new() -> Inputs {
        Inputs::default()
    }

    /// An input: a row's key (`"O-1001"`), a value (`80`, `"won"`), or a whole row as a JSON
    /// object (a row fetched from a system Lorefile never reads).
    pub fn set(mut self, input: &str, value: impl Into<serde_json::Value>) -> Inputs {
        self.values.insert(input.to_string(), value.into());
        self
    }

    /// Which kind of entity an input is, as `lorefile check --kind order=WholesaleOrder`.
    pub fn kind(mut self, input: &str, entity: &str) -> Inputs {
        self.kinds.insert(input.to_string(), json!(entity));
        self
    }

    /// A metric's value the caller read, for a rule that reads `metric("name")`, as `--metric`.
    pub fn metric(mut self, name: &str, value: impl Into<serde_json::Value>) -> Inputs {
        self.metrics.insert(name.to_string(), value.into());
        self
    }

    /// Who is asking (`may_be_called_by`), taken as said, as `--caller` and over stdio.
    pub fn caller(mut self, name: &str) -> Inputs {
        self.caller = Some(name.to_string());
        self
    }

    /// \[experimental\] Who is asking, as your app verified them (#73): the check answers for
    /// [`Verified::name`] with `known_by: connection`, as for a name a person bound to a connection,
    /// and its [`Caller::verified_by`] and [`Caller::verified_at`] say who verified it and when. A
    /// [`Inputs::caller`] naming someone else is ignored, with a note. Lorefile checks no token: the
    /// `Verified` is your app's word that it signed this caller in.
    ///
    /// ```
    /// use lorefile::{Inputs, Space, Verified};
    /// let space = Space::load(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
    /// let who = Verified::new("support-agent", "acme-sign-in")?; // after your app checked its own sign-in
    /// let order = serde_json::json!({ "order_id": "O-9", "status": "delivered", "total_usd": 50.0, "is_first_order": true });
    /// let check = space.check("cancel_order", &Inputs::new().set("order", order).verified(&who))?;
    /// let caller = check.caller.unwrap();
    /// assert_eq!((caller.known_by.as_str(), caller.verified_by.as_deref()), ("connection", Some("acme-sign-in")));
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    pub fn verified(mut self, who: &Verified) -> Inputs {
        self.verified = Some(who.clone());
        self
    }
}

/// \[experimental\] A caller your app verified (#73): a name, who verified it (`verified_by`, a plain
/// label your app chooses, such as the name of its sign-in) and when ([`Verified::new`] is that
/// moment). Only your code makes one, after its own sign-in said yes; an agent never sends it, and
/// Lorefile reads no token, key or credential to make it. It is what [`Inputs::verified`],
/// [`Decider::verified`] and a server's [`HostCaller`] take.
#[derive(Clone)]
pub struct Verified {
    name: String,
    verified_by: String,
    at: String,
    /// The sign-in that names this caller as a person ([`Verified::person_of`]).
    person_of: Option<String>,
}

/// It prints the name and who verified it, and the sign-in it names a person by when it does.
impl std::fmt::Debug for Verified {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Verified");
        d.field("name", &self.name).field("verified_by", &self.verified_by);
        if let Some(p) = &self.person_of {
            d.field("person_of", p);
        }
        d.finish()
    }
}

impl Verified {
    /// \[experimental\] `name`, verified now by `verified_by` (your sign-in's name: `acme-sign-in`).
    ///
    /// ```
    /// let who = lorefile::Verified::new("support-agent", "acme-sign-in")?;
    /// assert_eq!((who.name(), who.verified_by()), ("support-agent", "acme-sign-in"));
    /// assert!(lorefile::Verified::new("nobody", "acme-sign-in").is_err());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name `--as` refuses (empty, `nobody`, an address, over 60
    /// characters, or other characters than letters, digits, spaces and `. - ' _ & /`), and a
    /// `verified_by` that isn't 1 to 60 of `a-z`, `0-9`, `-`, `_` and `.`.
    pub fn new(name: &str, verified_by: &str) -> Result<Verified, Error> {
        let name = match crate::approvals::acts_as_flag(name) {
            Ok(Some(n)) => n,
            Ok(None) => return Err(Error::Refused { message: "a verified caller needs a name, like support-agent".into() }),
            Err(_) if crate::approvals::is_nobody(name.trim()) => return Err(Error::Refused { message: "`nobody` means no agent at all; a verified caller is someone your app signed in, by name".into() }),
            Err(message) => return Err(Error::Refused { message }),
        };
        let issuer_ok = (1..=60).contains(&verified_by.len()) && verified_by.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
        if !issuer_ok {
            return Err(Error::Refused { message: "verified_by is 1 to 60 of a-z, 0-9, - _ . (`acme-sign-in`): a plain label for who verified the caller, never a token".into() });
        }
        Ok(Verified { name, verified_by: verified_by.to_string(), at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(), person_of: None })
    }

    /// \[experimental\] This caller is the person [`Verified::name`], as the sign-in `sign_in` names them
    /// on your app's page (specs/2026-12-15-my-branch.md, decision 5). Set it on the AI apps a person
    /// connected, never on a shared workspace token: what such a caller saves then goes to that person's
    /// own branch, the one their page edits use (`Verified::new(name, sign_in)` on the page), which they
    /// and their AIs read at once until they publish it. History still credits this caller's own
    /// `verified_by`. Without it, what the caller saves waits as a suggestion, as before.
    ///
    /// ```
    /// use lorefile::Verified;
    /// let page = Verified::new("Priya Shah", "acme-app")?;
    /// let chatgpt = Verified::new("Priya Shah", "priya-via-chatgpt")?.person_of("acme-app")?;
    /// assert_eq!((page.person_of_sign_in(), chatgpt.person_of_sign_in()), (None, Some("acme-app")));
    /// assert!(Verified::new("Priya Shah", "priya-via-chatgpt")?.person_of("Acme App").is_err());
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a `sign_in` that isn't 1 to 60 of `a-z`, `0-9`, `-`, `_` and `.`, as `verified_by`.
    pub fn person_of(mut self, sign_in: &str) -> Result<Verified, Error> {
        let ok = (1..=60).contains(&sign_in.len()) && sign_in.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
        if !ok {
            return Err(Error::Refused { message: "person_of names a sign-in, 1 to 60 of a-z, 0-9, - _ . (`acme-app`), as verified_by: the label your page's sign-in gives".into() });
        }
        self.person_of = Some(sign_in.to_string());
        Ok(self)
    }

    /// \[experimental\] The sign-in that names this caller as a person, if your app said so ([`Verified::person_of`]).
    pub fn person_of_sign_in(&self) -> Option<&str> {
        self.person_of.as_deref()
    }

    /// \[experimental\] The caller's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// \[experimental\] Who verified it: `acme-sign-in`.
    pub fn verified_by(&self) -> &str {
        &self.verified_by
    }

    /// \[experimental\] When it was verified, RFC 3339 in UTC: `2026-12-07T14:02:11Z`.
    pub fn verified_at(&self) -> &str {
        &self.at
    }

    /// The fact a check says beside the name: who verified it and when.
    fn fact(&self) -> crate::approvals::HostVerified {
        crate::approvals::HostVerified { verified_by: self.verified_by.clone(), at: self.at.clone() }
    }
}

/// What a check answers about its guardrails. Who must approve before the action runs is the
/// other half of the answer: [`Check::requires_approval_from`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Every blocking guardrail passed. The action may go ahead once whoever
    /// [`Check::requires_approval_from`] names has said yes (nobody, when it is empty).
    Pass,
    /// Only warnings failed: it may go ahead as a pass may, with a note (`lorefile check` says
    /// "may proceed").
    Warn,
    /// A blocking guardrail failed.
    Fail,
    /// The check could not be worked out (a field left out, rows not readable here). Never read
    /// it as a pass.
    Unknown,
}

impl Verdict {
    fn of(word: &str) -> Verdict {
        match word {
            "pass" => Verdict::Pass,
            "warn" => Verdict::Warn,
            "fail" => Verdict::Fail,
            _ => Verdict::Unknown,
        }
    }
}

/// How hard a guardrail stops an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// It blocks the action.
    Block,
    /// It warns.
    Warn,
    /// It says something.
    Info,
}

impl Severity {
    fn of(word: &str) -> Severity {
        match word {
            "block" => Severity::Block,
            "info" => Severity::Info,
            _ => Severity::Warn,
        }
    }
}

/// The answer to "may this action run with these inputs?", with the field names MCP `validate`
/// answers with.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Check {
    /// The action checked.
    pub action: String,
    /// Pass, warn, fail or unknown.
    pub verdict: Verdict,
    /// The answer in one sentence.
    pub summary: String,
    /// Who approves, for these inputs: a name, names joined with " and ", or empty.
    pub requires_approval_from: String,
    /// The `approvals:` entry that applies, when the action has some and it could be worked out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// Who asked and whether they may, when a caller was said ([`Inputs::caller`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// What running the action changes, as the action says.
    pub side_effects: String,
    /// Each guardrail the check ran, with its result.
    pub results: Vec<RuleResult>,
    /// A key that may be meant instead of one that didn't resolve.
    pub suggestions: Vec<Suggestion>,
    /// Each input, as it was resolved.
    pub inputs: Vec<CheckedInput>,
    /// Notes on how the answer was reached.
    pub notes: Vec<String>,
    /// What the answer relied on that no person has reviewed.
    pub unverified: Vec<String>,
    /// Guardrails the action skips, each with its reason.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedRule>,
}

impl Check {
    fn of(j: &Json) -> Check {
        let approval = j.get("approval").filter(|a| a.is_object()).map(|a| Approval { by: texts(a, "by"), entry: a.get("entry").and_then(|e| e.as_u64()).map(|e| e as usize), of: a.get("of").and_then(|e| e.as_u64()).unwrap_or(0) as usize, when: opt_text(a, "when") });
        let caller = j.get("caller").filter(|c| c.is_object()).map(|c| Caller { name: text_of(c, "name"), known_by: text_of(c, "known_by"), allowed: c.get("allowed").and_then(|v| v.as_bool()).unwrap_or(false), verified_by: opt_text(c, "verified_by"), verified_at: opt_text(c, "verified_at") });
        let list = |k: &str| j.get(k).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        Check {
            action: text_of(j, "action"),
            verdict: Verdict::of(j["verdict"].as_str().unwrap_or("")),
            summary: text_of(j, "summary"),
            requires_approval_from: text_of(j, "requires_approval_from"),
            approval,
            caller,
            side_effects: text_of(j, "side_effects"),
            results: list("results").iter().map(RuleResult::of).collect(),
            suggestions: list("suggestions").iter().map(|s| Suggestion { input: text_of(s, "input"), replace_with: text_of(s, "replace_with"), label: text_of(s, "label") }).collect(),
            inputs: list("inputs")
                .iter()
                .map(|i| CheckedInput { name: text_of(i, "name"), type_name: text_of(i, "type"), key: text_of(i, "key"), resolved: i["resolved"].as_bool().unwrap_or(false), record: i.get("record").cloned().unwrap_or(Json::Null), checked_as: texts(i, "checked_as"), value: i.get("value").cloned() })
                .collect(),
            notes: texts(j, "notes"),
            unverified: texts(j, "unverified"),
            skipped: list("skipped").iter().map(|s| SkippedRule { id: text_of(s, "id"), name: text_of(s, "name"), severity: Severity::of(s["severity"].as_str().unwrap_or("")), reason: text_of(s, "reason"), decided: opt_text(s, "decided"), private: s["private"].as_bool().unwrap_or(false) }).collect(),
        }
    }
}

/// The `approvals:` entry that applies to a check.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Approval {
    /// Who approves.
    pub by: Vec<String>,
    /// Which entry applies, counted from 1 as the check's text says it (`entry 2 of 4`), or none
    /// when no entry applies.
    pub entry: Option<usize>,
    /// How many entries the action has.
    pub of: usize,
    /// The entry's `when`, as written.
    pub when: Option<String>,
}

/// Who asked for a check, and whether they may call the action.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Caller {
    /// The caller's name.
    pub name: String,
    /// How the name is known: `said` (the agent's own word, taken as said) or `connection` (a name a
    /// person bound to the connection, which the agent can't change, or one your app verified:
    /// [`Inputs::verified`]).
    pub known_by: String,
    /// Whether this caller may call the action (`may_be_called_by`).
    pub allowed: bool,
    /// Who verified the caller, for one your app verified (0.4.5: [`Inputs::verified`], a server's
    /// [`ServeOptions::identify`]): its [`Verified::verified_by`]. `None` otherwise, and then not
    /// serialized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
    /// When it was verified, RFC 3339 in UTC, beside [`Caller::verified_by`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
}

/// One guardrail a check ran, and its result.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct RuleResult {
    /// The guardrail's id: `RT-002`.
    pub id: String,
    /// Its name; empty on a private guardrail's line held back.
    pub name: String,
    /// How hard it stops the action.
    pub severity: Severity,
    /// Whether the inputs passed it.
    pub passed: bool,
    /// What it applies to, as written.
    pub applies_to: String,
    /// Which inputs this evaluation was bound to.
    pub bound_to: Vec<String>,
    /// The rule, as written.
    pub rule: String,
    /// What the result means, in words.
    pub message: String,
    /// Why the guardrail exists.
    pub rationale: String,
    /// Why it could not be worked out, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Its grade in `trust.yaml`, when the space has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// Why the check ran it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub because: String,
    /// How to read this evaluation, when that is not plain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The waiver that let a broken rule through for this one row, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waived: Option<String>,
    /// A private guardrail's line, whose name and words are held back.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
}

impl RuleResult {
    fn of(r: &Json) -> RuleResult {
        RuleResult {
            id: text_of(r, "id"),
            name: text_of(r, "name"),
            severity: Severity::of(r["severity"].as_str().unwrap_or("")),
            passed: r["passed"].as_bool().unwrap_or(false),
            applies_to: text_of(r, "applies_to"),
            bound_to: texts(r, "bound_to"),
            rule: text_of(r, "rule"),
            message: text_of(r, "message"),
            rationale: text_of(r, "rationale"),
            error: opt_text(r, "error"),
            grade: opt_text(r, "grade"),
            because: text_of(r, "because"),
            note: opt_text(r, "note"),
            waived: opt_text(r, "waived"),
            private: r["private"].as_bool().unwrap_or(false),
        }
    }
}

/// A key that may be meant instead of one that didn't resolve.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Suggestion {
    /// The input.
    pub input: String,
    /// The key to use instead.
    pub replace_with: String,
    /// The row, in words.
    pub label: String,
}

/// One input of a check, as it was resolved.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct CheckedInput {
    /// The input's name.
    pub name: String,
    /// The entity (or value type) it takes.
    #[serde(rename = "type")]
    pub type_name: String,
    /// The key it was given or read.
    pub key: String,
    /// Whether its row was found.
    pub resolved: bool,
    /// The row the rules read (personal and restricted values masked).
    pub record: serde_json::Value,
    /// The kinds it was checked as.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checked_as: Vec<String>,
    /// A value input's value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

/// A guardrail the action skips, and why.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct SkippedRule {
    /// The guardrail's id.
    pub id: String,
    /// Its name; empty on a private guardrail held back.
    pub name: String,
    /// How hard it would stop the action.
    pub severity: Severity,
    /// The action's reason.
    pub reason: String,
    /// Who decided the skip, when and where, as far as the action says: `"Operations,
    /// 2026-11-15 (gmail thread-77)"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<String>,
    /// A private guardrail, whose name is held back.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
}

/// What a summary is asked for: an area, a task, a word budget. With none, the whole space.
#[derive(Debug, Clone, Default)]
pub struct SummaryAsk {
    area: Option<String>,
    task: Option<String>,
    max_words: Option<usize>,
}

impl SummaryAsk {
    /// The whole space.
    pub fn new() -> SummaryAsk {
        SummaryAsk::default()
    }

    /// One area (or a top area and its sub-areas) in full: `"Billing"`.
    pub fn area(mut self, area: &str) -> SummaryAsk {
        self.area = Some(area.to_string());
        self
    }

    /// What bears on one task: `"refund an order"`.
    pub fn task(mut self, task: &str) -> SummaryAsk {
        self.task = Some(task.to_string());
        self
    }

    /// At most this many words. Under 100 the answer is compact; under 40 is answered as 40.
    pub fn max_words(mut self, words: usize) -> SummaryAsk {
        self.max_words = Some(words);
        self
    }
}

/// Where an entity's rows live.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct WhereIs {
    /// The entity.
    pub entity: String,
    /// The connection its rows come from: `"warehouse"`.
    pub connection: Option<String>,
    /// The kind of that source: `"postgres"`, `"csv"`, `"website"`.
    pub source_kind: Option<String>,
    /// The table, when the source has tables.
    pub table: Option<String>,
    /// Whether this copy can read the rows here.
    pub readable_here: Option<bool>,
    /// Where the rows are, in words.
    pub hint: Option<String>,
    /// The whole answer, as MCP `where_is` gives it. Its fields are experimental: they may change
    /// in any 0.4.x release.
    pub detail: serde_json::Value,
}

/// A change for a person to accept: the op objects MCP `propose_patch` takes.
#[derive(Debug, Clone)]
pub struct Change {
    ops: Vec<Json>,
}

impl Change {
    /// The same op objects MCP `propose_patch` takes (`stability/mcp.txt` lists each op with
    /// its level): `{"op": "add_term", "term": "chargeback", "means": "Dispute", ...}`.
    pub fn ops(ops: impl IntoIterator<Item = serde_json::Value>) -> Change {
        Change { ops: ops.into_iter().collect() }
    }
}

/// Why a change is proposed, and which agent proposes it.
#[derive(Debug, Clone)]
pub struct Note {
    reason: String,
    agent: Option<String>,
}

impl Note {
    /// One sentence for the person who reviews it.
    pub fn new(reason: &str) -> Note {
        Note { reason: reason.to_string(), agent: None }
    }

    /// The agent's name, shown on the proposal: `"shop-assistant"`. At most 40 letters, digits,
    /// spaces and `. - _ +`. The proposal reads `agent via library (shop-assistant)`; the words
    /// before the name are always the library's, so a proposal is never a person's.
    pub fn from_agent(mut self, name: &str) -> Note {
        self.agent = Some(name.to_string());
        self
    }
}

/// What a change would write. Nothing is written.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Plan {
    /// Whether the space compiles with no errors with the change.
    pub ok: bool,
    /// The change in words: `"added word chargeback"`.
    pub summary: String,
    /// Each file it would write.
    pub files: Vec<PlannedFile>,
    /// What the change adds or leaves: every error, everything on the files it writes, and what
    /// it introduces.
    pub diagnostics: Vec<Diagnostic>,
}

/// One file a change would write.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct PlannedFile {
    /// Its path in the space.
    pub path: String,
    /// Its text now (empty for a new file).
    pub before: String,
    /// Its text with the change.
    pub after: String,
    /// Its text is held back (`before` and `after` are empty): the file holds or names a private
    /// definition and the caller didn't ask with [`Space::include_private`], or it holds a
    /// secret (W130) that is a list or a map, or is written in a way Lorefile couldn't mask.
    /// Shown text never carries a value W130 flags: each reads `(not shown)`, and an address
    /// keeps its host with `***` for its password.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held_back: bool,
}

/// A proposal waiting for a person.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Queued {
    /// The proposal's id: `"p-20261204-101502-3"`.
    pub id: String,
    /// The change in words.
    pub summary: String,
    /// The files it would write.
    pub files: Vec<String>,
    /// What happened, in MCP's words.
    pub note: String,
    /// Where it is: `.lorefile/proposals/<id>.json` in the space. For a space kept in a store
    /// ([`Space::open`]), the proposal is in the store's [`StateStore`] under [`Queued::id`], and this
    /// path, under the name Lorefile gave the space, is no file.
    pub path: std::path::PathBuf,
    /// For an import from notes (the experimental [`Space::import_markdown`]): each edit it
    /// carries, one line per edit, worded as the program words them (`"described Project"`,
    /// `"added the word \"job\" for Project"`). Three edited descriptions of one entity are three
    /// lines here and one definition in [`Waiting::definitions`]. Empty for any other proposal, and
    /// then not serialized.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// For an import from notes: each edit in the notes that was not read, with why, as `lorefile
    /// import --report` lists them (`"entities/Project.md: …"`). Empty for any other proposal, and
    /// then not serialized.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_read: Vec<String>,
}

/// \[experimental\] One run of your app's own agent: a short step log and what the run taught,
/// for [`Space::learn_run`].
#[derive(Debug, Clone)]
pub struct Run {
    name: String,
    at: String,
    steps: Vec<Json>,
    claims: Vec<Json>,
    reason: Option<String>,
    answers: Option<(String, Vec<usize>)>,
    agent: Option<String>,
}

impl Run {
    /// \[experimental\] `name`: one line, at most 80 characters (`"weekly post, 4 Dec"`); each
    /// decision points at `<name>#<step>`. `at`: the run's day, `"2026-12-04"`.
    pub fn new(name: &str, at: &str) -> Run {
        Run { name: name.to_string(), at: at.to_string(), steps: Vec::new(), claims: Vec::new(), reason: None, answers: None, agent: None }
    }

    /// \[experimental\] One step: its number, what the agent did (at most 80 characters), what
    /// came back (at most 300). No address and nothing secret. Only the steps a claim cites are
    /// kept.
    pub fn step(mut self, n: u64, action: &str, result: &str) -> Run {
        self.steps.push(json!({ "n": n, "action": action, "result": result }));
        self
    }

    /// \[experimental\] One claim: a `propose_patch` op that describes how things are, with
    /// `evidence_step` (a step's number, or a list of up to three) and optionally `statement`
    /// (one line in your own words), as MCP `learn_run` takes it. At most 20.
    pub fn claim(mut self, op: serde_json::Value) -> Run {
        self.claims.push(op);
        self
    }

    /// \[experimental\] One sentence for the person who reviews it.
    pub fn reason(mut self, reason: &str) -> Run {
        self.reason = Some(reason.to_string());
        self
    }

    /// \[experimental\] What the person said: who the run was for (a name or a role, never an
    /// agent) and the numbers of the claims they said yes to, for those that change what agents
    /// may do.
    pub fn answers(mut self, by: &str, confirmed: impl IntoIterator<Item = usize>) -> Run {
        self.answers = Some((by.to_string(), confirmed.into_iter().collect()));
        self
    }

    /// \[experimental\] The agent's name, shown on the proposal: `"shop-assistant"`, as
    /// [`Note::from_agent`] takes it. The proposal reads `agent via library (shop-assistant)`.
    pub fn from_agent(mut self, name: &str) -> Run {
        self.agent = Some(name.to_string());
        self
    }
}

/// \[experimental\] What [`Space::learn_run`] answered. Ask the person [`Learned::questions`] when
/// there are any; a proposal is waiting when [`Learned::queued`] is set.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Learned {
    /// \[experimental\] A new proposal was queued by this call.
    pub saved: bool,
    /// \[experimental\] The proposal's id: the new one, or the same run already waiting.
    pub queued: Option<String>,
    /// \[experimental\] Where it is: `.lorefile/proposals/<id>.json`, when [`Learned::queued`] is
    /// set (for a space kept in a store, no file: the proposal is in its [`StateStore`]).
    pub path: Option<std::path::PathBuf>,
    /// \[experimental\] The earlier waiting proposal of the same run this one replaced.
    pub replaced: Option<String>,
    /// \[experimental\] What to ask the person, then call again with [`Run::answers`].
    pub questions: Vec<String>,
    /// \[experimental\] Before the answers: what would be saved.
    pub would_save: Vec<LearnedClaim>,
    /// \[experimental\] What was saved.
    pub claims: Vec<LearnedClaim>,
    /// \[experimental\] Claims the space already says.
    pub already_known: Vec<LearnedClaim>,
    /// \[experimental\] Claims not saved, each with why.
    pub refused: Vec<RefusedClaim>,
    /// \[experimental\] The claims that still wait for the person's yes, in words.
    pub ask: Option<String>,
    /// \[experimental\] Notes for the person who reviews it.
    pub notes: Vec<String>,
    /// \[experimental\] What to tell the person, or what to do next.
    pub say: String,
    /// \[experimental\] The whole answer, as MCP `learn_run` gives it.
    pub detail: serde_json::Value,
}

/// \[experimental\] One claim in a [`Learned`] answer.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct LearnedClaim {
    /// \[experimental\] Its place in the claims sent, from 1.
    pub n: usize,
    /// \[experimental\] What it saves, in words.
    pub saves: String,
    /// \[experimental\] The steps it cites.
    pub steps: Vec<u64>,
    /// \[experimental\] It changes what agents may do: the person says yes first.
    pub needs_yes: bool,
    /// \[experimental\] For a claim the space already says: where its wording differs.
    pub note: Option<String>,
}

impl LearnedClaim {
    fn of(c: &Json) -> LearnedClaim {
        let steps = match c.get("step") {
            Some(Json::Array(a)) => a.iter().filter_map(|s| s.as_u64()).collect(),
            Some(s) => s.as_u64().into_iter().collect(),
            None => Vec::new(),
        };
        LearnedClaim { n: c.get("n").and_then(|n| n.as_u64()).unwrap_or(0) as usize, saves: text_of(c, "saves"), steps, needs_yes: c.get("needs").is_some(), note: opt_text(c, "note") }
    }
}

/// \[experimental\] A claim [`Space::learn_run`] did not save.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct RefusedClaim {
    /// \[experimental\] Its place in the claims sent, from 1.
    pub n: usize,
    /// \[experimental\] Why, in the tool's words.
    pub why: String,
}

/// \[experimental\] Who decides on a proposal: a person or a team, by name, never an agent. The
/// name is your app's word: Lorefile records it and can't see who pressed the button. With
/// [`Decider::verified`] the record also says which sign-in of your app verified them.
#[derive(Debug, Clone)]
pub struct Decider {
    name: String,
    app: Option<String>,
    reason: Option<String>,
    /// Who verified the [`Verified`] this decider came from (#73).
    verified_by: Option<String>,
}

impl Decider {
    /// \[experimental\] The person (or team) who decides: `"Sam"`. A name that reads as an agent's
    /// (`"Claude"`) or a stand-in (`"admin"`, `"the user"`) is refused when it is used.
    pub fn person(name: &str) -> Decider {
        Decider { name: name.to_string(), app: None, reason: None, verified_by: None }
    }

    /// \[experimental\] A person your app signed in (#73): [`Verified::name`], recorded with who
    /// verified them, `Sam via library (assistant), verified by acme-sign-in`. The proposal's
    /// record keeps `verified_by`, and the activity line says it. The name follows
    /// [`Decider::person`]'s rule. A plain [`Decider::person`] stays allowed: your app decides
    /// which of its screens sign people in.
    pub fn verified(who: &Verified) -> Decider {
        Decider { name: who.name.clone(), app: None, reason: None, verified_by: Some(who.verified_by.clone()) }
    }

    /// \[experimental\] Your app's name, shown in the record: `Sam via library (assistant)`. At
    /// most 40 letters, digits, spaces and `. - _ +`; another name is left out of the record.
    pub fn app(mut self, name: &str) -> Decider {
        self.app = Some(name.to_string());
        self
    }

    /// \[experimental\] For [`Space::dismiss`]: why, in the person's words.
    pub fn reason(mut self, why: &str) -> Decider {
        self.reason = Some(why.to_string());
        self
    }

    /// The `by` words a decision records (`Sam via library (assistant)`) and the name its log line
    /// says, or the refusal for a name that is not a person's.
    fn by(&self) -> Result<(String, String), Error> {
        let (by, said) = person_by(&self.name, self.app.as_deref(), "a decision names the person who makes it. Nothing was changed.")?;
        match &self.verified_by {
            Some(verified_by) => Ok((format!("{}, verified by {}", by, verified_by), said)),
            None => Ok((by, said)),
        }
    }
}

/// The `by` words a person's decision or edits record (`Sam via library (assistant)`) and the name
/// a log line says, or the refusal for a name that reads as an agent's or a stand-in (`then` ends
/// it: what the name was for, and that nothing happened).
fn person_by(name: &str, app: Option<&str>, then: &str) -> Result<(String, String), Error> {
    let name = name.trim();
    let channel = match app.and_then(|a| crate::mcp::client_name(&json!({ "clientInfo": { "name": a } }))) {
        Some(app) => format!("library ({})", app),
        None => "library".to_string(),
    };
    let by = crate::trust::by_words(Some(name), &channel);
    if crate::trust::who_said(&by) != name || crate::run::person_ok(name).is_err() {
        return Err(Error::Refused { message: format!("\"{}\" reads as an agent's name or a stand-in, and {}", name, then) });
    }
    let said = crate::edit::sentence(&crate::trust::who_said(&by));
    Ok((by, said))
}

/// How many definitions with a note of their own (an entity, an action, a word, a website) the
/// view leaves out: the private ones, for a caller who didn't ask to see them.
fn left_out(ont: &crate::ontology::Ontology, view: &crate::ontology::Ontology) -> usize {
    let shown: std::collections::HashSet<crate::markdown::Id> = crate::markdown::ids(view).into_iter().collect();
    crate::markdown::ids(ont).into_iter().filter(|id| !shown.contains(id)).count()
}

/// \[experimental\] How [`Space::export_markdown`] and [`Space::markdown_notes`] write notes. There is
/// nothing to choose yet: it is a type of its own so that a choice can come in a 0.4.x release
/// without breaking a call. Whether private definitions are written is the space's own switch,
/// [`Space::include_private`], as for every other answer.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct MarkdownOptions {}

impl MarkdownOptions {
    /// \[experimental\] The defaults.
    pub fn new() -> MarkdownOptions {
        MarkdownOptions {}
    }
}

/// \[experimental\] What [`Space::export_markdown`] did. Every path is relative to the notes folder,
/// with `/` between folders (`entities/Order.md`), so what your app logs never says where the
/// folder is.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Exported {
    /// \[experimental\] The notes written: new ones, and ones nobody edited that the space changed.
    pub written: Vec<std::path::PathBuf>,
    /// \[experimental\] How many notes were already as the space has them, and were not written
    /// again.
    pub unchanged: usize,
    /// \[experimental\] The notes the person edited, left as they are: [`Space::import_markdown`]
    /// reads their edits back; deleting one gives a fresh copy at the next export.
    pub kept: Vec<std::path::PathBuf>,
    /// \[experimental\] How many definitions got no note because they are private and this space
    /// answers without [`Space::include_private`]: entities, actions (an action that takes a
    /// private entity too), words and websites. 0 with it.
    pub left_out: usize,
    /// \[experimental\] Notes in the folder written for this space, for nothing this export writes
    /// (removed, renamed, or private now). Never deleted: delete one yourself if it is no longer
    /// wanted.
    pub not_in_export: Vec<std::path::PathBuf>,
    /// \[experimental\] A note that was not written, with why: `"entities/Order.md: a symbolic
    /// link"`.
    pub skipped: Vec<String>,
}

/// \[experimental\] One note, as [`Space::markdown_notes`] gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MarkdownNote {
    /// \[experimental\] Where the export puts it, relative to the notes folder: `entities/Order.md`.
    pub path: std::path::PathBuf,
    /// \[experimental\] The whole file: front matter, a blank line, the body, one newline at the
    /// end.
    pub text: String,
}

/// \[experimental\] Whose edits a notes import is, for [`Space::import_markdown`]: a person, by name,
/// never an agent. The name is your app's word: Lorefile records it and can't see who edited the
/// notes.
#[derive(Debug, Clone)]
pub struct Import {
    by: String,
    app: Option<String>,
    reason: Option<String>,
}

impl Import {
    /// \[experimental\] The person whose notes they are: `"Sam"`. A name that reads as an agent's
    /// (`"Claude"`) or a stand-in (`"admin"`, `"the user"`) is refused when it is used, as
    /// [`Decider::person`]'s is.
    pub fn by(name: &str) -> Import {
        Import { by: name.to_string(), app: None, reason: None }
    }

    /// \[experimental\] Your app's name, shown on the proposal: `Sam via library (assistant)`. At
    /// most 40 letters, digits, spaces and `. - _ +`; another name is left out.
    pub fn app(mut self, name: &str) -> Import {
        self.app = Some(name.to_string());
        self
    }

    /// \[experimental\] The proposal's sentence for whoever reviews it, in place of the one made from
    /// what the notes change (`"Imported from notes (Lore): described Project"`).
    pub fn reason(mut self, why: &str) -> Import {
        self.reason = Some(why.to_string());
        self
    }
}

/// \[experimental\] A proposal waiting for a person, as [`Space::proposals`] lists it: what to
/// show them before they decide.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Waiting {
    /// \[experimental\] The proposal's id: `"p-20261205-101502-1"`.
    pub id: String,
    /// \[experimental\] The headline the page shows. For a proposal held back because it touches a
    /// private definition, only that it is held back.
    pub summary: String,
    /// \[experimental\] The proposer's sentence; empty when the proposal is held back.
    pub reason: String,
    /// \[experimental\] Who proposed it: `"agent via library (shop-assistant)"`, or with the caller
    /// a person bound to the connection, `"agent via MCP (Claude Code) as Assistant"`.
    pub via: String,
    /// \[experimental\] The caller a person bound to the connection that proposed it, which its
    /// checks ran as ([`McpOptions::acts_as`], `lorefile mcp --as`, a named token's `--as`, "Acts
    /// as"); `None` when none was bound, and for a proposal made before 0.4.4.
    pub caller: Option<String>,
    /// \[experimental\] When it was proposed.
    pub created_at: String,
    /// \[experimental\] What an accept would write today, each file before and after; text held
    /// back as [`Space::plan`] holds it back.
    pub files: Vec<PlannedFile>,
    /// \[experimental\] [`Space::accept`] can take it; when false, [`Waiting::blocked`] says why.
    pub acceptable: bool,
    /// \[experimental\] Why it can't be accepted here.
    pub blocked: Option<String>,
    /// \[experimental\] The page's review of it, private parts held back; for a proposal that
    /// touches a private definition, listed without [`Space::include_private`], only who proposed
    /// it and when. Its fields may change in any 0.4.x release.
    pub detail: serde_json::Value,
    /// \[experimental\] For an import or a bundle, the areas it touches, as the page groups its
    /// review ("By area"), in the page's order: most new entities first. `None` for any other
    /// proposal, one held back, or one that can't be made on today's files (stale). For showing
    /// how large it is: [`Space::accept`] takes it whole.
    pub areas: Option<Vec<WaitingArea>>,
    /// \[experimental\] For an import or a bundle, how many definitions it changes, as the page's
    /// review counts them ("Everything"): an entity with three edited descriptions counts once, and
    /// so does a new word. Not the number of edits (an import's [`Queued::changes`] lists those).
    /// `None` as for [`Waiting::areas`].
    pub definitions: Option<usize>,
    /// What the person was shown, as the page's fingerprint of it: the accept is refused when the
    /// space has since changed what the proposal writes. Never serialized: list again.
    #[serde(skip)]
    seen: String,
    /// Listed through [`Space::include_private`]: a proposal that touches a private definition,
    /// listed without it, showed no text, and no accept takes it.
    #[serde(skip)]
    shown_private: bool,
}

/// \[experimental\] One area an import or a bundle touches, as the page groups its review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct WaitingArea {
    /// \[experimental\] The area's name, as the space's entities name it: `"Delivery"`, or a
    /// sub-area as `"Baggage / Screening"`; `"Other"` for entities in no area.
    pub name: String,
    /// \[experimental\] How many of the definitions it changes ([`Waiting::definitions`]) fall in
    /// this area. A definition in more than one area (a top area and one of its sub-areas) counts
    /// in each, so the areas can add up to more than [`Waiting::definitions`]: show them side by
    /// side, never summed.
    pub definitions: usize,
}

/// \[experimental\] What [`Space::accept`] did.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Accepted {
    /// \[experimental\] The proposal's id.
    pub id: String,
    /// \[experimental\] The change in words: `"Accepted: the word standup"`.
    pub summary: String,
    /// \[experimental\] The files written.
    pub files: Vec<String>,
    /// \[experimental\] The commit, when the space's folder is its own git repository and git
    /// made it.
    pub commit: Option<String>,
    /// \[experimental\] Why git did not commit an accept it was asked to commit (a `pre-commit`
    /// hook said no, signing failed): the YAML is written and staged, `commit` is `None`, and
    /// nothing else undoes it. `None` when the commit was made, or none was due.
    pub commit_error: Option<String>,
    /// \[experimental\] Who accepted, as recorded: `"Sam via library"`.
    pub by: String,
    /// \[experimental\] Anything else worth saying: a merged branch that could not be removed.
    pub notes: Vec<String>,
    /// \[experimental\] Whether the change was written. False only when the space's policy
    /// (preview `origin-policy@1`) wants more than one person to accept it and this was not the
    /// last of them: the accept is recorded, nothing is written, and the proposal still waits.
    pub written: bool,
    /// \[experimental\] How many different people have accepted it, of how many the space's policy
    /// asks for (its `approvers:`); `None` when one is enough.
    pub approvers: Option<Approvers>,
}

/// \[experimental\] How many people have accepted a proposal, of how many the space's policy asks
/// for (`approvers:`, preview `origin-policy@1`): `1 of 2`. Not an action's [`Approval`], which
/// says who approves the action itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Approvers {
    /// \[experimental\] Different people who have accepted it, this one included.
    pub have: usize,
    /// \[experimental\] How many the policy asks for.
    pub need: usize,
}

/// `approvals` in a decision's answer, read: `{ have, need }`.
fn approvers_of(j: &serde_json::Value) -> Option<Approvers> {
    let a = j.get("approvals")?;
    Some(Approvers { have: a.get("have")?.as_u64()? as usize, need: a.get("need")?.as_u64()? as usize })
}

/// Whether a diagnostic is an error or a warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// An E code: the space is not valid.
    Error,
    /// A W code.
    Warning,
}

/// One E or W code, as `lorefile validate --json` gives it.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Diagnostic {
    /// Error or warning.
    pub level: Level,
    /// `"E019"`, `"W118"`.
    pub code: String,
    /// What it says.
    pub message: String,
    /// The file it is in.
    pub file: String,
    /// The one item it is about, when it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    /// For a "said twice" warning (W115 to W117): the two sides, as `trust.yaml`'s `distinct:`
    /// names them (`metric:revenue`, `term:client=Customer`), so a person can say they differ on
    /// purpose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair: Option<[String; 2]>,
}

/// An item of the space a diagnostic is about.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Subject {
    /// `entity`, `link`, `metric`, `function`, `guardrail`, `action`, `source` or `term`.
    pub kind: String,
    /// Its name.
    pub name: String,
}

/// Every E and W code of a space.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    diagnostics: Vec<Diagnostic>,
}

impl Report {
    /// No errors (warnings may be there).
    pub fn ok(&self) -> bool {
        !self.diagnostics.iter().any(|d| d.level == Level::Error)
    }

    /// Every diagnostic, in `lorefile validate`'s order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// The errors.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.level == Level::Error)
    }

    /// The warnings.
    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.level == Level::Warning)
    }
}

/// What went wrong. Each case carries the sentence the CLI and MCP say.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No space at this folder: it holds no `ontology.yaml`.
    NotFound {
        /// The folder asked for.
        dir: std::path::PathBuf,
    },
    /// A file could not be read or written.
    Io {
        /// What went wrong.
        message: String,
    },
    /// The space (or a base it uses) needs a newer Lorefile: E019's one sentence. A library user
    /// upgrades the `lorefile` dependency.
    NewerFormat {
        /// E019's sentence.
        message: String,
    },
    /// The ask was wrong or not allowed: an unknown action, entity or area; an op that doesn't
    /// plan; a private name asked without [`Space::include_private`]; a change to a space in an
    /// older format (W157).
    Refused {
        /// The sentence the CLI and MCP say.
        message: String,
    },
    /// The change would leave the space with errors, so nothing was queued.
    Invalid {
        /// What the change adds or leaves.
        diagnostics: Vec<Diagnostic>,
    },
    /// \[experimental\] A [`Store`] moved since the change was compiled on it, so nothing was
    /// written ([`Store::commit`], compare and swap), or a proposal's id is taken
    /// ([`StateStore::put_proposal`]). A store returns it; Lorefile turns it into a refusal in the
    /// page's words.
    Conflict {
        /// What moved, in the store's words.
        message: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound { dir } => write!(f, "no space at {}: it holds no ontology.yaml", dir.display()),
            Error::Io { message } | Error::NewerFormat { message } | Error::Refused { message } | Error::Conflict { message } => f.write_str(message),
            Error::Invalid { diagnostics } => {
                let errors: Vec<String> = diagnostics.iter().filter(|d| d.level == Level::Error).map(|d| format!("{}: {}", d.code, d.message)).collect();
                write!(f, "the change leaves {} error(s), so nothing was queued: {}", errors.len(), errors.join("; "))
            }
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// `"E019"` for [`Error::NewerFormat`], the first error's code for [`Error::Invalid`];
    /// otherwise none.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::NewerFormat { .. } => Some("E019"),
            Error::Invalid { diagnostics } => diagnostics.iter().find(|d| d.level == Level::Error).map(|d| d.code.as_str()),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The server inside an app (#38, experimental): `Server` needs the `serve` feature; `McpSession`
// needs none.
// ---------------------------------------------------------------------------------------------

/// \[experimental\] Share's Push and Pull from your app (#54): needs the `git-builtin` feature.
///
/// They move the branch the space's folder has checked out to and from the address Share names
/// ([`Space::share_address`]), as the page's Push and Pull do: Push sends it and makes it the
/// upstream, Pull brings in what the shared copy has, fast-forward only, never over a file changed
/// here or one the history ignores. With no token, the git program on this computer does it with
/// the person's own sign-in when there is one (an ssh key, a password helper); with a token, or no
/// git program, the built-in does it over https or to a folder, starting no program and running no
/// hook. A token is used for that one call: held in memory, written nowhere, never printed.
/// Lorefile keeps no credential of another system. After a Pull that brought changes in, load the
/// space again ([`Space::is_stale`] says so).
#[cfg(feature = "git-builtin")]
impl Space {
    /// \[experimental\] Push the space's history; answers what it did, in words (`"Pushed to
    /// github.com/sam/lore"`). Refused in words with no history, no address, a sign-in the address
    /// didn't accept, or a shared copy that has changes this one doesn't; and, as the page's Push is
    /// (#60), when it would send a `private: true` definition or a file under a space's `private/`:
    /// the words name each one and its fix. It asks the address what it has first, the same way it
    /// then pushes, and sends nothing it could not check. The page's Push anyway, where a person
    /// names themself, is the one way past that.
    ///
    /// Only a space whose history is its own repository is pushed, as [`Space::accept`] commits
    /// there: a space kept among an app's files is refused, so the app's own repository is never
    /// pushed from here.
    pub fn push(&self, options: &PushOptions) -> Result<String, Error> {
        let dir = &self.loaded.dir;
        self.not_in_a_store("pushed")?;
        self.may_write()?;
        crate::edit::own_repo(dir, dir).map_err(|message| Error::Refused { message })?;
        // in this space's event scope, as Pull is: anything a Push emitted would reach `on_event`
        self.scoped(|| {
            let said = crate::edit::git_push_with(dir, crate::edit::NetAsk { token: options.token.as_deref(), anyway: None }).map_err(|e| Error::Refused { message: e.words })?;
            // the space's activity line, as the page's Push writes one (#54, the second review's item 5)
            // event: none — a push changes no file (as the page's Push)
            crate::proposals::log(dir, SHARE_VIA, &said, "");
            Ok(said)
        })
    }

    /// \[experimental\] Pull, fast-forward only; answers what it did, in words (`"Pulled 2 changes
    /// from github.com/sam/lore"`). The space's history must be its own repository: a space kept
    /// among an app's files is refused, so the app's own files are never pulled over.
    pub fn pull(&self, options: &PullOptions) -> Result<String, Error> {
        let dir = &self.loaded.dir;
        self.not_in_a_store("pulled")?;
        self.may_write()?;
        // in this space's event scope, so its `on_event` hears the Pull as the page's hooks do
        self.scoped(|| {
            let said = crate::edit::git_pull_with(dir, dir, crate::edit::NetAsk { token: options.token.as_deref(), anyway: None }).map_err(|message| Error::Refused { message })?;
            crate::proposals::log(dir, SHARE_VIA, &said, "");
            // a Pull brings in what another copy changed: its `space_changed`, as the page's Pull emits
            if !said.starts_with("Already") {
                crate::events::emit(dir, crate::events::saved(SHARE_VIA, &[], &said, None, &[]));
            }
            Ok(said)
        })
    }

    /// \[experimental\] Sync (#66): Pull and Push in one, for two copies of the space (a laptop and
    /// a small server, say) that may both have changed. When one is simply ahead it does what Pull or
    /// Push does. When both changed, the proposals a person accepted here are made again on top of
    /// the other copy's changes, each through the save gate (compiled on today's files, refused on an
    /// error) with its original author, date and reason, and the result is pushed, fast-forward; any
    /// other change here (a page save, a text editor's edit) is merged in as it was. Where both copies
    /// changed the same item (an entity's own settings, a field, a link, a word, a rule, a metric, a
    /// source, an action, a decided fact) nothing is written: [`Synced::conflicts`] names each one,
    /// and the next call says which side to keep ([`SyncOptions::keep`]).
    ///
    /// The other copy's files are written into the folder as its history holds them, with no
    /// compile, because that copy's own save gate passed them; the state before is kept for 30 days
    /// under `refs/lorefile/sync-backup/`. Any refusal part way puts the folder and the branch
    /// back as they were. A person's open draft that began on a change made again here is moved along
    /// with only its own edits; one whose edits clash stops the sync, which then changed nothing and
    /// names the draft. Private definitions are named in the answer only after
    /// [`Space::include_private`]. It never force-pushes, and adds nothing from `.lorefile/` (the
    /// proposals' records) to what it sends. Nothing the other copy has is written into `.lorefile/` or
    /// `.git/`, as a link or as a submodule: refused before any file changes, as [`Space::pull`] refuses
    /// it. Refused in words, too, with no history, no address, files not in history yet, or a push
    /// the address refuses (then this copy is lined up and only the push waits). After a sync that
    /// wrote files ([`Synced::written`]), load the space again.
    ///
    /// A space kept in a store ([`Space::open`]) has no git history, so it is refused in a sentence too.
    pub fn sync(&self, options: &SyncOptions) -> Result<Synced, Error> {
        let dir = &self.loaded.dir;
        self.not_in_a_store("synced")?;
        if !options.status {
            self.may_write()?;
        }
        crate::edit::own_repo(dir, dir).map_err(|message| Error::Refused { message })?;
        self.scoped(|| {
            let keep: Vec<(String, crate::sync::Keep)> = options.keep.iter().map(|(i, k, _)| (i.clone(), k.inner())).collect();
            let seen = options.keep.first().map(|(_, _, s)| s.as_str()).filter(|s| options.keep.iter().all(|(_, _, t)| t == s));
            let done = crate::sync::run(dir, dir, &crate::sync::Ask { token: options.token.as_deref(), status: options.status, keep: &keep, seen, include_private: self.private }).map_err(|message| Error::Refused { message })?;
            if !done.line.is_empty() {
                // event: a sync that wrote files emits its `space_changed` below; one that only pushed changes no file
                crate::proposals::log(dir, SHARE_VIA, &done.line, "");
                if done.written {
                    crate::events::emit(dir, crate::events::saved(SHARE_VIA, &[], &done.line, None, &[]));
                }
            }
            Ok(synced(done))
        })
    }

    /// \[experimental\] The address a Push with no token sends to, when the space's history is its
    /// own repository and has one: with a git program on the computer, after the folder's and the
    /// computer's git settings (`insteadOf`, `pushInsteadOf`, `pushurl`) have had their say, since
    /// that program pushes (asked with the 5 s read limit; the address as written when it doesn't
    /// answer); with none, the address as [`Space::set_share_address`] wrote it. Always with no user
    /// name or password: `https://sam:PAT@host/x.git` reads `https://host/x.git`.
    pub fn share_address(&self) -> Option<String> {
        let dir = &self.loaded.dir;
        self.not_in_a_store("shared").ok()?;
        crate::edit::own_repo(dir, dir).ok()?;
        crate::edit::share_address(dir)
    }

    /// \[experimental\] Point Share at `address`: any address git takes (`https://github.com/sam/lore.git`,
    /// a folder holding a bare repository). Nothing is sent and nothing but the address is kept.
    /// Refused for a space kept among an app's files: the app's own repository keeps its address.
    pub fn set_share_address(&self, address: &str) -> Result<String, Error> {
        let dir = &self.loaded.dir;
        self.not_in_a_store("shared")?;
        self.may_write()?;
        crate::edit::git_set_remote(dir, dir, address).map_err(|message| Error::Refused { message })
    }
}

#[cfg(feature = "git-builtin")]
impl Space {
    /// Share is a folder's git history: a space kept in a store (#72) has none, and says so.
    fn not_in_a_store(&self, done: &str) -> Result<(), Error> {
        match &self.loaded.store {
            Some(_) => Err(Error::Refused { message: format!("This space is kept in a store, which has no git history to be {}: Push, Pull and the Share address are a folder's. Nothing was sent.", done) }),
            None => Ok(()),
        }
    }
}

/// Who the activity log says pushed or pulled from an app (#54): the app gives no person's name.
#[cfg(feature = "git-builtin")]
const SHARE_VIA: &str = "person via library";

/// \[experimental\] What one [`Space::push`] is told: needs the `git-builtin` feature.
#[cfg(feature = "git-builtin")]
#[derive(Clone, Default)]
pub struct PushOptions {
    token: Option<String>,
}

/// It never prints the token.
#[cfg(feature = "git-builtin")]
impl std::fmt::Debug for PushOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushOptions").field("token", &self.token.as_ref().map(|_| "(given)")).finish()
    }
}

#[cfg(feature = "git-builtin")]
impl PushOptions {
    /// \[experimental\] No token: the person's own git sign-in, when this computer has git.
    pub fn new() -> PushOptions {
        PushOptions::default()
    }

    /// \[experimental\] A token for an https address (a personal access token that may write to
    /// the repository), for this push only.
    pub fn token(mut self, token: &str) -> PushOptions {
        self.token = Some(token.to_string());
        self
    }
}

/// \[experimental\] What one [`Space::pull`] is told: needs the `git-builtin` feature.
#[cfg(feature = "git-builtin")]
#[derive(Clone, Default)]
pub struct PullOptions {
    token: Option<String>,
}

/// It never prints the token.
#[cfg(feature = "git-builtin")]
impl std::fmt::Debug for PullOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PullOptions").field("token", &self.token.as_ref().map(|_| "(given)")).finish()
    }
}

#[cfg(feature = "git-builtin")]
impl PullOptions {
    /// \[experimental\] No token: the person's own git sign-in, when this computer has git.
    pub fn new() -> PullOptions {
        PullOptions::default()
    }

    /// \[experimental\] A token for an https address, for this pull only.
    pub fn token(mut self, token: &str) -> PullOptions {
        self.token = Some(token.to_string());
        self
    }
}

/// \[experimental\] What one [`Space::sync`] is told: needs the `git-builtin` feature.
#[cfg(feature = "git-builtin")]
#[derive(Clone, Default)]
pub struct SyncOptions {
    token: Option<String>,
    status: bool,
    /// Each answer with what its conflict was read from.
    keep: Vec<(String, SyncKeep, String)>,
}

/// It never prints the token.
#[cfg(feature = "git-builtin")]
impl std::fmt::Debug for SyncOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncOptions").field("token", &self.token.as_ref().map(|_| "(given)")).field("status", &self.status).field("keep", &self.keep).finish()
    }
}

#[cfg(feature = "git-builtin")]
impl SyncOptions {
    /// \[experimental\] No token, no answers: the person's own git sign-in, when this computer has git.
    pub fn new() -> SyncOptions {
        SyncOptions::default()
    }

    /// \[experimental\] A token for an https address, for this sync only.
    pub fn token(mut self, token: &str) -> SyncOptions {
        self.token = Some(token.to_string());
        self
    }

    /// \[experimental\] Only say what a sync would do: fetch, count, and name each conflict.
    /// Nothing else is written.
    pub fn status(mut self) -> SyncOptions {
        self.status = true;
        self
    }

    /// \[experimental\] The side a person keeps of a conflict they were shown. Call once per conflict of
    /// one [`Synced`]. It counts for that conflict as it was: when either copy changed since, nothing is
    /// written, and [`Synced::conflicts`] says how it stands now.
    pub fn keep(mut self, conflict: &SyncConflict, side: SyncKeep) -> SyncOptions {
        self.keep.push((conflict.item.clone(), side, conflict.seen.clone()));
        self
    }
}

/// \[experimental\] Which side a person keeps for an item both copies changed ([`SyncOptions::keep`]).
#[cfg(feature = "git-builtin")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SyncKeep {
    /// \[experimental\] This copy's change wins; the other copy's stays in history.
    Ours,
    /// \[experimental\] The other copy's change stays; this copy's change to that item is left out.
    Theirs,
    /// \[experimental\] A decided fact only ([`SyncConflict::can_keep_both`]): both decisions stay,
    /// each with `status: conflict`, for a person to settle.
    Both,
}

#[cfg(feature = "git-builtin")]
impl SyncKeep {
    fn inner(self) -> crate::sync::Keep {
        match self {
            SyncKeep::Ours => crate::sync::Keep::Ours,
            SyncKeep::Theirs => crate::sync::Keep::Theirs,
            SyncKeep::Both => crate::sync::Keep::Both,
        }
    }
}

/// \[experimental\] One side of a [`SyncConflict`].
#[cfg(feature = "git-builtin")]
#[derive(Debug, Clone, Serialize, PartialEq)]
#[non_exhaustive]
pub struct SyncSide {
    /// \[experimental\] The change, as its commit says it.
    pub change: String,
    /// \[experimental\] Who made or accepted it: `"Sam (accepted)"`.
    pub by: String,
    /// \[experimental\] When: `"2026-12-09 14:03"`.
    pub at: String,
    /// \[experimental\] What the item says after it: `"description: A bill sent after each milestone."`.
    pub says: String,
}

/// \[experimental\] An item both copies changed: nothing was written; the next [`Space::sync`]
/// says which side to keep.
#[cfg(feature = "git-builtin")]
#[derive(Debug, Clone, Serialize, PartialEq)]
#[non_exhaustive]
pub struct SyncConflict {
    /// \[experimental\] The item: `"entity Invoice"`, `"field Invoice.rate"`,
    /// `"decided entity Invoice D-3"`, `"file README.md"`, or `"change 9d49c6a370"` for a change of this
    /// copy's that can't be made again on what the other copy has.
    pub item: String,
    /// \[experimental\] This copy's change.
    pub ours: SyncSide,
    /// \[experimental\] The other copy's.
    pub theirs: SyncSide,
    /// \[experimental\] Whether [`SyncKeep::Both`] is offered: a decided fact with an id.
    pub can_keep_both: bool,
    /// \[experimental\] Whether [`SyncKeep::Ours`] is offered: not for a change that can't be made again.
    pub can_keep_ours: bool,
    /// \[experimental\] What else an answer does, in words, to show beside it: keeping the other copy's
    /// side of a change with no steps to replay leaves all of it out. Empty when there is nothing to add.
    pub note: String,
    /// What it was read from, for [`SyncOptions::keep`].
    #[serde(skip)]
    seen: String,
}

/// \[experimental\] What [`Space::sync`] did, or with [`SyncOptions::status`], would do.
#[cfg(feature = "git-builtin")]
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct Synced {
    /// \[experimental\] In words: `"Got 1 change from github.com/sam/lore (…). Replayed 2 of yours on top (…). Pushed: the history is one line again."`.
    pub summary: String,
    /// \[experimental\] How many of this copy's changes the other copy didn't have.
    pub to_send: usize,
    /// \[experimental\] How many of the other copy's changes this one didn't have.
    pub to_get: usize,
    /// \[experimental\] The other copy's changes brought in, by their subjects.
    pub got: Vec<String>,
    /// \[experimental\] This copy's accepted proposals made again on top.
    pub replayed: Vec<String>,
    /// \[experimental\] This copy's other changes, merged in as they were.
    pub carried: Vec<String>,
    /// \[experimental\] This copy's accepted proposals the other copy already had in full.
    pub already_there: Vec<String>,
    /// \[experimental\] This copy's changes left out because a person kept the other side.
    pub left_out: Vec<String>,
    /// \[experimental\] The open drafts moved along onto the new history (`"drafts/sam"`), each with
    /// its own edits only.
    pub drafts: Vec<String>,
    /// \[experimental\] Items both changed, waiting for a person: nothing was written.
    pub conflicts: Vec<SyncConflict>,
    /// \[experimental\] Whether the folder's files changed (load the space again).
    pub written: bool,
    /// \[experimental\] Whether the history was pushed.
    pub pushed: bool,
    /// \[experimental\] Where the state before this sync is kept, when it moved the branch.
    pub backup: Option<String>,
}

/// What the sync answered, as the library says it.
#[cfg(feature = "git-builtin")]
fn synced(d: crate::sync::Done) -> Synced {
    let seen = d.seen.unwrap_or_default();
    let side = |s: crate::sync::Side| SyncSide { change: s.change, by: s.by, at: s.at, says: s.says };
    Synced {
        summary: d.said,
        to_send: d.to_send,
        to_get: d.to_get,
        got: d.got,
        replayed: d.replayed,
        carried: d.carried,
        already_there: d.already_there,
        left_out: d.left_out,
        drafts: d.drafts,
        conflicts: d.conflicts.into_iter().map(|c| SyncConflict { item: c.item, ours: side(c.ours), theirs: side(c.theirs), can_keep_both: c.both, can_keep_ours: c.can_keep_ours, note: c.note, seen: seen.clone() }).collect(),
        written: d.written,
        pushed: d.pushed,
        backup: d.backup,
    }
}

/// \[experimental\] Which tools an MCP caller is offered (#55): every one (the default), the
/// stable ones, the five `core` ones with short descriptions for a small local model, or the ones
/// named. A set changes what a caller is offered and may call, never what a tool does or answers;
/// a tool left out is refused by name when called. Needs no feature.
///
/// It takes and serializes to the words `lorefile mcp --tools` takes, so an app's settings can keep
/// one string: `"all"`, `"stable"`, `"core"`, or tool names with commas between them
/// (`"summary,validate"`).
///
/// ```
/// use lorefile::ToolSet;
/// assert_eq!(ToolSet::parse("core")?, ToolSet::Core);
/// assert_eq!(ToolSet::Core.names(), ["summary", "where_is", "constraints_for", "validate", "propose_patch"]);
/// assert_eq!(ToolSet::parse("summary, validate")?.names(), ["summary", "validate"]);
/// assert_eq!(serde_json::to_string(&ToolSet::parse("summary,validate")?).unwrap(), "\"summary,validate\"");
/// # Ok::<(), lorefile::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(into = "String")]
#[non_exhaustive]
pub enum ToolSet {
    /// Every tool, as 0.4.1 offers them (the default).
    #[default]
    All,
    /// The stable tools (`stability/mcp.txt`).
    Stable,
    /// The five core tools, `summary`, `where_is`, `constraints_for`, `validate` and
    /// `propose_patch`, with short descriptions; with the built-in examples left out of `space`.
    Core,
    /// These tools by name, in this order.
    Only(Vec<String>),
}

impl ToolSet {
    /// \[experimental\] The same words `lorefile mcp --tools` takes: `all`, `stable`, `core`, or
    /// tool names with commas between them (spaces around a name are dropped, a name given twice
    /// counts once).
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] with `--tools`'s sentence, which names the tools and the sets: for an
    /// empty set, a name that is no tool, and `all`, `stable` or `core` inside a list.
    pub fn parse(text: &str) -> Result<ToolSet, Error> {
        Ok(ToolSet::from_internal(crate::mcp::ToolSet::parse(text).map_err(tools_refusal)?))
    }

    /// \[experimental\] The names this set may offer, in `tools/list`'s order (a list keeps its own
    /// order). `spaces` is offered only where several spaces are served, and a caller that may
    /// only read is offered no propose tool.
    pub fn names(&self) -> Vec<String> {
        match self.internal() {
            Ok(set) => set.names(),
            Err(_) => Vec::new(),
        }
    }

    /// The program's own set, or why it is not one (a list naming no tool, or one that isn't).
    fn internal(&self) -> Result<crate::mcp::ToolSet, Error> {
        match self {
            ToolSet::All => Ok(crate::mcp::ToolSet::All),
            ToolSet::Stable => Ok(crate::mcp::ToolSet::Stable),
            ToolSet::Core => Ok(crate::mcp::ToolSet::Core),
            // a list made by hand is read as `--tools` reads it, so it holds tools only
            ToolSet::Only(names) => crate::mcp::ToolSet::parse(&names.join(",")).map_err(tools_refusal),
        }
    }

    fn from_internal(set: crate::mcp::ToolSet) -> ToolSet {
        match set {
            crate::mcp::ToolSet::All => ToolSet::All,
            crate::mcp::ToolSet::Stable => ToolSet::Stable,
            crate::mcp::ToolSet::Core => ToolSet::Core,
            crate::mcp::ToolSet::Only(names) => ToolSet::Only(names),
        }
    }
}

/// As `--tools` writes it: `core`, or `summary,validate`.
impl From<ToolSet> for String {
    fn from(set: ToolSet) -> String {
        match set {
            ToolSet::All => "all".into(),
            ToolSet::Stable => "stable".into(),
            ToolSet::Core => "core".into(),
            ToolSet::Only(names) => names.join(","),
        }
    }
}

/// A caller's name a person binds (`McpOptions::acts_as`, `TokenSpec::acts_as`), checked as `--as`
/// checks it, refused in its words about `acts_as`.
fn bound_caller(name: &str) -> Result<String, Error> {
    match crate::approvals::acts_as_flag(name) {
        Ok(Some(n)) => Ok(n),
        Ok(None) => Err(Error::Refused { message: "acts_as needs a name, like support-agent".into() }),
        Err(message) => Err(Error::Refused { message: message.replace("--as", "acts_as") }),
    }
}

/// `--tools`'s refusal for a library: the same sentence, about `tools` rather than the flag.
fn tools_refusal(message: String) -> Error {
    Error::Refused { message: message.replacen("--tools", "tools", 1) }
}

/// \[experimental\] How [`Server::start`] runs the server: needs the `serve` feature.
///
/// The defaults: `127.0.0.1`, a port the system picks, edits off (the page shows and can't
/// accept), OAuth off, every tool offered, and the tokens kept in `.lorefile/auth.toml` (made on
/// the first start).
#[cfg(feature = "serve")]
#[derive(Clone, Default)]
pub struct ServeOptions {
    host: Option<String>,
    port: u16,
    allow_edit: bool,
    oauth: bool,
    public_url: Option<String>,
    redirects: Vec<String>,
    login_token: Option<String>,
    agent_token: Option<String>,
    tools: ToolSet,
    identify: Option<HostHook>,
    events: Option<crate::events::Sink>,
    events_private: bool,
    bucket: Option<String>,
    require_review: bool,
    /// My branch off ([`ServeOptions::person_branches`] `false`).
    suggestions_wait: bool,
    // lane A: page
    /// The page's menu links (#112), as given: (group, label, address, icon), checked by [`Server::start`].
    menu: Vec<(String, String, String, Option<String>)>,
    /// The page's own items replaced (label, address) or hidden (#137), as given, checked by
    /// [`Server::start`].
    items: Vec<(String, Option<(String, String)>)>,
    // lane B: rule functions
    functions: crate::rules::AppFunctions,
    // lane C: bucket
    bucket_pass: Option<crate::bucket::Pass>,
    // lane E: mcp (#116): both on by default, so they are kept as "off"
    no_mcp_sessions: bool,
    no_mcp_streams: bool,
    max_upload_mb: Option<u32>,
    // lane D: host
    /// What AIs read off ([`ServeOptions::usage`] `false`, 0.4.23): on by default, so kept as "off".
    no_usage: bool,
    /// The memory people's own views may take together ([`ServeOptions::view_memory_mb`], 0.4.24).
    view_memory_mb: Option<u32>,
    #[cfg(feature = "team-tools")]
    team_tools: Option<TeamTools>,
}

#[cfg(feature = "bucket")]
impl ServeOptions {
    /// \[experimental\] Keep the space in a Google Cloud Storage bucket, as `lorefile serve --bucket`
    /// (#110): `gs://restaurant/hr`. The folder given to [`Server::start`], which is made when it isn't
    /// there, is then a working copy of one space: an empty bucket is filled from it, an empty folder from
    /// the bucket, and an answer that says something was saved leaves only once the bucket has it.
    /// `private/`, the waiting proposals, the activity log and the hashes of the tokens are kept there too.
    ///
    /// This is the one place the library reads a credential, and the one option that reads the
    /// environment: the key file `GOOGLE_APPLICATION_CREDENTIALS` names, or a Google Cloud server's own
    /// account, signs in to this bucket and is used for nothing else (STABILITY.md, rule 11). While the
    /// server runs, change the space through it alone: what another call writes into the folder can be
    /// lost when a save is put back. Needs the `bucket` feature.
    pub fn bucket(mut self, address: &str) -> ServeOptions {
        self.bucket = Some(address.to_string());
        self
    }

    /// \[experimental\] Sign in to the bucket with a pass your app lends, and no key anywhere (#115): a
    /// function that returns a short-lived Google access token and the time it ends, such as one your app
    /// gets from Google with workload identity federation on a serverless host. Lorefile calls it when it
    /// has no pass or its pass ends within a minute, and at no other time, on the thread of the request
    /// that needs it, so keep it quick. The pass is kept in memory only, sent to Cloud Storage only, and
    /// never written, logged or shown: your app lends a short-lived pass, and Lorefile keeps no credential
    /// (STABILITY.md, rule 11). With it, no key file is read and no Google server is asked for its account.
    ///
    /// An `Err` is your app's sentence: a save is refused with it, and people can go on reading, as when
    /// the bucket can't be reached. Without `bucket_pass`, the key file and a Google Cloud server's own
    /// account sign in as before. Needs the `bucket` feature.
    pub fn bucket_pass(mut self, pass: impl Fn() -> Result<(String, std::time::SystemTime), String> + Send + Sync + 'static) -> ServeOptions {
        self.bucket_pass = Some(Arc::new(pass));
        self
    }
}

/// Your app's sign-in, as [`ServeOptions::identify`] keeps it.
#[cfg(feature = "serve")]
type HostHook = Arc<dyn Fn(&HostRequest) -> Option<HostCaller> + Send + Sync>;

/// It never prints a token.
#[cfg(feature = "serve")]
impl std::fmt::Debug for ServeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let given = |t: &Option<String>| if t.is_some() { "given" } else { "from .lorefile/auth.toml" };
        f.debug_struct("ServeOptions")
            .field("host", &self.host.as_deref().unwrap_or("127.0.0.1"))
            .field("port", &self.port)
            .field("allow_edit", &self.allow_edit)
            .field("oauth", &self.oauth)
            .field("public_url", &self.public_url)
            .field("redirects", &self.redirects)
            .field("login_token", &given(&self.login_token))
            .field("agent_token", &given(&self.agent_token))
            .field("tools", &String::from(self.tools.clone()))
            .field("identify", &if self.identify.is_some() { "your app's sign-in" } else { "none" })
            .field("on_event", &self.events.is_some())
            .field("events_private", &self.events_private)
            .field("bucket", &self.bucket)
            .field("require_review", &self.require_review)
            .field("person_branches", &!self.suggestions_wait)
            // lane A: page
            .field("menu", &self.menu)
            .field("items", &self.items)
            // lane B: rule functions
            .field("functions", &self.functions.keys().collect::<Vec<_>>())
            // lane C: bucket
            .field("bucket_pass", &if self.bucket_pass.is_some() { "your app's pass" } else { "none" })
            // lane E: mcp
            .field("mcp_sessions", &!self.no_mcp_sessions)
            .field("mcp_streams", &!self.no_mcp_streams)
            .field("max_upload_mb", &self.max_upload_mb)
            // lane D: host
            .field("usage", &!self.no_usage)
            .field("view_memory_mb", &self.view_memory_mb)
            .field("team_tools", &self.team_tools_said())
            .finish()
    }
}

#[cfg(feature = "team-tools")]
impl ServeOptions {
    /// \[experimental\] A team's other tools through this server, as `lorefile serve --team-tools` has them
    /// (specs/2027-01-01-team-tools-open-source.md): its owner adds other MCPs, each with one key, and people's
    /// AI apps and app keys read with them, each only with the tools the owner gave them. Off without it:
    /// then Lorefile holds no such key and calls nobody. [`TeamTools`] says which addresses inside your
    /// network an entry may have, and which of the four places (the lists, the lock, the log and the limits)
    /// are your app's own. The server's owner does all of it on the page, under Tools, with
    /// [`ServeOptions::allow_edit`] or without.
    ///
    /// Without a lock of your app's, `LOREFILE_LOCK_KEY` or `LOREFILE_LOCK_KEY_FILE` is read from the
    /// environment, and the keys given there (`LOREFILE_MCP_…`) when an entry names one. In a [`Host`], or
    /// with [`TeamTools::lists`] of your app's, no entry names one: a workspace's owner isn't who runs the
    /// server, so they type the key. In a [`Host`] 4 calls to other servers run at once for one
    /// workspace and 12 over all of them. Needs the `team-tools` feature.
    pub fn team_tools(mut self, tools: TeamTools) -> ServeOptions {
        self.team_tools = Some(tools);
        self
    }
}

#[cfg(feature = "serve")]
impl ServeOptions {
    /// Which of the places for a team's other tools are the app's, for `Debug`.
    fn team_tools_said(&self) -> String {
        #[cfg(feature = "team-tools")]
        if let Some(t) = &self.team_tools {
            return format!("{:?}", t);
        }
        "off".into()
    }
}

// lane B: rule functions
#[cfg(feature = "serve")]
impl ServeOptions {
    /// \[experimental\] `f` as the function a guardrail reads by `name` (#114), in every check the
    /// server answers: its page, its MCP (`/mcp`) and a space's validate. A rule calls it as
    /// `app("fraud_score", order.order_id)`; `f` gets the values after the name as JSON and gives
    /// back one value. Given again under one name, the later `f` is used. [`Space::function`] is
    /// the same for the library's own checks.
    ///
    /// The function only computes a value from what it is given: it is your app's own code, in
    /// your app's process. Lorefile hands it no file, no credential and no way to write, and runs
    /// no action for it (STABILITY.md, rule 11). It runs on a thread of its own, called by
    /// requests at the same time.
    ///
    /// A guardrail whose function says `Err`, panics, or takes longer than 2 seconds answers
    /// unknown, with a sentence that names the function, and never passes. So does one that calls
    /// a function the server wasn't given, and `validate` warns about it (W170).
    pub fn function(mut self, name: &str, f: impl Fn(&[serde_json::Value]) -> Result<serde_json::Value, String> + Send + Sync + 'static) -> ServeOptions {
        let mut functions = (*self.functions).clone();
        functions.insert(name.to_string(), Arc::new(f));
        self.functions = Arc::new(functions);
        self
    }
}

#[cfg(feature = "serve")]
impl ServeOptions {
    /// \[experimental\] The defaults: needs the `serve` feature.
    pub fn new() -> ServeOptions {
        ServeOptions::default()
    }

    /// \[experimental\] The address to listen on (default `127.0.0.1`). Keep it on this machine
    /// unless a proxy in front adds HTTPS. On any other address the login token must be at least
    /// 16 characters, or [`Server::start`] refuses it.
    pub fn host(mut self, host: &str) -> ServeOptions {
        self.host = Some(host.to_string());
        self
    }

    /// \[experimental\] The port (default 0: the system picks a free one; [`Server::addr`] says it).
    pub fn port(mut self, port: u16) -> ServeOptions {
        self.port = port;
        self
    }

    /// \[experimental\] Let the page accept and edit, and a clean change be written, as `lorefile serve
    /// --allow-edit` (default off). A space with a history of its own gets one commit per change.
    pub fn allow_edit(mut self, allow: bool) -> ServeOptions {
        self.allow_edit = allow;
        self
    }

    /// \[experimental\] No definition reaches `main` without the Accept of a person other than the one
    /// who wrote it, as `lorefile serve --require-review` (#108, default off): Publish is refused, and
    /// what an AI app suggests always waits. Undo and grades are the exceptions. People are told apart
    /// by their own sign-in ([`Team`]). It binds the server's page and `/mcp`, not your app's own calls.
    pub fn require_review(mut self, yes: bool) -> ServeOptions {
        self.require_review = yes;
        self
    }

    /// \[experimental\] Count which definitions a connected AI asks for by name (specs/2026-12-16-usage-and-flags.md,
    /// Part 1, default on), as `lorefile serve` does unless `--no-usage`: the page then says "AIs read this 14 times
    /// this week" on a definition, and Needs you asks once about the ones no AI has read in 30 days. Each space keeps
    /// the counts in `.lorefile/usage.json` (a bucket carries it): a definition's kind and name, a count per day for
    /// 35 days, the last day and a total. Never a row, never what an AI sent, never who asked, never a private
    /// definition. They are kept in memory and written at most every 10 minutes, with a save, and when a space
    /// closes. A person turns them off for one space in Settings. `false`: nothing is counted or written, and the
    /// page shows no usage lines.
    pub fn usage(mut self, on: bool) -> ServeOptions {
        self.no_usage = !on;
        self
    }

    /// \[experimental\] My branch (specs/2026-12-15-my-branch.md, default on): what a person's own AI
    /// saves (a team person's token or connection, the owner's connection with its person's name, or a
    /// caller your sign-in marks with [`Verified::person_of`]) goes to that person's branch, which they
    /// and their AIs read at once, and one Publish on the page takes it to `main`. `false` keeps the
    /// flow of 0.4.19 and before: each suggestion waits as its own proposal (`serve --suggestions-wait`).
    pub fn person_branches(mut self, on: bool) -> ServeOptions {
        self.suggestions_wait = !on;
        self
    }

    /// \[experimental\] The OAuth sign-in ChatGPT's and Claude's connectors use (default off). It needs
    /// an HTTPS address in front, which is the app's or the user's to set up.
    pub fn oauth(mut self, on: bool) -> ServeOptions {
        self.oauth = on;
        self
    }

    /// \[experimental\] Answer OAuth sign-ins on this one address only, as `--public-url`.
    pub fn public_url(mut self, url: &str) -> ServeOptions {
        self.public_url = Some(url.to_string());
        self
    }

    /// \[experimental\] One more OAuth return address, matched exactly, as `--oauth-redirect`.
    pub fn oauth_redirect(mut self, url: &str) -> ServeOptions {
        self.redirects.push(url.to_string());
        self
    }

    /// \[experimental\] The login token: the page's password, where Accept is. Show it to the person
    /// ([`Server::login_url`]) and never hand it to an agent. Without it, `.lorefile/auth.toml`'s.
    pub fn login_token(mut self, token: &str) -> ServeOptions {
        self.login_token = Some(token.to_string());
        self
    }

    /// \[experimental\] The agent token: what agents send to `/mcp`. Without it, `.lorefile/auth.toml`'s.
    pub fn agent_token(mut self, token: &str) -> ServeOptions {
        self.agent_token = Some(token.to_string());
        self
    }

    /// \[experimental\] The tools agents are offered (default [`ToolSet::All`]), as `lorefile serve
    /// --tools`. A named token made with a set of its own keeps its own set; a token that may only
    /// read is offered no propose tool, whatever the set.
    pub fn tools(mut self, set: ToolSet) -> ServeOptions {
        self.tools = set;
        self
    }

    /// \[experimental\] Tell `f` each [`Event`] the server's requests cause (#74): proposals
    /// queued, accepted and set aside, checks, saves and changes made outside, and named tokens
    /// and OAuth connections in use, as `lorefile serve --events-log` writes them. `f` runs on the
    /// request's own thread once its answer has been sent, never while Lorefile holds a lock:
    /// queue the event and return. A panic in `f` ends that request's thread only.
    pub fn on_event(mut self, f: Arc<dyn Fn(&Event) + Send + Sync>) -> ServeOptions {
        self.events = Some(f);
        self
    }

    /// \[experimental\] The server's events carry private definitions' names and words, as
    /// `lorefile serve --events-private` (default off: an event reads the space as a caller who
    /// may not see them reads it, whoever caused it).
    pub fn events_private(mut self, yes: bool) -> ServeOptions {
        self.events_private = yes;
        self
    }

    /// \[experimental\] Your app's own sign-in, asked first about every request to `/mcp` (#73)
    /// and about every request of the page (#113): before the agent token, the named tokens, OAuth
    /// and the page's own sign-in. It is asked once for each request. Return `None` and the request
    /// goes on to Lorefile's own sign-in, as without a hook.
    ///
    /// On `/mcp`, return a [`HostCaller`] for a caller your sign-in verified: the request is
    /// answered as that caller, with the level, private definitions and tools you give it, and
    /// every check answers for its [`Verified::name`] with `known_by: connection`,
    /// [`Caller::verified_by`] and [`Caller::verified_at`]. What it proposes reads
    /// `agent via MCP (host "acme-sign-in") as support-agent`.
    ///
    /// On the page (any other path: `/`, `/api/…`, `/s/acme-sales/…`), a [`HostCaller`] is the
    /// person using it. The page shows no "Your name" box: every change they make, their draft,
    /// History and Needs you go by [`Verified::name`], whatever the browser sends (`X-Lorefile-Me`
    /// or a typed `by` change nothing). The level decides what they may do there:
    /// [`TokenLevel::Read`] reads, and every change is refused with a sentence;
    /// [`TokenLevel::Propose`] edits on their own draft and asks for a review, and accepts nothing;
    /// [`TokenLevel::Direct`] does what one of the people of [`Team`] does: accepts, and publishes
    /// their draft unless [`ServeOptions::require_review`] is on. Under a required review nobody
    /// accepts their own draft. [`HostCaller::spaces`] holds on the page too; private definitions
    /// and tools are about `/mcp`. Their sign-out is your app's: Lorefile's Sign out ends only its
    /// own cookie.
    ///
    /// Writes from the page keep their protections whoever is signed in: the page's
    /// `X-Lorefile` header, an `Origin` that matches the `Host`, and no `Authorization: Bearer`
    /// at all, so an AI app holding the token your app gave it for `/mcp` can't accept on the page.
    /// Sign people in to the page with a cookie of your app's, and tell the two apart by
    /// [`HostRequest::path`].
    ///
    /// The hook sees the request's method, path and up to three headers ([`HostRequest`]), never
    /// its body, and never one of Lorefile's own tokens or its cookie. Lorefile checks no token and
    /// keeps none: what the hook says is your app's word.
    ///
    /// ```no_run
    /// use lorefile::{HostCaller, ServeOptions, TokenLevel, Verified};
    /// # fn acme_user(_bearer: Option<&str>) -> Option<String> { None }
    /// # fn acme_person(_cookie: Option<&str>) -> Option<(String, TokenLevel)> { None }
    /// let options = ServeOptions::new().identify(|req| {
    ///     if req.path().ends_with("/mcp") {
    ///         let name = acme_user(req.header("Authorization"))?; // your app's own check
    ///         return Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, TokenLevel::Propose));
    ///     }
    ///     // the page: the person your app signed in, by its own session cookie
    ///     let (name, level) = acme_person(req.header("Cookie"))?;
    ///     Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, level))
    /// });
    /// # let _ = options;
    /// ```
    pub fn identify(mut self, hook: impl std::ops::Fn(&HostRequest) -> Option<HostCaller> + std::marker::Send + std::marker::Sync + 'static) -> ServeOptions {
        self.identify = Some(Arc::new(hook));
        self
    }
}

// lane E: mcp (#116)
#[cfg(feature = "serve")]
impl ServeOptions {
    /// \[experimental\] Hand each AI app a session on `/mcp`, as today (default on). Off, as
    /// `lorefile serve --no-mcp-sessions`: `initialize` answers without an `Mcp-Session-Id`, and a
    /// request that still sends one is answered as if it sent none, never refused for it. Every
    /// request stands on its own, its caller read from its `Authorization` (or your
    /// [`ServeOptions::identify`]) each time, so any server answers it: for an app that runs
    /// several servers at one address, where an AI app's next request may reach another one.
    ///
    /// What only a session gives goes with it: the notification stream on `GET /mcp` (405, as
    /// with [`ServeOptions::mcp_streams`] off), the note in a tool answer that the files changed
    /// since the last call, and the name an agent on the agent token gave in `initialize` (its
    /// suggestions read `agent via MCP`). Every tool answers as it does with sessions on.
    pub fn mcp_sessions(mut self, on: bool) -> ServeOptions {
        self.no_mcp_sessions = !on;
        self
    }

    /// \[experimental\] Open a session's notification stream on `GET /mcp` (default on), which
    /// holds a thread for as long as it is open. Off, as `lorefile serve --no-mcp-streams`:
    /// `GET /mcp` is answered 405 and `initialize` says the server sends no
    /// `notifications/resources/list_changed`. A session still notes a change made outside in its
    /// next tool answer.
    pub fn mcp_streams(mut self, on: bool) -> ServeOptions {
        self.no_mcp_streams = !on;
        self
    }

    /// \[experimental\] The largest upload, in megabytes, as `lorefile serve --max-upload-mb` (#128):
    /// a request body on the page and the text of one bundle (`propose_bundle`), which are 4 MB and
    /// 5 MB without it. `/mcp` then takes twice that and 2 MB more, as JSON escaping can nearly double
    /// a bundle's text. A body over its limit is still refused by its declared length, before it is
    /// read. 1 to 100: a body is held whole in memory while it is answered, and read as JSON besides;
    /// [`Server::start`] refuses any other number. However many servers or hosts it runs, a process
    /// holds at most 512 MB of request bodies at once, counting what reading them as JSON takes: past
    /// that, a body is refused, 503 while others hold it and 413 when it could never fit.
    pub fn max_upload_mb(mut self, mb: u32) -> ServeOptions {
        self.max_upload_mb = Some(mb);
        self
    }
}

#[cfg(feature = "serve")]
impl ServeOptions {
    /// \[experimental\] The memory people's own views may take together, in megabytes (0.4.24): 300 without
    /// it. A person (on the page) and their AIs read the space with their branch laid over it, and that view is
    /// a whole compiled copy of the space, about 30 MB for 1,000 entities, kept so the next answer is quick.
    /// Views are kept for every server and host in the process together, the one read longest ago going
    /// first, by an estimate of their size from what they hold (definitions, decisions, row values), and 64 at
    /// most however small. 300 keeps about 10 views of a 1,000-entity space and 64 of a 100-entity one, and
    /// leaves a 2 GB instance room for the spaces themselves. A view larger than all of it is worked out for
    /// its request and not kept; 0 keeps none. As views are the process's, the last server or host started
    /// with this sets it.
    pub fn view_memory_mb(mut self, mb: u32) -> ServeOptions {
        self.view_memory_mb = Some(mb);
        self
    }
}

// lane A: page
#[cfg(feature = "serve")]
impl ServeOptions {
    /// \[experimental\] One more group of links in the page's side menu, after Use, on every
    /// screen (#112), as `lorefile serve --menu`: the pages of your app that runs Lorefile inside it.
    /// Each link is a label and an address: a path on the same site (`/account/billing`) or an
    /// `https://` address. Called again with another group, another group; with the same one, more
    /// links in it. Without it, the page is exactly as it is.
    ///
    /// A path written `inside:/account/billing` opens inside the page (#136): in its main area, in a
    /// frame, with the side menu and the header kept, the link marked as the one open, and the
    /// browser's back and forward going through it (`#app/billing`, a name made from its label). Only
    /// a path on the same site, with no `.` or `..` part, opens inside. What your page there needs:
    ///
    /// - It doesn't refuse its own site: no framing header, `X-Frame-Options: SAMEORIGIN` or
    ///   `Content-Security-Policy: frame-ancestors 'self'` all work; `DENY` or `'none'` don't. When a
    ///   page can't be loaded inside, the page says so and links to it.
    /// - Answering with [`Host`], or with a server of your own in front, you pass the page's
    ///   `Content-Security-Policy` header on as Lorefile gives it: it carries `frame-src 'self'`.
    /// - The frame shows this site alone (the page's `frame-src 'self'`): a page there that redirects
    ///   or links to another site, such as a payment page, opens it at the top on a click
    ///   (`target="_top"`, or `window.top.location` in a click's handler) or in a new tab
    ///   (`target="_blank"`).
    /// - The frame is sandboxed with `allow-scripts allow-same-origin allow-forms allow-popups
    ///   allow-popups-to-escape-sandbox allow-modals allow-downloads
    ///   allow-top-navigation-by-user-activation`: scripts, forms, your sign-in's cookies, new tabs,
    ///   downloads and dialogs work, and it takes the whole tab elsewhere only on a person's click.
    ///   The page and the frame are one site, so each can reach the other as any two pages of a site
    ///   can, and the sandbox is no wall between them: the page listens to nothing the frame sends.
    ///
    /// Labels and group names are 1 to 40 characters and are shown as text: no HTML, script or
    /// style gets into the page through them, and none may hold a character that can't be seen or
    /// that turns the text around it (U+200B, U+202E). [`Server::start`] refuses any other address
    /// (`javascript:`, `data:`, `http:`, `//elsewhere`, an `https://` address inside), and more than
    /// 20 links, with a sentence that says why. The links are shown to everybody who can open the
    /// page, and change nothing in a space, a check or `/mcp`.
    ///
    /// ```no_run
    /// use lorefile::ServeOptions;
    /// let options = ServeOptions::new().menu("Your account", [("Workspaces", "inside:/account/workspaces"), ("Billing", "/account/billing")]);
    /// # let _ = options;
    /// ```
    pub fn menu(mut self, group: &str, links: impl IntoIterator<Item = (impl AsRef<str>, impl AsRef<str>)>) -> ServeOptions {
        for (label, address) in links {
            self.menu.push((group.to_string(), label.as_ref().to_string(), address.as_ref().to_string(), None));
        }
        self
    }

    /// \[experimental\] [`ServeOptions::menu`], with an icon for each link (0.4.24): (label, address,
    /// icon). Without one, every link of the app's draws the same globe; with one, each draws its own
    /// (Members as people, Billing as a receipt). `icon` names one of the page's own glyphs:
    /// `bolt`, `book`, `box`, `bucket`, `building`, `calendar`, `chart`, `chat`, `check`, `clock`,
    /// `close`, `cube`, `cylinder`, `document`, `flag`, `gear`, `globe`, `home`, `info`, `layers`,
    /// `link`, `megaphone`, `paperclip`, `pencil`, `people`, `person`, `pin`, `plug`, `plus`,
    /// `receipt`, `repeat`, `search`, `sheet`, `shield`, `star`, `tag`, `target` or `truck`; an empty
    /// one is the globe. [`Server::start`] refuses any other name, with a sentence that lists these.
    /// The label and the address are taken as [`ServeOptions::menu`] takes them, and both calls add
    /// to one menu. `lorefile serve --menu` and [`ServeOptions::replace_item`] take no icon: a
    /// replaced item keeps the page's own.
    ///
    /// ```no_run
    /// use lorefile::ServeOptions;
    /// let options = ServeOptions::new().menu_with_icons("Your account", [("Members", "inside:/account/members", "people"), ("Billing", "/account/billing", "receipt")]);
    /// # let _ = options;
    /// ```
    pub fn menu_with_icons(mut self, group: &str, links: impl IntoIterator<Item = (impl AsRef<str>, impl AsRef<str>, impl AsRef<str>)>) -> ServeOptions {
        for (label, address, icon) in links {
            self.menu.push((group.to_string(), label.as_ref().to_string(), address.as_ref().to_string(), Some(icon.as_ref().to_string())));
        }
        self
    }

    /// \[experimental\] A link of your app's in place of one of the page's own items (#137), as
    /// `lorefile serve --replace-item`: for an app that connects AI apps its own way, so a person sees
    /// one set of instructions. `item` is one of
    ///
    /// - `how_to_use`: your link in the side menu's Use group, after Known questions (0.4.22: the page's own
    ///   "How to use it" became Known questions, and its steps to connect an AI moved to the top of Agents,
    ///   which a replaced `how_to_use` leaves out);
    /// - `agents`: "Agents", in the same group;
    /// - `connect_agent`: "Connect an agent", in the footer and in the header's "⋯" menu;
    /// - `data`: "Data & SQL", in the Use group (a build without the `duckdb` feature never shows it);
    /// - `team`: where sign-ins are managed (0.4.21), which People's last line and Settings link to: Lorefile's
    ///   own Settings › Team without it, your app's members page with it.
    ///
    /// The link takes the item's place, with `label` for its words; `address` is taken as
    /// [`ServeOptions::menu`] takes one, `inside:/account/connect-ai` included. The search box and
    /// Home's "How to connect an agent" and "See agents" follow. The page's own screen is still there
    /// for a link to it from elsewhere (a proposal's review leads back to Agents), where a person
    /// [`ServeOptions::identify`] signed in sees your app's way, never Lorefile's own tokens.
    /// [`Server::start`] refuses an item it doesn't know, an item named twice, and an address or a
    /// label a menu link can't have. Without it, the item is as it is.
    ///
    /// ```no_run
    /// use lorefile::ServeOptions;
    /// let options = ServeOptions::new().replace_item("how_to_use", "Connect AI", "inside:/account/connect-ai").replace_item("connect_agent", "Connect AI", "inside:/account/connect-ai").hide_item("agents");
    /// # let _ = options;
    /// ```
    pub fn replace_item(mut self, item: &str, label: &str, address: &str) -> ServeOptions {
        self.items.push((item.to_string(), Some((label.to_string(), address.to_string()))));
        self
    }

    /// \[experimental\] One of the page's own items is not shown (#137), as `lorefile serve
    /// --hide-item`: `how_to_use`, `agents`, `connect_agent`, `data` or `team`, as [`ServeOptions::replace_item`]
    /// says. [`Server::start`] refuses an item it doesn't know, and an item named twice.
    pub fn hide_item(mut self, item: &str) -> ServeOptions {
        self.items.push((item.to_string(), None));
        self
    }
}

/// \[experimental\] A request to `/mcp` or the page, as your app's sign-in
/// ([`ServeOptions::identify`]) sees it (#73, #113): its method, its path and its headers by name,
/// never its body. Needs the `serve` feature.
///
/// An `Authorization` header that carries one of Lorefile's own tokens (the agent token, the login
/// token, a named token, an OAuth token) is not shown, nor is the page's cookie: your sign-in sees
/// only what is yours.
#[cfg(feature = "serve")]
pub struct HostRequest<'a> {
    ask: &'a crate::serve::HostAsk<'a>,
    /// The header names asked for so far: three at most are answered.
    asked: std::cell::RefCell<Vec<String>>,
}

/// It prints the method and the path, never a header.
#[cfg(feature = "serve")]
impl std::fmt::Debug for HostRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRequest").field("method", &self.ask.method).field("path", &self.ask.path).finish()
    }
}

#[cfg(feature = "serve")]
impl HostRequest<'_> {
    /// The most header names one request answers: a fourth name answers `None`.
    const HEADERS: usize = 3;

    /// \[experimental\] A header's value, by name in any capitals: `Authorization`, `X-Acme-User`.
    /// Three names at most are answered for one request (the same name again counts once); a
    /// fourth answers `None`. `None` too for a header the request hasn't, and for an
    /// `Authorization` that carries one of Lorefile's own tokens.
    pub fn header(&self, name: &str) -> Option<&str> {
        let key = name.trim().to_ascii_lowercase();
        {
            let mut asked = self.asked.borrow_mut();
            if !asked.contains(&key) {
                if asked.len() >= Self::HEADERS {
                    return None;
                }
                asked.push(key.clone());
            }
        }
        self.ask.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)).map(|(_, v)| v.as_str())
    }

    /// \[experimental\] The path, without the query: `/mcp`, or `/s/acme-shop/mcp` for one space;
    /// on the page (#113) any other, such as `/`, `/api/auth` or `/s/acme-shop/api/summary`.
    pub fn path(&self) -> &str {
        self.ask.path
    }

    /// \[experimental\] The method: on `/mcp`, `POST`, `GET` (a session's notification stream) or
    /// `DELETE`; on the page (#113), `GET`, `POST`, `PUT` or `DELETE` too.
    pub fn method(&self) -> &str {
        self.ask.method
    }

    /// \[experimental\] The space this request is for, by the name your app gave [`Host::answer`]
    /// (#117); `None` on a [`Server`]. A host answers for whatever space your app names, so check here,
    /// or before `answer`, that the person may use it: answer `None` for somebody of another tenant.
    pub fn space(&self) -> Option<&str> {
        self.ask.space
    }
}

/// \[experimental\] A caller your app's sign-in verified, as [`ServeOptions::identify`] answers it
/// (#73): who ([`Verified`]) and what they may do, as a named token says it. Needs the `serve`
/// feature.
///
/// ```
/// use lorefile::{HostCaller, TokenLevel, ToolSet, Verified};
/// let who = Verified::new("support-agent", "acme-sign-in")?;
/// let caller = HostCaller::new(who, TokenLevel::Propose).tools(ToolSet::Core);
/// # let _ = caller;
/// # Ok::<(), lorefile::Error>(())
/// ```
#[cfg(feature = "serve")]
#[derive(Debug, Clone)]
pub struct HostCaller {
    who: Verified,
    level: TokenLevel,
    private: bool,
    tools: Option<ToolSet>,
    spaces: Option<Vec<String>>,
    access: Option<Access>,
    #[cfg(feature = "team-tools")]
    team_tools: Option<TeamToolsCaller>,
}

#[cfg(feature = "team-tools")]
impl HostCaller {
    /// \[experimental\] Who this is to the team's other tools ([`ServeOptions::team_tools`]), said on every
    /// request: the owner, a person by their id, an app key by its id and mark, or nobody
    /// ([`TeamToolsCaller::none`]), for a workspace that is paused. Without it: nobody.
    /// Needs the `team-tools` feature.
    pub fn team_tools(mut self, who: TeamToolsCaller) -> HostCaller {
        self.team_tools = Some(who);
        self
    }
}

#[cfg(feature = "serve")]
impl HostCaller {
    /// \[experimental\] `who`, with what they may do: [`TokenLevel::Read`] reads and checks,
    /// [`TokenLevel::Propose`] suggests for a person to accept, [`TokenLevel::Direct`] writes a
    /// clean suggestion on a server started with [`ServeOptions::allow_edit`]. Without private
    /// definitions, offered the server's tools.
    pub fn new(who: Verified, level: TokenLevel) -> HostCaller {
        HostCaller {
            who,
            level,
            private: false,
            tools: None,
            spaces: None,
            access: None,
            #[cfg(feature = "team-tools")]
            team_tools: None,
        }
    }

    /// \[experimental\] Whether it may pass `include_private: true` (default no), as a named
    /// token made with `--private`.
    pub fn private(mut self, yes: bool) -> HostCaller {
        self.private = yes;
        self
    }

    /// \[experimental\] The tools it is offered, wider or narrower than the server's
    /// ([`ServeOptions::tools`]). A [`ToolSet::Only`] that names no tool or one that isn't is
    /// refused when the request comes (403, with `--tools`'s sentence).
    pub fn tools(mut self, set: ToolSet) -> HostCaller {
        self.tools = Some(set);
        self
    }

    /// \[experimental\] The spaces it reaches (#78), by id as the server names them, as a named
    /// token's `--space`: every other space is 404 to it, as one that isn't there. Without it,
    /// every space.
    pub fn spaces<'a>(mut self, ids: impl IntoIterator<Item = &'a str>) -> HostCaller {
        self.spaces = Some(ids.into_iter().map(str::to_string).collect());
        self
    }

    /// \[experimental\] Which spaces this person opens, and as what (specs/2026-12-18-access-per-space-in-workspace.md,
    /// Part 9): your app keeps its members list and passes each person's access with their sign-in, on every
    /// request. Lorefile applies the same rules as to its own people: a space outside it is 404, as one that
    /// isn't there; in each space the person does what both the role there and the level of [`HostCaller::new`]
    /// allow, the lesser of the two. For a person's AI connection pass the same access, and as the level
    /// what the connection was set to. With [`HostCaller::spaces`] too, a space must be in both.
    ///
    /// ```
    /// use lorefile::{Access, HostCaller, Role, TokenLevel, Verified};
    /// let access = Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)]);
    /// let priya = HostCaller::new(Verified::new("Priya", "acme-sign-in")?, TokenLevel::Direct).access(access);
    /// # let _ = priya;
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    pub fn access(mut self, access: Access) -> HostCaller {
        self.access = Some(access);
        self
    }

    /// The server's own grant for it, or why it can't be taken.
    fn grant(self) -> Result<crate::serve::HostGrant, String> {
        let tools = match &self.tools {
            Some(t) => Some(t.internal().map_err(|e| format!("the app's sign-in answered with tools Lorefile can't take: {}", e))?),
            None => None,
        };
        Ok(crate::serve::HostGrant { name: self.who.name, verified_by: self.who.verified_by, at: self.who.at, person_of: self.who.person_of, level: token_level(self.level), private: self.private, tools, spaces: self.spaces, access: self.access, #[cfg(feature = "team-tools")] team_tools: self.team_tools })
    }
}

/// \[experimental\] What a named agent token may do (#56). Needs the `serve` feature. It serializes
/// as `lorefile token add --level` takes it: `"read"`, `"propose"`, `"direct"`.
#[cfg(feature = "serve")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TokenLevel {
    /// It reads and checks, and is offered no propose tool.
    Read,
    /// What it suggests always waits for a person.
    Propose,
    /// What it suggests is written straight in, marked unverified, on a server started with
    /// [`ServeOptions::allow_edit`]; on any other server it waits for a person, as `propose`.
    Direct,
}

/// \[experimental\] What a new token may do, for [`Tokens::add`] (#56): the same choices as
/// `lorefile token add`'s flags. Needs the `serve` feature.
///
/// ```
/// use lorefile::{TokenSpec, ToolSet};
/// let spec = TokenSpec::read().tools(ToolSet::Core);
/// let nightly = TokenSpec::propose().acts_as("words-bot").private(true);
/// # let _ = (spec, nightly);
/// ```
#[cfg(feature = "serve")]
#[derive(Debug, Clone)]
pub struct TokenSpec {
    level: TokenLevel,
    private: bool,
    acts_as: Option<String>,
    tools: Option<ToolSet>,
    spaces: Vec<String>,
    /// A customer key's one space, or a key-making key (customer keys, specs/2026-12-19-client-data-with-context.md).
    customer: Option<String>,
    makes_keys: bool,
}

#[cfg(feature = "serve")]
impl TokenSpec {
    /// \[experimental\] A token that reads and checks (`--level read`), acting as no caller, without
    /// private definitions, offered the server's tools.
    pub fn read() -> TokenSpec {
        TokenSpec { level: TokenLevel::Read, private: false, acts_as: None, tools: None, spaces: Vec::new(), customer: None, makes_keys: false }
    }

    /// \[experimental\] A customer key for the one space `space` (`lorefile token add --customer`): an operator's own
    /// server keeps it, server to server, to answer one of its customers with that space's definitions. Its limits are
    /// fixed: read only, never private definitions, the ten read tools at most ([`TokenSpec::tools`] only narrows them,
    /// with [`ToolSet::Only`]), and answers that never name Lorefile. [`Tokens::add`] refuses a space marked internal,
    /// or one that builds on one ([`Workspace::set_internal`]), and any other setting of this spec is not read.
    pub fn customer(space: &str) -> TokenSpec {
        TokenSpec { customer: Some(space.to_string()), ..TokenSpec::read() }
    }

    /// \[experimental\] A key-making key (`lorefile token add --makes-keys`): it makes, lists, shows and revokes
    /// customer keys on the server's `/api/keys`, for the [`TokenSpec::spaces`] given, else for every space that isn't
    /// internal. It reads no space itself, and is refused everywhere else.
    pub fn makes_keys() -> TokenSpec {
        TokenSpec { makes_keys: true, ..TokenSpec::read() }
    }

    /// \[experimental\] A token whose suggestions wait for a person (`--level propose`).
    pub fn propose() -> TokenSpec {
        TokenSpec { level: TokenLevel::Propose, ..TokenSpec::read() }
    }

    /// \[experimental\] A token whose clean suggestions are written straight in, marked unverified,
    /// on a server started with [`ServeOptions::allow_edit`] (`--level direct`); on any other server
    /// they wait for a person. Without [`TokenSpec::spaces`] it acts as the workspace's owner: it makes
    /// spaces, marks them internal, and is told who opens each and which key-making keys there are.
    pub fn direct() -> TokenSpec {
        TokenSpec { level: TokenLevel::Direct, ..TokenSpec::read() }
    }

    /// \[experimental\] Whether it may pass `include_private: true` (`--private`; default no).
    pub fn private(mut self, yes: bool) -> TokenSpec {
        self.private = yes;
        self
    }

    /// \[experimental\] The caller its checks carry (`--as`), `known_by: connection`. Without it the
    /// token acts as no caller. [`Tokens::add`] refuses a name `--as` refuses.
    pub fn acts_as(mut self, name: &str) -> TokenSpec {
        self.acts_as = Some(name.to_string());
        self
    }

    /// \[experimental\] The tools it is offered (`--tools`), wider or narrower than the server's;
    /// without it, the server's set ([`ServeOptions::tools`]).
    pub fn tools(mut self, set: ToolSet) -> TokenSpec {
        self.tools = Some(set);
        self
    }

    /// \[experimental\] The spaces it reaches (`--space`, #78), by id: `["acme-shop"]`. Every other
    /// space is 404 to it, as one that isn't there, and `spaces` and the `space` argument name these
    /// only. Without it (or with none), every space. [`Tokens::add`] refuses an id the folder
    /// doesn't hold, with the sentence `lorefile token add --space` says.
    pub fn spaces<'a>(mut self, ids: impl IntoIterator<Item = &'a str>) -> TokenSpec {
        self.spaces = ids.into_iter().map(str::to_string).collect();
        self
    }
}

/// \[experimental\] One named token as [`Tokens::list`] gives it (#56): never the token, never its
/// hash. Needs the `serve` feature.
#[cfg(feature = "serve")]
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct TokenRow {
    /// Its name: 1 to 40 of `a-z`, `0-9`, `-`, `_` and `.`.
    pub name: String,
    /// What it may do.
    pub level: TokenLevel,
    /// Whether it may pass `include_private: true`.
    pub private: bool,
    /// The caller its checks carry, if a person bound one.
    pub acts_as: Option<String>,
    /// Its own tools, if it was made with a set; `None` when it takes the server's, and also for
    /// a set this Lorefile no longer reads (that token is turned off until it is made again).
    pub tools: Option<ToolSet>,
    /// The spaces it reaches (#78), by id; `None`: every space. A space the folder no longer
    /// holds stays in the list; the token keeps the others.
    pub spaces: Option<Vec<String>>,
    /// The person whose AI app it is (#108), when they made it on the page; `None`: the owner's.
    pub person: Option<String>,
    /// `customer` for a customer key, `makes_keys` for a key-making key ([`TokenSpec::customer`],
    /// [`TokenSpec::makes_keys`]); `None` for every other token.
    pub kind: Option<String>,
    /// Who made a customer key: a key-making key by its name, or a person.
    pub made_by: Option<String>,
    /// When it was made, RFC 3339.
    pub created: String,
    /// When a server last took it, RFC 3339; `None` if never.
    pub last_used: Option<String>,
}

/// \[experimental\] The named agent tokens of a folder (#56): what `lorefile token add`, `list` and
/// `revoke` do, for an app that starts a [`Server`] and has its own screen for connections. Needs
/// the `serve` feature.
///
/// One token per tool that doesn't sign in with OAuth (LM Studio, Open WebUI, a nightly script).
/// A token is returned once by [`Tokens::add`] and never kept in clear: the folder's
/// `.lorefile/tokens.json` keeps its SHA-256 only. Every change takes the same lock as `lorefile
/// token`, and a [`Server`] already running on the folder takes a token added or revoked here
/// from its next request. On the working copy of a bucket (`ServeOptions::bucket`) a change waits for a
/// save that is going on; after 15 seconds it is an [`Error::Io`], and nothing was changed.
///
/// ```no_run
/// use lorefile::{Tokens, TokenSpec, ToolSet};
/// let t = Tokens::open("me/")?;
/// let secret = t.add("lm-studio", &TokenSpec::read().tools(ToolSet::Core))?; // show it once
/// for row in t.list()? {
///     println!("{} {:?} {:?}", row.name, row.level, row.last_used);
/// }
/// t.revoke("lm-studio")?;
/// # let _ = secret;
/// # Ok::<(), lorefile::Error>(())
/// ```
#[cfg(feature = "serve")]
pub struct Tokens {
    root: std::path::PathBuf,
}

/// It shows the folder only.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("dir", &self.root).finish()
    }
}

#[cfg(feature = "serve")]
impl Tokens {
    /// \[experimental\] The tokens of `dir`, the folder a [`Server`] starts on: a space folder, or a
    /// folder of spaces. Reads and makes nothing.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] for a folder that isn't there (it is not made).
    pub fn open(dir: impl AsRef<std::path::Path>) -> Result<Tokens, Error> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        Ok(Tokens { root: dir.to_path_buf() })
    }

    /// \[experimental\] Make a token: the token itself, to show the person once (it starts `lft_`).
    /// Lorefile keeps only its hash. Makes `.lorefile/` when it isn't there.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`], with `lorefile token add`'s sentence, for a name that isn't 1 to 40 of
    /// `a-z`, `0-9`, `-`, `_` and `.` starting with a letter or a digit, a name in use, a 101st
    /// token, an `acts_as` name `--as` refuses, a [`ToolSet::Only`] naming no tool or one that
    /// isn't, or a [`TokenSpec::spaces`] id the folder doesn't hold; [`Error::Io`] when
    /// `tokens.json` can't be locked, read or saved.
    pub fn add(&self, name: &str, spec: &TokenSpec) -> Result<String, Error> {
        if let Some(space) = &spec.customer {
            let tools = spec.tools.as_ref().map(|t| t.internal()).transpose()?.map(|t| t.names()).unwrap_or_default();
            let key = crate::tokens::add_customer(&self.root, name, space, &tools, Some("the owner")).map_err(token_error)?;
            let id = crate::tokens::list(&self.root).ok().and_then(|l| l.into_iter().find(|t| t.name == name)).and_then(|t| t.spaces).and_then(|s| s.into_iter().next()).unwrap_or_default();
            crate::keys::told(&self.root, "the owner via library", name, &id, true);
            return Ok(key);
        }
        if spec.makes_keys {
            let key = crate::tokens::add_key_maker(&self.root, name, &spec.spaces).map_err(token_error)?;
            let spaces = crate::tokens::list(&self.root).ok().and_then(|l| l.into_iter().find(|t| t.name == name)).and_then(|t| t.spaces);
            crate::keys::told_maker(&self.root, "the owner via library", name, spaces.as_deref(), true);
            return Ok(key);
        }
        let acts_as = spec.acts_as.as_deref().map(bound_caller).transpose()?;
        let tools = spec.tools.as_ref().map(|t| t.internal()).transpose()?;
        crate::tokens::add_in(&self.root, name, token_level(spec.level), spec.private, acts_as.as_deref(), tools.as_ref(), &spec.spaces).map_err(token_error)
    }

    /// \[experimental\] Every token, in the order they were made. Reads only.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `tokens.json` can't be read (a server then takes no named token).
    pub fn list(&self) -> Result<Vec<TokenRow>, Error> {
        let rows = crate::tokens::list(&self.root).map_err(|message| Error::Io { message })?;
        Ok(rows
            .into_iter()
            .map(|r| TokenRow {
                name: r.name,
                level: match r.level {
                    crate::tokens::Level::Read => TokenLevel::Read,
                    crate::tokens::Level::Propose => TokenLevel::Propose,
                    crate::tokens::Level::Direct => TokenLevel::Direct,
                },
                private: r.private,
                acts_as: r.acts_as,
                tools: r.tools.and_then(|t| crate::mcp::ToolSet::parse(&t).ok()).map(ToolSet::from_internal),
                spaces: r.spaces,
                person: r.person,
                kind: r.kind.map(str::to_string),
                made_by: r.made_by,
                created: r.created,
                last_used: r.last_used,
            })
            .collect())
    }

    /// \[experimental\] Take a token out: a running server refuses it from its next request.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name no token has; [`Error::Io`] when `tokens.json` can't be locked,
    /// read or saved.
    pub fn revoke(&self, name: &str) -> Result<(), Error> {
        // a customer key or a key-making key revoked here is a line in the team's log and an event, as one made here is
        let gone = crate::tokens::revoke_said(&self.root, name).map_err(token_error)?;
        crate::keys::told_gone(&self.root, "the owner via library", name, &gone);
        Ok(())
    }

    /// \[experimental\] What the customer key `name` sees (`lorefile token preview`, the server's `GET /api/keys/<name>`):
    /// what it reads and opens, its sources, what it reads from bases it can't open, what is left out (counted, never
    /// named), whose names it reads, whether it is paused, and the notes, worked out on the same view its answers come
    /// from. `lines` holds it in words. Reads only.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name no customer key has; [`Error::Io`] when `tokens.json` or the space can't be read.
    pub fn preview(&self, name: &str) -> Result<serde_json::Value, Error> {
        let rows = crate::tokens::list(&self.root).map_err(|message| Error::Io { message })?;
        let row = rows.into_iter().find(|t| t.name == name && t.kind == Some("customer")).ok_or_else(|| Error::Refused { message: format!("no customer key named {}", name) })?;
        let space = row.spaces.as_ref().and_then(|s| s.first().cloned()).unwrap_or_default();
        let tools: Vec<String> = row.tools.as_deref().map(|t| t.split(',').map(str::to_string).collect()).unwrap_or_default();
        crate::keys::preview(&self.root, &space, &tools, Some(name), row.made_by.as_deref(), crate::keys::Asker::Owner).map_err(|message| Error::Io { message })
    }
}

/// \[experimental\] What a person may do in one space (specs/2026-12-18-access-per-space-in-workspace.md,
/// Part 2). Each role does what the one before it does, and more. It serializes as its word: `"reader"`,
/// `"suggester"`, `"editor"`, `"owner"`.
///
/// | In one space | Reader | Suggester | Editor | Owner |
/// |---|---|---|---|---|
/// | Open it, read, search, run checks, export, flag an answer | yes | yes | yes | yes |
/// | Edit on their own branch, which their AI saves to; ask for review | no | yes | yes | yes |
/// | Publish their own branch (unless a review is required); accept, "Not now" | no | no | yes | yes |
/// | Say who opens this space, and as what | no | no | no | yes |
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Role {
    /// Opens the space: reads, searches, runs checks, exports, and flags an answer as wrong.
    Reader,
    /// Also edits on their own branch (their AI apps save to it) and asks for a review of it.
    Suggester,
    /// Also publishes their own branch (unless the server requires a review), accepts and sets aside
    /// what others suggest, grades, undoes, pulls, pushes and syncs.
    Editor,
    /// Also says who opens the space, and as what, among the people already on the team.
    Owner,
}

impl Role {
    /// \[experimental\] Its word: `reader`, `suggester`, `editor` or `owner`.
    pub fn word(self) -> &'static str {
        match self {
            Role::Reader => "reader",
            Role::Suggester => "suggester",
            Role::Editor => "editor",
            Role::Owner => "owner",
        }
    }

    /// \[experimental\] The role a word names, in any capitals; `None` for any other word.
    pub fn parse(word: &str) -> Option<Role> {
        match word.trim().to_ascii_lowercase().as_str() {
            "reader" => Some(Role::Reader),
            "suggester" => Some(Role::Suggester),
            "editor" => Some(Role::Editor),
            "owner" => Some(Role::Owner),
            _ => None,
        }
    }

    /// Its word with a capital, as a list shows it: `Reader`.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Role::Reader => "Reader",
            Role::Suggester => "Suggester",
            Role::Editor => "Editor",
            Role::Owner => "Owner",
        }
    }
}

/// \[experimental\] Which spaces a person opens, and as what (Part 9): every space, the ones made later
/// too, with one [`Role`]; or only some, each with its own. A space outside it is one that isn't there, to
/// the person and to their AI apps. Kept in the folder's `.lorefile/team.json`, never in a space's files.
///
/// ```
/// use lorefile::{Access, Role};
/// let priya = Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)]);
/// assert_eq!(priya.role_in("client-globex"), Some(Role::Suggester));
/// assert_eq!(priya.role_in("client-northwind"), None);
/// assert_eq!(Access::every(Role::Reader).role_in("client-northwind"), Some(Role::Reader));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    /// One role in every space; `None`: the spaces of `only`.
    every: Option<Role>,
    only: std::collections::BTreeMap<String, Role>,
}

impl Access {
    /// \[experimental\] Every space, and the ones made later, with one role.
    pub fn every(role: Role) -> Access {
        Access { every: Some(role), only: Default::default() }
    }

    /// \[experimental\] These spaces only, by id, each with its role. A space made later is not added. A
    /// space named twice keeps the last role given for it.
    pub fn only<'a>(spaces: impl IntoIterator<Item = (&'a str, Role)>) -> Access {
        Access { every: None, only: spaces.into_iter().map(|(id, r)| (id.to_string(), r)).collect() }
    }

    /// \[experimental\] The role in the space `id`; `None`: the space isn't there, to this person.
    pub fn role_in(&self, id: &str) -> Option<Role> {
        self.every.or_else(|| self.only.get(id).copied())
    }

    /// \[experimental\] The spaces it names, by id, each with its role, in id order; `None` for every space.
    pub fn spaces(&self) -> Option<Vec<(String, Role)>> {
        self.every.is_none().then(|| self.only.iter().map(|(k, v)| (k.clone(), *v)).collect())
    }

    /// \[experimental\] The role in every space, when it is one for every space; `None` for a list.
    pub fn every_role(&self) -> Option<Role> {
        self.every
    }

    /// The same, with `id` set to `role`, or taken out (`None`). Every space stays every space.
    pub(crate) fn with(&self, id: &str, role: Option<Role>) -> Access {
        let mut a = self.clone();
        if a.every.is_none() {
            match role {
                Some(r) => a.only.insert(id.to_string(), r),
                None => a.only.remove(id),
            };
        }
        a
    }

    /// How it reads in a list: `every space (editor)`, `acme-base (reader), client-globex (suggester)`,
    /// `no space`.
    pub(crate) fn words(&self) -> String {
        match self.every {
            Some(r) => format!("every space ({})", r.word()),
            None if self.only.is_empty() => "no space".into(),
            None => self.only.iter().map(|(k, v)| format!("{} ({})", k, v.word())).collect::<Vec<_>>().join(", "),
        }
    }
}

/// How `team.json` keeps it: `{"every": {"role": "reader"}}` or `{"spaces": {"acme-dev": {"role": "editor"}}}`.
/// Each space's entry is an object, so a later key (an area's approvers, decision 16) has room; a key this
/// Lorefile doesn't know, or a bare word, makes the file unreadable: nobody is given more than they were.
#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessKept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    every: Option<AccessEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spaces: Option<std::collections::BTreeMap<String, AccessEntry>>,
}

#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessEntry {
    role: Role,
}

impl Serialize for Access {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let kept = match self.every {
            Some(role) => AccessKept { every: Some(AccessEntry { role }), spaces: None },
            None => AccessKept { every: None, spaces: Some(self.only.iter().map(|(k, role)| (k.clone(), AccessEntry { role: *role })).collect()) },
        };
        kept.serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Access {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Access, D::Error> {
        let kept = AccessKept::deserialize(d)?;
        match (kept.every, kept.spaces) {
            (Some(e), None) => Ok(Access::every(e.role)),
            (None, Some(spaces)) => Ok(Access { every: None, only: spaces.into_iter().map(|(k, e)| (k, e.role)).collect() }),
            _ => Err(serde::de::Error::custom("an access is either `every` or `spaces`, and one of them")),
        }
    }
}

/// \[experimental\] One person as [`Team::list`] gives them (#108): never their token, never its hash.
/// Needs the `serve` feature.
#[cfg(feature = "serve")]
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct TeamRow {
    /// Their name, as History says it.
    pub name: String,
    /// When they were added, RFC 3339.
    pub created: String,
    /// When their browser was last here, RFC 3339; `None` if never.
    pub last_seen: Option<String>,
    /// \[experimental\] Which spaces they open, and as what. A person added without a list opens every
    /// space as [`Role::Editor`], as everybody did before access per space.
    pub access: Access,
    /// \[experimental\] Spaces of their list the folder no longer holds: they keep the others.
    pub gone: Vec<String>,
}

/// \[experimental\] The people who share a folder's [`Server`] (#108): what Settings › Team and
/// `lorefile team add`, `list` and `remove` do, for an app that adds people for you. Needs the `serve`
/// feature.
///
/// Each person signs in to the page with a link of their own, so the server knows who they are
/// whatever the browser sends. The token in the link opens the page and never `/mcp`; each person
/// makes the tokens of their own AI apps on the page. The folder's `.lorefile/team.json` keeps hashes
/// only, and a [`Server`] already running takes a change from its next request. On the working copy of a
/// bucket (`ServeOptions::bucket`) a change waits for a save that is going on; after 15 seconds it is an
/// [`Error::Io`], and nothing was changed.
///
/// ```no_run
/// use lorefile::Team;
/// let team = Team::open("hr/")?;
/// let token = team.add("Sam")?; // show it once: Sam opens <the server's address>/?token=<token>
/// for p in team.list()? {
///     println!("{} {:?}", p.name, p.last_seen);
/// }
/// team.remove("Sam")?; // Sam's sign-in and Sam's AI apps are refused; Sam's draft stays
/// # let _ = token;
/// # Ok::<(), lorefile::Error>(())
/// ```
#[cfg(feature = "serve")]
pub struct Team {
    root: std::path::PathBuf,
}

/// It shows the folder only.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Team {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Team").field("dir", &self.root).finish()
    }
}

#[cfg(feature = "serve")]
impl Team {
    /// \[experimental\] The people of `dir`, the folder a [`Server`] starts on. Reads and makes nothing.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] for a folder that isn't there (it is not made).
    pub fn open(dir: impl AsRef<std::path::Path>) -> Result<Team, Error> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        Ok(Team { root: dir.to_path_buf() })
    }

    /// \[experimental\] Add a person: the token of their sign-in link, to show once (it starts `lfp_`).
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name that can't stand in History, an AI app's name, a name that would
    /// read as somebody already on the team, or a 101st person; [`Error::Io`] when `team.json` can't
    /// be locked, read or saved.
    pub fn add(&self, name: &str) -> Result<String, Error> {
        crate::team::add(&self.root, name).map(|(_, token)| token).map_err(token_error)
    }

    /// \[experimental\] Add a person who opens these spaces only, or every space with one role
    /// (specs/2026-12-18-access-per-space-in-workspace.md): the token of their sign-in link, to show once.
    /// Their AI apps follow them: they never reach a space the person can't open.
    ///
    /// ```no_run
    /// use lorefile::{Access, Role, Team};
    /// let team = Team::open("acme-co/")?;
    /// let token = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)]))?;
    /// # let _ = token;
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// What [`Team::add`] refuses, and [`Error::Refused`] for a space id the folder doesn't hold.
    pub fn add_with(&self, name: &str, access: &Access) -> Result<String, Error> {
        crate::team::add_with(&self.root, name, Some(access), crate::team::BY_LIBRARY).map(|(_, token)| token).map_err(token_error)
    }

    /// \[experimental\] Change which spaces a person opens, and as what. A running server takes it from its
    /// next request: a space taken away is one that isn't there to the person and their AI apps at once, an
    /// open MCP session too. The change is a line in `.lorefile/team-log.jsonl`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name nobody on the team has, or a space id the folder doesn't hold;
    /// [`Error::Io`] when `team.json` can't be locked, read or saved.
    pub fn set_access(&self, name: &str, access: &Access) -> Result<(), Error> {
        crate::team::set_access(&self.root, name, Some(access), crate::team::BY_LIBRARY).map(|_| ()).map_err(token_error)
    }

    /// \[experimental\] Everybody on the team, in the order they were added. Reads only.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `team.json` can't be read (then nobody but the owner can sign in).
    pub fn list(&self) -> Result<Vec<TeamRow>, Error> {
        let rows = crate::team::list(&self.root).map_err(|message| Error::Io { message })?;
        Ok(rows.into_iter().map(|r| TeamRow { name: r.name, created: r.created, last_seen: r.last_seen, access: r.access, gone: r.gone }).collect())
    }

    /// \[experimental\] Remove a person: a running server refuses their sign-in, their AI apps' tokens
    /// and their connections from its next request. Their draft stays.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a name nobody on the team has; [`Error::Io`] when `team.json` can't be
    /// locked, read or saved.
    pub fn remove(&self, name: &str) -> Result<(), Error> {
        crate::team::remove(&self.root, name).map(|_| ()).map_err(token_error)
    }
}

/// \[experimental\] A workspace: one company's folder of spaces, which share one login, one [`Team`] and one set
/// of tokens and connections (specs/2026-12-18-access-per-space-in-workspace.md, Part 11). Needs the `serve`
/// feature.
#[cfg(feature = "serve")]
#[derive(Debug, Clone)]
pub struct Workspace {
    dir: std::path::PathBuf,
    space: String,
}

#[cfg(feature = "serve")]
impl Workspace {
    /// \[experimental\] Move the folder `from`, which is one space, into the new workspace folder `to` as its first
    /// space, keeping its login, its team, every named token and every connection: what
    /// `lorefile workspace make <to> --from <from>` does. It copies and checks, and deletes nothing. The space
    /// keeps its id, so its addresses and every token's list still match. Stop the [`Server`] on `from` first,
    /// and start it on `to` after.
    ///
    /// ```no_run
    /// let ws = lorefile::Workspace::make("acme-co/", "acme/")?;
    /// assert_eq!(ws.space(), "acme");
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when `from` is not one space, is a git worktree or a submodule, holds a link, or `to`
    /// is there and not empty, or when the copy doesn't read as the original (`to` is then left for you to
    /// delete; `from` was never changed).
    pub fn make(to: impl AsRef<std::path::Path>, from: impl AsRef<std::path::Path>) -> Result<Workspace, Error> {
        let made = crate::workspace::make(to.as_ref(), from.as_ref()).map_err(|message| Error::Refused { message })?;
        Ok(Workspace { dir: to.as_ref().to_path_buf(), space: made.id })
    }

    /// \[experimental\] The workspace's folder: start the [`Server`] on it.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// \[experimental\] The id of the space it was made with, the same as before; empty for one [`Workspace::open`]ed.
    pub fn space(&self) -> &str {
        &self.space
    }

    /// \[experimental\] The workspace in `dir`, the folder a [`Server`] starts on, to rename, archive and restore its
    /// spaces (specs/2026-12-18-access-per-space-in-workspace.md, Part 14). Reads and makes nothing.
    ///
    /// ```no_run
    /// let ws = lorefile::Workspace::open("acme-co/")?;
    /// ws.rename("client-globex", "Globex (EU)", "Dana")?;   // a suggestion a person accepts; its id and address stay
    /// ws.archive("client-initech", "Dana")?;                // hidden from everybody but the owner
    /// assert_eq!(ws.archived()?, ["client-initech"]);
    /// ws.restore("client-initech", "Dana")?;
    /// # Ok::<(), lorefile::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] for a folder that isn't there.
    pub fn open(dir: impl AsRef<std::path::Path>) -> Result<Workspace, Error> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        Ok(Workspace { dir: dir.to_path_buf(), space: String::new() })
    }

    /// \[experimental\] Rename the space `id` to `name`, by `by` (a person's name): queued as one suggestion a person
    /// accepts on the page, as every change to a space's files is, so it goes past no review. Its id and address
    /// stay, so links, tokens' lists, connections and AIs keep working; a space that declares no `namespace:` keeps its
    /// IRIs. The suggestion's id; `None` when it is called that already.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a space the folder doesn't hold, an archived one, a name that isn't one line of 1 to 60
    /// characters, a change the gate refuses, or when another space names this one in `uses:` by its old name.
    pub fn rename(&self, id: &str, name: &str, by: &str) -> Result<Option<String>, Error> {
        crate::workspace::rename(&self.dir, id, name, &format!("{} via library", by)).map_err(|message| Error::Refused { message })
    }

    /// \[experimental\] Delete an archived space for good, by `by`: its folder, and the history in it, leave the
    /// workspace, and its id may be used again. `confirm` is its id or its name, typed. A token's or a connection's
    /// list that named it shows it as gone. Production storage may keep a deleted copy for a while: that is your
    /// storage's setting, not Lorefile's.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a space that is not archived, a `confirm` that names another, or a space another space
    /// builds on.
    pub fn delete(&self, id: &str, confirm: &str, by: &str) -> Result<(), Error> {
        crate::workspace::delete(&self.dir, id, confirm, by).map(|_| ()).map_err(|message| Error::Refused { message })
    }

    /// \[experimental\] Archive the space `id`, by `by`: a running server hides it from everybody but the workspace's
    /// owner, read-only, from its next request. Nothing is deleted.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a space another space builds on (the message names them), one archived already, or
    /// one the folder doesn't hold.
    pub fn archive(&self, id: &str, by: &str) -> Result<(), Error> {
        crate::workspace::archive(&self.dir, id, by).map(|_| ()).map_err(|message| Error::Refused { message })
    }

    /// \[experimental\] Restore an archived space, by `by`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a space that is not archived.
    pub fn restore(&self, id: &str, by: &str) -> Result<(), Error> {
        crate::workspace::restore(&self.dir, id, by).map(|_| ()).map_err(|message| Error::Refused { message })
    }

    /// \[experimental\] The archived spaces, by id, oldest first.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when their list can't be read (then a server refuses everybody but the owner every space).
    pub fn archived(&self) -> Result<Vec<String>, Error> {
        crate::workspace::archived(&self.dir).map(|l| l.into_iter().map(|a| a.id).collect()).map_err(|message| Error::Io { message })
    }

    /// \[experimental\] Mark the space `id` internal (`on`), or take the mark off, by `by` (`lorefile space internal`):
    /// no customer key is made for an internal space or for a space that builds on one, and a key whose space comes to
    /// build on one is paused. People are not affected. Kept in the workspace's list of spaces, never in a space's
    /// files. A line in the team's log.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a space the folder doesn't hold, or one that is marked so already.
    pub fn set_internal(&self, id: &str, on: bool, by: &str) -> Result<(), Error> {
        crate::workspace::set_internal(&self.dir, id, on, by).map(|_| ()).map_err(|message| Error::Refused { message })
    }

    /// \[experimental\] The spaces marked internal, by id.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when their list can't be read.
    pub fn internal(&self) -> Result<Vec<String>, Error> {
        crate::workspace::internal(&self.dir).map_err(|message| Error::Io { message })
    }
}

#[cfg(feature = "serve")]
fn token_level(level: TokenLevel) -> crate::tokens::Level {
    match level {
        TokenLevel::Read => crate::tokens::Level::Read,
        TokenLevel::Propose => crate::tokens::Level::Propose,
        TokenLevel::Direct => crate::tokens::Level::Direct,
    }
}

#[cfg(feature = "serve")]
fn token_error(f: crate::tokens::Fail) -> Error {
    match f {
        crate::tokens::Fail::Refused(message) => Error::Refused { message },
        crate::tokens::Fail::Io(message) => Error::Io { message },
    }
}

/// \[experimental\] A running server: the one `lorefile serve` runs, in this process, on threads of
/// its own. Needs the `serve` feature.
///
/// Other AI apps reach the space over `/mcp` with [`Server::agent_token`]; the person reviews,
/// accepts and edits on the page at [`Server::login_url`]. The login token is the page's password:
/// whoever has it can accept, so show the link to the person and never give it to an agent.
/// Dropping a `Server` without [`Server::stop`] stops accepting and does not wait. It prints
/// nothing.
#[cfg(feature = "serve")]
pub struct Server {
    running: crate::serve::Running,
}

/// It never prints a token.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("addr", &self.running.addr).finish()
    }
}

#[cfg(feature = "serve")]
impl Server {
    /// \[experimental\] Start the server on `dir`: a space folder, or a folder of spaces, as
    /// `lorefile serve --dir`. It returns once the port is bound. Needs the `serve` feature.
    ///
    /// A sign-in file in `.lorefile/` that git holds (`auth.toml`, `tokens.json`, the OAuth files) is not
    /// used (0.4.8), since it may have come with the repository: new tokens are made and kept in the
    /// repository's git folder, under `lorefile/`. [`Server::login_url`] and [`Server::agent_token`]
    /// are the ones in use.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] for a folder that isn't there (it is not made); [`Error::Refused`],
    /// with the program's sentence, for a token the program refuses (characters it can't hold, an
    /// agent token under 16 characters, the two tokens the same), a `public_url` or return address
    /// it refuses, a login token under 16 characters on an address other than this machine's
    /// (`0.0.0.0`, a network address), OAuth with a login token under 32 characters, a
    /// [`ToolSet::Only`] that names no tool or one that isn't, or a space in `dir` that uses a
    /// pack this build left out (the `choose-packs` feature), with the sentence [`Space::load`]
    /// gives; a bucket that can't be reached, is not Lorefile's or holds another space than `dir`, with
    /// the program's sentence; a menu link ([`ServeOptions::menu`]) with an address that is not a path
    /// on the same site or an `https://` address (a path alone, for one that opens inside the page), a
    /// label it can't take, or more than 20 links (#112, #136); a replaced or hidden item
    /// ([`ServeOptions::replace_item`], [`ServeOptions::hide_item`]) the page doesn't have, or named
    /// twice (#137); an address [`ServeOptions::team_tools`] can't be allowed, or places of your own for
    /// it with no workspace named;
    /// [`Error::Io`] when the port can't be bound.
    pub fn start(dir: impl AsRef<std::path::Path>, options: &ServeOptions) -> Result<Server, Error> {
        let setup = setup_of(dir.as_ref(), options)?;
        #[cfg(feature = "team-tools")]
        if let Some(t) = &options.team_tools {
            crate::serve::team_tools_routes::fits(t, None).map_err(|message| Error::Refused { message })?;
        }
        let host = options.host.as_deref().unwrap_or("127.0.0.1");
        let running = crate::serve::start(setup, host, options.port).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
        Ok(Server { running })
    }

    /// \[experimental\] The address it listens on, with the real port.
    pub fn addr(&self) -> std::net::SocketAddr {
        self.running.addr
    }

    /// \[experimental\] The page's address: `http://127.0.0.1:53121/`.
    pub fn url(&self) -> String {
        let a = self.running.addr;
        let ip = match a.ip() {
            std::net::IpAddr::V4(v) if v.is_unspecified() => std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            std::net::IpAddr::V6(v) if v.is_unspecified() => std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        format!("http://{}/", std::net::SocketAddr::new(ip, a.port()))
    }

    /// \[experimental\] Where agents connect: `http://127.0.0.1:53121/mcp`, with
    /// `Authorization: Bearer` and [`Server::agent_token`].
    pub fn mcp_url(&self) -> String {
        format!("{}mcp", self.url())
    }

    /// \[experimental\] The page, signed in: it ends `?token=` and the login token, the page's
    /// password. Show it to the person; never give it to an agent.
    pub fn login_url(&self) -> String {
        format!("{}?token={}", self.url(), crate::serve::url_token(self.running.tokens().0.unwrap_or_default()))
    }

    /// \[experimental\] The agent token: what agents send to `/mcp`. It can't sign in to the page.
    pub fn agent_token(&self) -> &str {
        self.running.tokens().1.unwrap_or_default()
    }

    /// \[experimental\] Stop: accept nothing new, finish what is being answered (up to 30 seconds),
    /// then return.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] saying how many requests were still being answered after 30 seconds; the
    /// listener is closed either way.
    pub fn stop(self) -> Result<(), Error> {
        self.running.stop(std::time::Duration::from_secs(30)).map_err(|n| Error::Io { message: format!("{} request{} still being answered after 30 seconds; the server stopped listening", n, if n == 1 { " was" } else { "s were" }) })
    }
}

// lane D: host (#117)
/// \[experimental\] Many spaces answered in one process, with no port and no threads of each space's
/// own: your app hands it one HTTP request for one space and sends back the [`Reply`]. Make one for
/// the process. Needs the `serve` feature.
///
/// ```no_run
/// # fn main() -> Result<(), lorefile::Error> {
/// use lorefile::{Ask, Host, ServeOptions};
/// let spaces = Host::new(&ServeOptions::new().allow_edit(true));
/// let ask = Ask::new("GET", "/api/describe?name=Shift").header("Host", "lore.example.com").header("Authorization", "Bearer …");
/// let reply = spaces.answer("acme-sales", "/srv/spaces/acme-sales", None, ask)?;
/// assert_eq!(reply.status, 200);
/// # Ok(()) }
/// ```
///
/// The page, its API and `/mcp` answer as a [`Server`] started on the same folder with the same
/// options answers, with [`ServeOptions::mcp_streams`] off: `GET /mcp` opens no notification stream
/// (one would hold a thread for as long as it is open) and says 405. An app whose requests for one
/// space may reach several processes also turns [`ServeOptions::mcp_sessions`] off. A space opens on its first request, with [`Server::start`]'s steps and
/// errors, and stays open; once more than [`Host::most_open`] are open, the least used close.
/// [`Host::close`] closes one. Requests are answered on the host's own threads, at most 16 at once;
/// [`Host::answer`] waits for its reply.
///
/// The options' `host` and `port` are not used, and neither is `bucket`: each space names its own. A
/// login token or an agent token set in the options is every space's; without one each space makes
/// and keeps its own, as a server does. A login token shorter than 16 characters is refused, as on an
/// address other machines can reach.
#[cfg(feature = "serve")]
pub struct Host {
    spaces: std::sync::Arc<crate::host::Spaces>,
}

/// It never prints a token.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host").field("open", &self.spaces.open_count()).field("most_open", &self.spaces.most_open()).finish()
    }
}

#[cfg(feature = "serve")]
impl Host {
    /// \[experimental\] A host whose spaces run with `options`. Nothing opens until a request comes.
    pub fn new(options: &ServeOptions) -> Host {
        Host { spaces: std::sync::Arc::new(crate::host::Spaces::new(options.clone())) }
    }

    /// \[experimental\] Keep at most `n` spaces open (256 unless set; at least 1). Opening one more
    /// closes the least used that is answering nothing; one still answering stays open meanwhile.
    pub fn most_open(self, n: usize) -> Host {
        self.spaces.set_most_open(n);
        self
    }

    /// \[experimental\] Answer `ask` for the space your app calls `space`, kept in the folder `dir`,
    /// and in the bucket at `address` (`gs://restaurant/hr`) when it has one. The space opens first
    /// when it isn't open: as [`Server::start`] opens it, which fills an empty folder from the
    /// bucket. Every answer Lorefile gives is `Ok`, a 401 or a 404 too, and a 503 when the host's
    /// threads are all taken and others wait already, or none was free for 30 seconds.
    ///
    /// The host answers for whatever space your app names: your app checks that whoever sends `ask`
    /// may use `space`, before it calls `answer`, or in [`ServeOptions::identify`], which sees it as
    /// [`HostRequest::space`]. Who comes in, and whether, is worked out on one of the host's threads;
    /// the body is read on this thread, so a slow sender holds up nobody else; the answer is worked
    /// out on one of the host's threads again.
    ///
    /// # Errors
    ///
    /// When the space can't open, what [`Server::start`] would return for it ([`Error::NotFound`]
    /// for a folder that isn't there and no bucket, [`Error::Refused`] for a bucket that can't be
    /// reached, …); [`Error::Refused`] for a login token under 16 characters, for a space that is
    /// open from another folder or bucket (close it first), or for an `ask` whose method or a header
    /// HTTP can't carry; [`Error::Io`] when Lorefile failed while it answered (the space stays open).
    pub fn answer(&self, space: &str, dir: impl AsRef<std::path::Path>, address: Option<&str>, ask: Ask) -> Result<Reply, Error> {
        self.spaces.answer(space, dir.as_ref(), address, ask)
    }

    /// \[experimental\] Close `space`, once the requests it is answering are done: its memory and the
    /// file it holds open are let go. Its next request opens it again from its folder and bucket.
    /// A space that isn't open is closed already.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] saying how many requests it was still answering after 30 seconds: it stays open.
    /// A request for it while it closes waits, and then opens it anew.
    pub fn close(&self, space: &str) -> Result<(), Error> {
        self.spaces.close(space)
    }

    /// \[experimental\] How many spaces are open now.
    pub fn open_spaces(&self) -> usize {
        self.spaces.open_count()
    }
}

/// \[experimental\] One HTTP request for [`Host::answer`]: its method, its target (the path and
/// the query: `/api/describe?name=Shift`), its headers, where it came from and its body. Needs the
/// `serve` feature.
#[cfg(feature = "serve")]
pub struct Ask {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) peer: Option<std::net::IpAddr>,
    pub(crate) body: Option<(Option<u64>, Box<dyn std::io::Read + Send>)>,
}

/// It prints the path and the headers' names: never a value or the query, which may hold a token.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Ask").field("method", &self.method).field("path", &self.target.split('?').next().unwrap_or_default()).field("headers", &names).field("peer", &self.peer).field("body", &self.body.as_ref().map(|(n, _)| *n)).finish()
    }
}

#[cfg(feature = "serve")]
impl Ask {
    /// \[experimental\] A request with no header and no body: `Ask::new("GET", "/")`.
    pub fn new(method: &str, target: &str) -> Ask {
        Ask { method: method.to_string(), target: target.to_string(), headers: Vec::new(), peer: None, body: None }
    }

    /// \[experimental\] One header, as the request carried it; add each in turn. Lorefile reads
    /// them as a server reads its connection's: `Host`, `Cookie`, `Authorization`, `Origin`,
    /// `Content-Type`, `Accept`, `Mcp-Session-Id`, the forwarded ones.
    pub fn header(mut self, name: &str, value: &str) -> Ask {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// \[experimental\] The address the request came from, as a server sees its connection's (a
    /// proxy on the same machine forwards its own). Without one, there is none: `X-Forwarded-For` is
    /// not believed, and every request without one counts as the same sender for OAuth's sign-up
    /// limit.
    pub fn peer(mut self, ip: std::net::IpAddr) -> Ask {
        self.peer = Some(ip);
        self
    }

    /// \[experimental\] The body, and its length when the request says it (`Content-Length`).
    /// Lorefile reads it only once the request is let in, and no more than its limit and one byte
    /// ([`ServeOptions::max_upload_mb`]; 4 MB, 12 MB for `/mcp` unless set): a longer one is refused
    /// with 413, as a server refuses it.
    pub fn body(mut self, length: Option<u64>, body: impl std::io::Read + Send + 'static) -> Ask {
        self.body = Some((length, Box::new(body)));
        self
    }
}

/// \[experimental\] What [`Host::answer`] gives: the status, Lorefile's own headers and the body.
/// Your app's server adds what a server adds (`Content-Length`, `Date`). Needs the `serve` feature.
#[cfg(feature = "serve")]
pub struct Reply {
    /// \[experimental\] The status: `200`, `401`, `413`, …
    pub status: u16,
    /// \[experimental\] Each header as Lorefile set it, in order: `Content-Type`, `Set-Cookie`,
    /// `Cache-Control`, …
    pub headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

/// It prints the status, the headers' names and the body's length: never a cookie.
#[cfg(feature = "serve")]
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Reply").field("status", &self.status).field("headers", &names).field("body_length", &self.body.len()).finish()
    }
}

#[cfg(feature = "serve")]
impl Reply {
    /// \[experimental\] The body's length, when it is known before it is read (today, always).
    pub fn body_length(&self) -> Option<u64> {
        Some(self.body.len() as u64)
    }

    /// \[experimental\] The body, to copy into your app's answer. Today it is whole in memory; a
    /// later version may read a long one (an export) as it is made.
    pub fn into_reader(self) -> impl std::io::Read + Send {
        std::io::Cursor::new(self.body)
    }
}

// lane D: host (#117)
#[cfg(feature = "serve")]
impl ServeOptions {
    /// The options one of a host's spaces opens with: its own bucket, or none.
    pub(crate) fn for_space(&self, address: Option<&str>) -> ServeOptions {
        ServeOptions { bucket: address.map(str::to_string), ..self.clone() }
    }

    /// The login token the app gave, if it gave one.
    pub(crate) fn given_login_token(&self) -> Option<&str> {
        self.login_token.as_deref()
    }

    /// A connection to the bucket with the pass the app lends, if it lends one (#115): a server makes its
    /// own, and a host one for all its spaces.
    pub(crate) fn bucket_opening(&self) -> crate::bucket::Opening {
        crate::bucket::Opening::new(self.bucket_pass.clone())
    }
}

/// What a space runs with, worked out from `dir` and `options` with `Server::start`'s checks, in
/// their order: what `Server` starts, and what a host opens a space with.
#[cfg(feature = "serve")]
pub(crate) fn setup_of(dir: &std::path::Path, options: &ServeOptions) -> Result<crate::serve::Setup, Error> {
    // a server's own connection to its bucket, with the pass the app lends (#115)
    setup_opening(dir, options, &|dir, address| crate::bucket::Home::open_with(dir, address, &options.bucket_opening()))
}

/// `setup_of`, with the bucket's working copy opened by `open_home`: a host opens all its spaces' alike.
#[cfg(feature = "serve")]
pub(crate) fn setup_opening(dir: &std::path::Path, options: &ServeOptions, open_home: &dyn Fn(&std::path::Path, &str) -> Result<crate::bucket::Home, String>) -> Result<crate::serve::Setup, Error> {
    if !dir.is_dir() && options.bucket.is_none() {
        return Err(Error::NotFound { dir: dir.to_path_buf() });
    }
    let tools = options.tools.internal()?;
    let refused = |message: String| Error::Refused { message };
    // lane A: page
    let menu = crate::serve::menu_links(&options.menu).map_err(refused)?;
    let items = crate::serve::page_items(&options.items).map_err(refused)?;
    // lane E: the largest upload (#128), refused before anything is opened
    let uploads = crate::serve::Uploads::of_mb(options.max_upload_mb).map_err(|e| refused(e.replace("the largest upload", "max_upload_mb")))?;
    // the memory people's views may take, the process's (0.4.24)
    if let Some(mb) = options.view_memory_mb {
        crate::mine::set_view_memory_mb(mb);
    }
    // the folder and its bucket made one, before anything looks at the folder (#110)
    let home = match &options.bucket {
        Some(address) => Some(open_home(dir, address).map_err(refused)?),
        None => crate::bucket::refuse_elsewhere(dir).map(|_| None).map_err(refused)?,
    };
    let public_url = options.public_url.as_deref().map(crate::oauth::pin).transpose().map_err(refused)?;
    let redirects = options.redirects.iter().map(|u| crate::oauth::extra_redirect(u)).collect::<Result<Vec<_>, _>>().map_err(refused)?;
    let login = crate::serve::resolve_login_given(dir, options.login_token.clone(), options.agent_token.clone()).map_err(|e| refused(format!("{:#}", e)))?;
    if options.oauth && login.token.as_deref().is_some_and(|t| t.len() < crate::oauth::MIN_LOGIN) {
        return Err(refused(format!("OAuth is off: the login token is shorter than {} characters, too easy to guess on an approval page the internet can reach (`openssl rand -base64 32` makes a good one)", crate::oauth::MIN_LOGIN)));
    }
    let host = options.host.as_deref().unwrap_or("127.0.0.1");
    // the program warns about a short login token on stderr; the library prints nothing, so on
    // an address other machines can reach it refuses one instead (review sec S3)
    let short = login.token.as_deref().map(|t| t.chars().count()).filter(|n| *n < crate::serve::MIN_AGENT_TOKEN);
    if let (Some(n), false) = (short, crate::serve::is_loopback(host)) {
        return Err(refused(format!("the login token is {} characters, and on {}, an address other machines can reach, it must be at least {} so nobody can guess the page's password (`openssl rand -base64 32` makes a good one)", n, host, crate::serve::MIN_AGENT_TOKEN)));
    }
    let mut reg = crate::spaces::Registry::discover(dir, false, true).map_err(|e| Error::Io { message: format!("{:#}", e) })?;
    // a space is never read without a pack it uses (#33): a space here that uses one this
    // build left out stops the start, as `Space::load` refuses it
    let ids: Vec<String> = reg.spaces.keys().cloned().collect();
    for id in ids {
        if let Some(e) = reg.get(&id).ok().and_then(|l| pack_left_out(&l)) {
            return Err(e);
        }
    }
    let edit = crate::edit::EditConfig { allow: options.allow_edit, commit: false, policy: crate::edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false };
    let flags = crate::serve::OAuthFlags { off: !options.oauth, public_url, redirects, require_review: options.require_review, suggestions_wait: options.suggestions_wait };
    // your app's sign-in, asked first about each request to /mcp (#73)
    let identify = options.identify.clone().map(|hook| -> crate::serve::Identify {
        Arc::new(move |ask: &crate::serve::HostAsk| {
            let req = HostRequest { ask, asked: std::cell::RefCell::new(Vec::new()) };
            hook(&req).map(HostCaller::grant)
        })
    });
    Ok(crate::serve::Setup {
        flags,
        tools,
        examples: false,
        identify,
        events: options.events.clone().map(|sink| crate::events::Hook { sink, private: options.events_private }),
        home,
        // lane A: page
        menu,
        items,
        // lane B: rule functions
        functions: options.functions.clone(),
        // lane C: bucket
        // lane E: mcp
        mcp: crate::serve::McpHttp { sessions: !options.no_mcp_sessions, streams: !options.no_mcp_streams },
        uploads,
        // lane D: host
        usage: !options.no_usage,
        #[cfg(feature = "team-tools")]
        team_tools: options.team_tools.clone(),
        ..crate::serve::Setup::new(reg, edit, login)
    })
}

/// \[experimental\] What an [`McpSession`]'s client may do. Needs no feature.
#[derive(Debug, Clone, Default)]
pub struct McpOptions {
    allow_private: bool,
    read_only: bool,
    tools: ToolSet,
    acts_as: Option<String>,
    events: Option<crate::events::Hook>,
    events_private: bool,
}

impl McpOptions {
    /// \[experimental\] The defaults: the client may suggest (always queued for a person), and is
    /// answered without private definitions.
    pub fn new() -> McpOptions {
        McpOptions::default()
    }

    /// \[experimental\] The client may pass `include_private: true` and see private definitions.
    pub fn allow_private(mut self) -> McpOptions {
        self.allow_private = true;
        self
    }

    /// \[experimental\] No propose tool is listed or taken: the client only reads and checks.
    pub fn read_only(mut self) -> McpOptions {
        self.read_only = true;
        self
    }

    /// \[experimental\] The tools the client is offered (default [`ToolSet::All`]), as `lorefile mcp
    /// --tools`: a tool left out is refused by name when called. [`McpOptions::read_only`] still
    /// leaves out the propose tools.
    pub fn tools(mut self, set: ToolSet) -> McpOptions {
        self.tools = set;
        self
    }

    /// \[experimental\] The caller every check of this session carries, as `lorefile mcp --as`: an
    /// action's `may_be_called_by` is answered for this name, `known_by: connection`, and a
    /// `caller` the client passes is ignored with a note. Set it from your app's settings, never
    /// from what the client says. [`McpSession::open`] refuses a name `--as` refuses.
    pub fn acts_as(mut self, name: &str) -> McpOptions {
        self.acts_as = Some(name.to_string());
        self
    }

    /// \[experimental\] Tell `f` each [`Event`] the session's messages cause (#74): a proposal its
    /// client queued, a check, and a change to the space's files made outside the session. `f`
    /// runs on the thread that called [`McpSession::handle`] (or [`McpSession::run`], after each
    /// reply is written), once the reply is built, never while Lorefile holds a lock.
    pub fn on_event(mut self, f: Arc<dyn Fn(&Event) + Send + Sync>) -> McpOptions {
        self.events = Some(crate::events::Hook { sink: f, private: false });
        self
    }

    /// \[experimental\] The session's events ([`McpOptions::on_event`]) carry private definitions'
    /// names and words (default off: an event reads the space as a caller who may not see them
    /// reads it, whatever [`McpOptions::allow_private`] lets the client see).
    pub fn events_private(mut self) -> McpOptions {
        self.events_private = true;
        self
    }
}

/// \[experimental\] One MCP client's conversation with one space, answered in your process: the
/// tools `lorefile mcp` answers, over any reader and writer, with no port and no thread. Needs no
/// feature.
///
/// What the client suggests is always queued for a person (nothing is written and no git runs
/// that writes), and private definitions are held back unless [`McpOptions::allow_private`].
/// As over `lorefile mcp`'s stdio, the first tool answer after the space's files changed outside
/// the session carries a note saying so, as a second `content` item.
/// [`McpSession::run`] makes your program a helper command an MCP client starts, as `lorefile
/// mcp` is. `handle` has no access check of its own: behind a port of yours, the token, Host and
/// Origin checks are yours to write, so start a `Server` (the `serve` feature) instead.
pub struct McpSession {
    dir: std::path::PathBuf,
    reg: std::sync::Mutex<crate::spaces::Registry>,
    only: String,
    options: McpOptions,
    /// The tools offered, read from the options at `open`.
    tools: crate::mcp::ToolSet,
    /// The caller every check carries ([`McpOptions::acts_as`]), checked at `open`.
    connection: Option<String>,
    /// The client's name from `initialize`, and so the author of what it suggests.
    client: Option<String>,
    via: String,
    /// #39's "files changed" flag, kept across calls as stdio keeps it for its one client:
    /// `Some(true)` once a call found the space changed outside, until an answer said so.
    changed: Option<bool>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession").field("space", &self.only).field("options", &self.options).field("client", &self.client).finish()
    }
}

impl McpSession {
    /// \[experimental\] Open a session on one space folder (the one holding `ontology.yaml`).
    ///
    /// # Errors
    ///
    /// What [`Space::load`] refuses: [`Error::NotFound`] when the folder holds no `ontology.yaml`
    /// (nothing is made), [`Error::NewerFormat`], [`Error::Io`], and [`Error::Refused`] for a
    /// space that uses a pack this build left out (the `choose-packs` feature). Also
    /// [`Error::Refused`], with the program's sentence, for an [`McpOptions::acts_as`] name `lorefile
    /// mcp --as` refuses (empty, `nobody`, an address, over 60 characters, or other characters
    /// than letters, digits, spaces and `. - ' _ & /`) and a [`ToolSet::Only`] that names no tool
    /// or one that isn't.
    pub fn open(dir: impl AsRef<std::path::Path>, options: &McpOptions) -> Result<McpSession, Error> {
        let dir = dir.as_ref();
        let tools = options.tools.internal()?;
        let connection = options.acts_as.as_deref().map(bound_caller).transpose()?;
        if !dir.join("ontology.yaml").is_file() && !dir.join("ontology.yml").is_file() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        let io = |e: anyhow::Error| Error::Io { message: format!("{:#}", e) };
        let mut reg = crate::spaces::Registry::discover(dir, false, false).map_err(io)?;
        let only = reg.resolve(None).map_err(|message| Error::Refused { message })?;
        let loaded = reg.get(&only).map_err(io)?;
        if let Some(e) = refusal_of(&loaded) {
            return Err(e);
        }
        Ok(McpSession { dir: dir.to_path_buf(), reg: std::sync::Mutex::new(reg), only, options: options.clone(), tools, connection, client: None, via: crate::mcp::VIA.to_string(), changed: Some(false) })
    }

    /// A hub on this session's space: edits off, this space only, not a guest, no link, inside an
    /// app, with the options' tools and caller.
    fn hub(&self) -> crate::mcp::Hub<'_> {
        let kept = crate::bucket::kept_in(&self.dir).is_some();
        crate::mcp::Hub {
            reg: &self.reg,
            edit: crate::edit::EditConfig::default(),
            only: Some(self.only.clone()),
            can_propose: !self.options.read_only && !kept,
            read_only: if kept { crate::bucket::ONLY_READS } else { crate::mcp::EMBEDDED_READ_ONLY },
            tools: self.tools.clone(),
            tools_by: "this session was opened with",
            via: self.via.clone(),
            guest: false,
            link_base: None,
            client: self.client.clone(),
            // a bound caller is `connection` only: `unnamed` would refuse every `caller` outright
            connection: self.connection.clone(),
            unnamed: None,
            verified: None,
            spaces: None,
            may_private: self.options.allow_private,
            // the library loads no built-in example
            show_examples: false,
            embedded: true,
            max_bundle: crate::bundle::MAX_BYTES,
            changed: self.changed,
            seen: None,
            // inside an app: no branch of a person, no card (no page address)
            mine: None,
            cards: false,
            // access per space is the server's: a session holds no person
            roles: None,
            customer: false,
            about: crate::mcp::AboutSpaces::none(),
        }
    }

    /// Its one space is named by the id it was opened with.
    fn namer(&self) -> crate::events::Namer {
        let only = self.only.clone();
        Arc::new(move |_: &std::path::Path| Some(only.clone()))
    }

    /// \[experimental\] One JSON-RPC message (or a batch) in, the reply out, as HTTP `/mcp` answers a
    /// body; `None` for a notification (or a batch of them).
    pub fn handle(&mut self, message: &str) -> Option<String> {
        let msg: Json = match serde_json::from_str(message) {
            Ok(m) => m,
            Err(e) => return Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {}", e) } }).to_string()),
        };
        let hook = self.options.events.clone().map(|h| crate::events::Hook { private: self.options.events_private, ..h });
        let namer = self.namer();
        let (reply, client, via, changed) = crate::events::scoped(hook.as_ref(), Some(namer), || {
            let mut hub = self.hub();
            let reply = hub.handle_body(&msg);
            (reply, hub.client.clone(), hub.via.clone(), hub.changed)
        });
        self.client = client;
        self.via = via;
        self.changed = changed;
        reply.map(|r| r.to_string())
    }

    /// \[experimental\] One message per line until the reader ends, each reply on its own line, as
    /// `lorefile mcp` does on stdin and stdout. `Ok(())` when the reader ends.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the writer fails.
    pub fn run(&mut self, reader: impl std::io::BufRead, writer: impl std::io::Write) -> Result<(), Error> {
        let hook = self.options.events.clone().map(|h| crate::events::Hook { private: self.options.events_private, ..h });
        let namer = self.namer();
        // each reply's events are told once it is written (`serve_lines` flushes them)
        let (done, client, via, changed) = crate::events::scoped(hook.as_ref(), Some(namer), || {
            let mut hub = self.hub();
            let done = crate::mcp::serve_lines(&mut hub, reader, writer);
            (done, hub.client.clone(), hub.via.clone(), hub.changed)
        });
        self.client = client;
        self.via = via;
        self.changed = changed;
        done.map_err(|e| Error::Io { message: e.to_string() })
    }
}

/// What a space refuses to be read for, the same for [`Space::load`] and [`McpSession::open`]: a
/// newer format, or a pack this build left out.
fn refusal_of(loaded: &crate::spaces::Loaded) -> Option<Error> {
    if let Some(message) = loaded.ont.newer_refusal() {
        return Some(Error::NewerFormat { message });
    }
    pack_left_out(loaded)
}

/// A pack this build left out (the `choose-packs` feature, #33): its guardrails would be missing,
/// so the space is not read, by `Space::load`, `McpSession::open` or `Server::start` alike.
fn pack_left_out(loaded: &crate::spaces::Loaded) -> Option<Error> {
    let p = loaded.ont.load_problems.iter().find(|p| p.contains(crate::compose::PACK_LEFT_OUT))?;
    let message = p.find("`uses: ").map(|i| p[i..].to_string()).unwrap_or_else(|| p.clone());
    Some(Error::Refused { message })
}

// ---------------------------------------------------------------------------------------------
// A space kept in a store other than a folder (#72, experimental)
// ---------------------------------------------------------------------------------------------

/// \[experimental\] Where a space's files are kept when they are not a folder on this computer
/// (#72): your app's database, an object store, memory. [`Space::open`] reads a space through it
/// and answers as [`Space::load`] answers for a folder holding the same files.
///
/// A store holds the space's YAML files as a folder would: the format stays YAML, file by file,
/// under their paths inside the space (`types/order.yaml`). It also says a change token for the
/// whole space ([`Store::version`]) and keeps what Lorefile keeps beside the files: proposals, the
/// activity log and its locks ([`Store::state`]).
///
/// Lorefile reads through it, and writes a space file only through [`Store::commit`], with a
/// [`Commit`] the save gate made: the change compiled again on today's files, refused if the space
/// would have an error, handed over as one change, and recorded. Nothing else writes a file of the
/// store. An agent's proposal goes to [`StateStore::put_proposal`], never into a file.
///
/// What a folder does that a store doesn't: branches and drafts (a proposal waits without a branch,
/// and an accept writes without a merge); `uses: {space: ..}`, which reads a folder beside the space
/// (a space in a store uses packs only), and a rule's reference to another space (`defined("acme:..")`
/// finds only the space itself); Push, Pull and the Share address. Rows in files (csv,
/// parquet, duckdb) are read from [`Store::rows`] when the store names a folder for them.
///
/// Each method is called on the thread of the [`Space`] call that needs it. A method that fails
/// fails that call, in its own words, and nothing is written after it: a read that failed is never
/// taken for a file that isn't there, so return `Ok(None)` only when there is none. Two failures
/// don't fail the call: an activity line that could not be added is let go, and once a commit is
/// in, a failure to keep the accepted proposal's record is said in [`Accepted::notes`].
///
/// The words of an error your store returns are passed on as written, in the [`Error`] the call
/// gives your app: leave a connection string or a password out of them.
///
/// ```
/// use lorefile::{Inputs, MemoryStore, Space, Verdict};
/// use std::sync::Arc;
/// // the files of examples/ecommerce, held in memory: your app's store reads them from its own place
/// let store = MemoryStore::from_folder(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce"))?;
/// let space = Space::open(Arc::new(store))?;
/// let order = serde_json::json!({ "order_id": "O-9", "status": "delivered", "total_usd": 50.0, "is_first_order": true });
/// assert_eq!(space.check("cancel_order", &Inputs::new().set("order", order))?.verdict, Verdict::Fail);
/// # Ok::<(), lorefile::Error>(())
/// ```
pub trait Store: std::any::Any + Send + Sync {
    /// The text of one file of the space, by its path inside the space (`types/order.yaml`, `/`
    /// between folders); `Ok(None)` when there is none. Lorefile asks only for paths it was given
    /// by [`Store::list`] or that a save writes: never one with `..`, a hidden part, or a start at
    /// the top of a disk.
    fn read(&self, path: &str) -> Result<Option<String>, Error>;
    /// Every file of the space, `ontology.yaml` too, by its path inside it (`types/order.yaml`).
    /// Lorefile reads the YAML ones (`.yaml`, `.yml`) as it walks a folder: none under a folder named
    /// `data` or `target` or a hidden one. A YAML file listed any other way (`/types/order.yaml`, with
    /// a backslash or `..`), or a manifest [`Store::read`] gives and the list leaves out, fails the
    /// load with a sentence that names it: a space is never read without one of its files.
    fn list(&self) -> Result<Vec<String>, Error>;
    /// A change token for the whole space, in your store's own words (a row version, a counter, a
    /// hash): it differs as soon as any file does. Lorefile compares it and never reads it.
    fn version(&self) -> Result<Rev, Error>;
    /// Write one change made by the save gate, whole or not at all, and say the space's new
    /// version. Only when the space is still at [`Commit::expect`]: if it moved since, write
    /// nothing and return [`Error::Conflict`] (compare and swap). How the store keeps two writers
    /// apart is its own; Lorefile turns the conflict into the page's "the space changed while you
    /// were looking" refusal, with nothing written.
    fn commit(&self, change: &Commit) -> Result<Rev, Error>;
    /// The space's past changes, newest first, at most `limit`; with `path`, only those that
    /// changed that file. None by default: a store need keep no history.
    fn history(&self, path: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        let _ = (path, limit);
        Ok(Vec::new())
    }
    /// What Lorefile keeps beside the files: proposals, the activity log, locks.
    fn state(&self) -> &dyn StateStore;
    /// A folder on this computer that holds the space's row files (its `data/` folder, and the
    /// paths its sources name), when your app keeps them in one. None by default: a check reads
    /// the rows its inputs and the YAML carry, and a source's files read as missing, as on a
    /// computer that doesn't have them.
    ///
    /// Give each space a folder of its own. A space's sources may name any file inside this folder,
    /// so one folder for several customers lets one customer's source read another's rows.
    fn rows(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// \[experimental\] What Lorefile keeps beside a store's files ([`Store::state`]), as it keeps a
/// folder's `.lorefile/`: proposals, each a JSON text under its id; the activity log, one JSON line
/// per entry; and named locks. Lorefile writes a proposal here when an agent proposes, and a line
/// when something happens; never a space file.
pub trait StateStore: Send + Sync {
    /// Every proposal's JSON text, in any order.
    fn proposals(&self) -> Result<Vec<String>, Error>;
    /// One proposal's JSON text; `Ok(None)` when there is none of that id.
    fn proposal(&self, id: &str) -> Result<Option<String>, Error>;
    /// Keep a proposal's JSON text under its id, replacing what was there. With `new`, only when
    /// there is none of that id yet: else [`Error::Conflict`], and Lorefile tries the next id (two
    /// agents proposing in the same second each keep their own).
    fn put_proposal(&self, id: &str, json: &str, new: bool) -> Result<(), Error>;
    /// Add one line to the activity log.
    fn append_activity(&self, line: &str) -> Result<(), Error>;
    /// The last `limit` lines of the activity log, oldest first.
    fn activity(&self, limit: usize) -> Result<Vec<String>, Error>;
    /// Take the lock of this name (`decide`, around a person's decision on a proposal; `trust`,
    /// around a save), waiting while another holder has it, and release it when the guard drops.
    /// An error when it can't be had in fair time (Lorefile's own wait is 15 seconds): the call is
    /// refused with it.
    fn lock(&self, name: &str) -> Result<LockGuard, Error>;
    /// The past changes the space brought along when it was loaded from a file (`lorefile import
    /// --from`) or copied ([`Space::copy_to`]), newest first (#99). A list to read, apart from
    /// [`Store::history`] and the activity log: its entries have no id, nothing can be undone, and
    /// they prove nothing, since whoever wrote the file could type them. None by default.
    fn earlier(&self) -> Result<Vec<HistoryEntry>, Error> {
        Ok(Vec::new())
    }
    /// Keep that list, replacing what was there: [`Space::copy_to`] hands it over once, after the
    /// files and the proposals. By default it is kept nowhere, and a copy goes without it.
    fn put_earlier(&self, changes: &[HistoryEntry]) -> Result<(), Error> {
        let _ = changes;
        Ok(())
    }
}

/// \[experimental\] A store's change token for the whole space ([`Store::version`]): compared,
/// never read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Rev(String);

impl Rev {
    /// \[experimental\] A token in your store's own words: a row version, a counter, a hash.
    pub fn new(token: impl Into<String>) -> Rev {
        Rev(token.into())
    }

    /// \[experimental\] The token, as given.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// \[experimental\] One change for [`Store::commit`], made by the save gate: the files it writes
/// (`None` removes one), who made it and why, and the version of the space it was compiled on.
/// Only Lorefile makes one, once the change compiled on today's files with no error: a `Commit` in
/// hand is a change that passed the gate.
#[derive(Debug, Clone)]
pub struct Commit {
    files: Vec<(String, Option<String>)>,
    author: String,
    accepted_by: Option<String>,
    summary: String,
    message: String,
    at: String,
    expect: Rev,
}

impl Commit {
    /// One made by the save gate (`edit::apply_files`), and only there.
    pub(crate) fn made(files: Vec<(String, Option<String>)>, author: &str, accepted_by: Option<&str>, summary: String, message: String, expect: Rev) -> Commit {
        Commit { files, author: author.to_string(), accepted_by: accepted_by.map(str::to_string), summary, message, at: crate::proposals::now(), expect }
    }

    /// \[experimental\] The files, by their paths inside the space, each with its new text, or
    /// `None` to remove it. Write them all or none.
    pub fn files(&self) -> &[(String, Option<String>)] {
        &self.files
    }

    /// \[experimental\] Who made the change, as a folder's commit names its author: the agent that
    /// proposed it (`agent via library (shop-assistant)`), or the person who saved it.
    pub fn author(&self) -> &str {
        &self.author
    }

    /// \[experimental\] The person who accepted an agent's proposal (`Sam via library`), as a
    /// folder's commit names its committer; `None` for a change nobody had to accept.
    pub fn accepted_by(&self) -> Option<&str> {
        self.accepted_by.as_deref()
    }

    /// \[experimental\] The change in one sentence: a folder's commit subject.
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// \[experimental\] The whole message a folder's commit would carry: the summary, then the
    /// reason after a blank line.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// \[experimental\] When it was made, in RFC 3339 (UTC).
    pub fn at(&self) -> &str {
        &self.at
    }

    /// \[experimental\] The version of the space the change was compiled on: write only if the
    /// store is still at it.
    pub fn expect(&self) -> &Rev {
        &self.expect
    }
}

/// \[experimental\] One past change of a space ([`Space::history`], [`Store::history`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HistoryEntry {
    /// \[experimental\] The change's id in the store (a folder's: the commit's short id).
    pub id: String,
    /// \[experimental\] When, in RFC 3339.
    pub at: String,
    /// \[experimental\] Who made it.
    pub author: String,
    /// \[experimental\] The change in one sentence.
    pub summary: String,
    /// \[experimental\] The files it changed, by their paths inside the space.
    pub files: Vec<String>,
}

impl HistoryEntry {
    /// \[experimental\] One entry, for a [`Store::history`] of your own.
    pub fn new(id: &str, at: &str, author: &str, summary: &str, files: Vec<String>) -> HistoryEntry {
        HistoryEntry { id: id.to_string(), at: at.to_string(), author: author.to_string(), summary: summary.to_string(), files }
    }
}

/// \[experimental\] A lock a [`StateStore`] gave ([`StateStore::lock`]): released when it drops.
pub struct LockGuard {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl LockGuard {
    /// \[experimental\] A guard that runs `release` once, when it drops.
    pub fn new(release: impl FnOnce() + Send + 'static) -> LockGuard {
        LockGuard { release: Some(Box::new(release)) }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        if let Some(r) = self.release.take() {
            r();
        }
    }
}

impl std::fmt::Debug for LockGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LockGuard").finish_non_exhaustive()
    }
}

/// \[experimental\] A space folder as a [`Store`] (#72): its YAML files, its git history when the
/// folder is its own repository, and its `.lorefile/` (proposals, the activity log, lock files).
///
/// [`Space::open`] on a `FolderStore` is [`Space::load`] on its folder, the same code: nothing
/// changes for a folder. Its methods are there for an app that moves a space between stores
/// ([`Space::copy_to`]) or wraps a folder in a store of its own.
#[derive(Debug, Clone)]
pub struct FolderStore {
    dir: std::path::PathBuf,
}

impl FolderStore {
    /// \[experimental\] The store of the space folder `dir` (the one that holds, or will hold,
    /// `ontology.yaml`).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `dir` is not a folder.
    pub fn new(dir: impl AsRef<std::path::Path>) -> Result<FolderStore, Error> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Err(Error::Io { message: format!("{} is not a folder", dir.display()) });
        }
        Ok(FolderStore { dir: dir.to_path_buf() })
    }

    /// \[experimental\] The folder.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }
}

impl Store for FolderStore {
    fn read(&self, path: &str) -> Result<Option<String>, Error> {
        crate::store::folder::read(&self.dir, path)
    }
    fn list(&self) -> Result<Vec<String>, Error> {
        crate::store::folder::list(&self.dir)
    }
    fn version(&self) -> Result<Rev, Error> {
        crate::store::folder::version(&self.dir)
    }
    fn commit(&self, change: &Commit) -> Result<Rev, Error> {
        crate::store::folder::commit(&self.dir, change)
    }
    fn history(&self, path: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        crate::store::folder::history(&self.dir, path, limit)
    }
    fn state(&self) -> &dyn StateStore {
        self
    }
    fn rows(&self) -> Option<std::path::PathBuf> {
        Some(self.dir.clone())
    }
}

impl StateStore for FolderStore {
    fn proposals(&self) -> Result<Vec<String>, Error> {
        crate::store::folder::proposals(&self.dir)
    }
    fn proposal(&self, id: &str) -> Result<Option<String>, Error> {
        crate::store::folder::proposal(&self.dir, id)
    }
    fn put_proposal(&self, id: &str, json: &str, new: bool) -> Result<(), Error> {
        crate::store::folder::put_proposal(&self.dir, id, json, new)
    }
    fn append_activity(&self, line: &str) -> Result<(), Error> {
        crate::store::folder::append_activity(&self.dir, line)
    }
    fn activity(&self, limit: usize) -> Result<Vec<String>, Error> {
        crate::store::folder::activity(&self.dir, limit)
    }
    fn lock(&self, name: &str) -> Result<LockGuard, Error> {
        crate::store::folder::lock(&self.dir, name)
    }
    fn earlier(&self) -> Result<Vec<HistoryEntry>, Error> {
        crate::store::folder::earlier(&self.dir)
    }
    fn put_earlier(&self, changes: &[HistoryEntry]) -> Result<(), Error> {
        crate::store::folder::put_earlier(&self.dir, changes)
    }
}

/// \[experimental\] A space kept in memory (#72): for tests, and as the smallest [`Store`] to read
/// before writing your own. Its files are the ones given to it ([`MemoryStore::with_file`],
/// [`MemoryStore::from_folder`]); after that, only Lorefile's save gate changes them, one commit at
/// a time, each kept in its history. Its proposals, activity and locks are in memory too.
#[derive(Debug, Default)]
pub struct MemoryStore {
    inner: std::sync::Mutex<crate::store::memory::Mem>,
    locks: crate::store::memory::Locks,
    rows: Option<std::path::PathBuf>,
}

impl MemoryStore {
    /// \[experimental\] An empty store: no files, no proposals.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    /// \[experimental\] The same store with this file in it (`path` inside the space, `/` between
    /// folders).
    pub fn with_file(self, path: &str, text: &str) -> MemoryStore {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).files.insert(path.to_string(), text.to_string());
        self
    }

    /// \[experimental\] The same store, reading rows from the files in `dir` ([`Store::rows`]).
    pub fn with_rows(mut self, dir: impl AsRef<std::path::Path>) -> MemoryStore {
        self.rows = Some(dir.as_ref().to_path_buf());
        self
    }

    /// \[experimental\] A store holding the YAML files of the space folder `dir`, read once: the
    /// files Lorefile reads there, none of its `.lorefile/`. Rows stay in the folder and are read
    /// from it ([`MemoryStore::with_rows`]).
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] when the folder holds no `ontology.yaml`, [`Error::Io`] when a file
    /// can't be read.
    pub fn from_folder(dir: impl AsRef<std::path::Path>) -> Result<MemoryStore, Error> {
        let dir = dir.as_ref();
        if !dir.join("ontology.yaml").is_file() && !dir.join("ontology.yml").is_file() {
            return Err(Error::NotFound { dir: dir.to_path_buf() });
        }
        let mut store = MemoryStore::new().with_rows(dir);
        for rel in crate::store::folder::list(dir)? {
            let text = crate::store::folder::read(dir, &rel)?.unwrap_or_default();
            store = store.with_file(&rel, &text);
        }
        Ok(store)
    }

    /// \[experimental\] Every file it holds now, by path.
    pub fn files(&self) -> std::collections::BTreeMap<String, String> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).files.clone()
    }
}

impl Store for MemoryStore {
    fn read(&self, path: &str) -> Result<Option<String>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).files.get(path).cloned())
    }
    fn list(&self) -> Result<Vec<String>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).files.keys().cloned().collect())
    }
    fn version(&self) -> Result<Rev, Error> {
        Ok(Rev(self.inner.lock().unwrap_or_else(|e| e.into_inner()).version.to_string()))
    }
    fn commit(&self, change: &Commit) -> Result<Rev, Error> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).commit(change)
    }
    fn history(&self, path: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).history(path, limit))
    }
    fn state(&self) -> &dyn StateStore {
        self
    }
    fn rows(&self) -> Option<std::path::PathBuf> {
        self.rows.clone()
    }
}

impl StateStore for MemoryStore {
    fn proposals(&self) -> Result<Vec<String>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).proposals.values().cloned().collect())
    }
    fn proposal(&self, id: &str) -> Result<Option<String>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).proposals.get(id).cloned())
    }
    fn put_proposal(&self, id: &str, json: &str, new: bool) -> Result<(), Error> {
        let mut m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if new && m.proposals.contains_key(id) {
            return Err(Error::Conflict { message: format!("there is a proposal {} already", id) });
        }
        m.proposals.insert(id.to_string(), json.to_string());
        Ok(())
    }
    fn append_activity(&self, line: &str) -> Result<(), Error> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).activity.push(line.to_string());
        Ok(())
    }
    fn activity(&self, limit: usize) -> Result<Vec<String>, Error> {
        let m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Ok(m.activity[m.activity.len().saturating_sub(limit)..].to_vec())
    }
    fn lock(&self, name: &str) -> Result<LockGuard, Error> {
        self.locks.take(name)
    }
    fn earlier(&self) -> Result<Vec<HistoryEntry>, Error> {
        Ok(self.inner.lock().unwrap_or_else(|e| e.into_inner()).earlier.clone())
    }
    fn put_earlier(&self, changes: &[HistoryEntry]) -> Result<(), Error> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).earlier = changes.to_vec();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// A team's other tools (specs/2027-01-01-team-tools-open-source.md, Part 9)
// ---------------------------------------------------------------------------

/// \[experimental\] One entry of a team's other tools, as the place that keeps it gave it: for
/// [`TeamToolsLists`]. Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TeamToolsRecord {
    /// \[experimental\] The entry's name, which [`TeamToolsLists::save`] was given.
    pub name: String,
    /// \[experimental\] Its text (JSON), as [`TeamToolsLists::save`] was given it. It holds no key in the clear.
    pub text: String,
    /// \[experimental\] What changes with every save of it, such as the time your database gives: a save
    /// says which one it read.
    pub version: String,
}

#[cfg(feature = "team-tools")]
impl TeamToolsRecord {
    /// \[experimental\] A record as your app read it.
    pub fn new(name: &str, text: &str, version: &str) -> TeamToolsRecord {
        TeamToolsRecord { name: name.into(), text: text.into(), version: version.into() }
    }
}

/// \[experimental\] Where the lists of a team's other tools are kept: one record for each entry (an MCP,
/// its locked key, its tools and who may use them). Every call names the workspace it is for: the space's
/// name in [`Host::answer`], or [`TeamTools::workspace`]. `Err` is your app's own
/// sentence, which the workspace's owner may read, and nobody else. Needs the `team-tools` feature.
///
/// # What your app does when its people, keys and spaces change
///
/// An entry's text says who may use what, by id. For the people, tokens and spaces Lorefile keeps itself it
/// keeps those lines in order, in your lists too. It knows nothing of the ones your app keeps, so your app
/// calls these, on the same [`TeamTools`] it gave its options:
///
/// - **A person leaves, or a key is revoked:** [`TeamTools::forget`]. The line gives nobody anything more as
///   soon as your sign-in no longer names them, as long as no id ever becomes somebody else's.
/// - **A space is deleted:** [`TeamTools::forget_space`], at the latest before another space takes its name.
///   Otherwise everybody with a role in the new one gets what was given in the old one.
/// - **A role is given, raised or taken, or spaces are merged:** [`TeamTools::gains`] first. When it names an
///   entry, only the workspace's owner may say yes: an Owner of one space must not open the team's tools to
///   somebody that way.
/// - **Your own screens give or take tools:** [`TeamTools::give`] and [`TeamTools::take`]. Never write the
///   text yourself: what is in it changes with Lorefile.
///
/// When one of them is `Err`, don't go on with what it was for.
#[cfg(feature = "team-tools")]
pub trait TeamToolsLists: Send + Sync {
    /// \[experimental\] Every entry of the workspace.
    fn all(&self, workspace: &str) -> Result<Vec<TeamToolsRecord>, String>;

    /// \[experimental\] One entry, read now and never from a memory: each call checks what it says.
    fn one(&self, workspace: &str, name: &str) -> Result<Option<TeamToolsRecord>, String>;

    /// \[experimental\] Keep `text` as the entry `name`, or take it out (`None`), if its version is still
    /// `version` (`None`: there is no such entry yet). `Ok(false)`: it isn't, somebody else saved in
    /// between, and nothing was changed.
    fn save(&self, workspace: &str, name: &str, text: Option<&str>, version: Option<&str>) -> Result<bool, String>;

    /// \[experimental\] Whether the workspace's owner stopped every entry at once.
    fn stopped(&self, workspace: &str) -> Result<bool, String>;

    /// \[experimental\] Stop every entry, or start them again.
    fn stop(&self, workspace: &str, stopped: bool) -> Result<(), String>;

    /// \[experimental\] What a key's lock is tied to beside the entry: the workspace's name, unless your app
    /// says otherwise. It may never change for a workspace: its locked keys would not open any more.
    fn id(&self, workspace: &str) -> Result<String, String> {
        Ok(workspace.to_string())
    }

    /// \[experimental\] The people and app keys of your app's own in this workspace, by the ids your sign-in
    /// gives them: the owner's page then names them, and offers them where somebody is given tools. A line
    /// for one who isn't among them is shown as somebody who left, and they are given nothing. `None`, which
    /// it is unless you say otherwise: the page shows their ids.
    fn names(&self, workspace: &str) -> Result<Option<Vec<TeamToolsWho>>, String> {
        let _ = workspace;
        Ok(None)
    }

    /// \[experimental\] The workspace's spaces, by id: [`TeamTools::give`] gives to everybody in one of these
    /// alone. A line for a space that isn't there would open the MCP to whoever makes one of its name.
    /// `None`, which it is unless you say otherwise: it gives to no space. (The page sees them itself.)
    fn spaces(&self, workspace: &str) -> Result<Option<Vec<String>>, String> {
        let _ = workspace;
        Ok(None)
    }
}

/// \[experimental\] Who a line of an entry is for, for [`TeamTools::give`] and [`TeamToolsLists::names`].
/// Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamToolsWho {
    pub(crate) to: crate::team_tools::access::To,
    pub(crate) name: String,
    /// What an app key is for.
    pub(crate) production: Option<bool>,
}

#[cfg(feature = "team-tools")]
impl TeamToolsWho {
    /// \[experimental\] The workspace's owner, [`TeamToolsCaller::owner`].
    pub fn owner() -> TeamToolsWho {
        TeamToolsWho { to: crate::team_tools::access::To::Owner, name: "the owner".into(), production: None }
    }

    /// \[experimental\] A person, by the id of [`TeamToolsCaller::person`], and the name the log and the page
    /// show.
    pub fn person(id: &str, name: &str) -> TeamToolsWho {
        TeamToolsWho { to: crate::team_tools::access::To::Person(id.into()), name: name.into(), production: None }
    }

    /// \[experimental\] An app key, by the id of [`TeamToolsCaller::key`], its name, and whether it is for
    /// production: it is given only entries with the same mark.
    pub fn key(id: &str, name: &str, production: bool) -> TeamToolsWho {
        TeamToolsWho { to: crate::team_tools::access::To::Key(id.into()), name: name.into(), production: Some(production) }
    }

    /// \[experimental\] Everybody who opens this space at `role` or above.
    pub fn space(space: &str, role: Role) -> TeamToolsWho {
        TeamToolsWho { to: crate::team_tools::access::To::Group(space.into(), role), name: crate::team_tools::access::group_words(space, role), production: None }
    }
}

/// \[experimental\] What [`TeamTools::give`] gives. Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TeamToolsGives {
    /// \[experimental\] Every tool that only reads, and those switched on later; never one that takes an
    /// address.
    Read,
    /// \[experimental\] Just these, by name: each is switched on, and only reads. None of them: nothing at
    /// all, whatever a group of theirs is given.
    Tools(Vec<String>),
}

/// \[experimental\] The lock on the keys of a team's other tools: your app's own, such as a cloud's key
/// service. Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
pub trait TeamToolsLock: Send + Sync {
    /// \[experimental\] Lock `key` so that it opens with this very `tie` alone (additional authenticated
    /// data). The text to keep: never one that holds the key.
    fn lock(&self, workspace: &str, tie: &str, key: &str) -> Result<String, String>;

    /// \[experimental\] The key [`TeamToolsLock::lock`] locked with the same `tie`. `Err` says why not, and
    /// never holds anything of it.
    fn unlock(&self, workspace: &str, tie: &str, locked: &str) -> Result<String, String>;
}

/// \[experimental\] The log of the calls: one line (JSON) for each, which never holds what was asked or
/// answered. Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
pub trait TeamToolsLog: Send + Sync {
    /// \[experimental\] Keep a new line, from `at` (milliseconds since 1970). It has to be kept when this
    /// returns: a call goes out only after it. Its id, for [`TeamToolsLog::end`].
    fn start(&self, workspace: &str, at: i64, line: &str) -> Result<String, String>;

    /// \[experimental\] The same line once the call is over, in the place of the first.
    fn end(&self, workspace: &str, id: &str, at: i64, line: &str) -> Result<(), String>;

    /// \[experimental\] The newest lines first, `most` of them, all of them from before `below` when it is given.
    fn latest(&self, workspace: &str, below: Option<i64>, most: usize) -> Result<Vec<String>, String>;
}

/// \[experimental\] How often somebody called in a minute, for the limits of an app key and of refused
/// calls. Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
pub trait TeamToolsLimits: Send + Sync {
    /// \[experimental\] One more by `who` in `minute` (minutes since 1970): how many that makes.
    fn count(&self, workspace: &str, who: &str, minute: i64) -> Result<u32, String>;
}

/// \[experimental\] A team's other tools through Lorefile, for [`ServeOptions::team_tools`]:
/// the owner adds another MCP once, with one key, and people's AI apps and app keys read with it, each only
/// with the tools the owner gave them. Needs the `team-tools` feature.
///
/// Lorefile then holds keys and calls other servers, which it never does otherwise. What an app doesn't
/// replace is kept as `lorefile serve --team-tools` keeps it: in `.lorefile/`, the keys locked.
///
/// ```no_run
/// # fn main() -> Result<(), lorefile::Error> {
/// use lorefile::{ServeOptions, TeamTools};
/// let options = ServeOptions::new().team_tools(TeamTools::new().allow("http://qa-read:3000"));
/// # let _ = options;
/// # Ok(()) }
/// ```
#[cfg(feature = "team-tools")]
#[derive(Clone, Default)]
pub struct TeamTools {
    pub(crate) allow: Vec<String>,
    pub(crate) workspace: Option<String>,
    pub(crate) lists: Option<Arc<dyn TeamToolsLists>>,
    pub(crate) lock: Option<Arc<dyn TeamToolsLock>>,
    pub(crate) log: Option<Arc<dyn TeamToolsLog>>,
    pub(crate) limits: Option<Arc<dyn TeamToolsLimits>>,
}

/// It says which places are an app's own, and nothing that is in them.
#[cfg(feature = "team-tools")]
impl std::fmt::Debug for TeamTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let own = |is: bool| if is { "your app's" } else { "Lorefile's" };
        f.debug_struct("TeamTools").field("allow", &self.allow).field("workspace", &self.workspace).field("lists", &own(self.lists.is_some())).field("lock", &own(self.lock.is_some())).field("log", &own(self.log.is_some())).field("limits", &own(self.limits.is_some())).finish()
    }
}

#[cfg(feature = "team-tools")]
impl TeamTools {
    /// \[experimental\] Team tools as `lorefile serve --team-tools` has them.
    pub fn new() -> TeamTools {
        TeamTools::default()
    }

    /// \[experimental\] Let an entry have this address, which is inside your own network, as
    /// `--team-tools-allow`: a name and a port, `http://qa-read:3000`. Add each in turn.
    pub fn allow(mut self, address: &str) -> TeamTools {
        self.allow.push(address.to_string());
        self
    }

    /// \[experimental\] The name your places are asked for on a [`Server`]. A
    /// [`Host`] asks for each space by the name your app gave it.
    pub fn workspace(mut self, name: &str) -> TeamTools {
        self.workspace = Some(name.to_string());
        self
    }

    /// \[experimental\] Keep the lists in your app's own place.
    pub fn lists(mut self, lists: impl TeamToolsLists + 'static) -> TeamTools {
        self.lists = Some(Arc::new(lists));
        self
    }

    /// \[experimental\] Lock the keys with your app's own lock.
    pub fn lock(mut self, lock: impl TeamToolsLock + 'static) -> TeamTools {
        self.lock = Some(Arc::new(lock));
        self
    }

    /// \[experimental\] Keep the log in your app's own place.
    pub fn log(mut self, log: impl TeamToolsLog + 'static) -> TeamTools {
        self.log = Some(Arc::new(log));
        self
    }

    /// \[experimental\] Count calls in your app's own place, for an app with several instances.
    pub fn limits(mut self, limits: impl TeamToolsLimits + 'static) -> TeamTools {
        self.limits = Some(Arc::new(limits));
        self
    }

    /// \[experimental\] Give `who` tools of the entry `mcp`, in the place of what they had there. It counts
    /// from their next call. `by` is who did it, for the log. Like the other calls here it needs the lists and
    /// the log of your app's own; no [`Event`] tells of it, as it was your app that did it.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), lorefile::Error> {
    /// # let tools = lorefile::TeamTools::new();
    /// use lorefile::{TeamToolsGives, TeamToolsWho};
    /// let priya = TeamToolsWho::person("m-7", "Priya");
    /// tools.give("acme", "Dana", "acme-mongodb-qa", &priya, &TeamToolsGives::Read)?;
    /// // Priya leaves the team
    /// tools.forget("acme", "Dana", &priya)?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when it may not be given, by the rules of the page: also to an id that is empty or
    /// over 255 characters, to somebody [`TeamToolsLists::names`] doesn't name, or to everybody in a space
    /// [`TeamToolsLists::spaces`] doesn't list. [`Error::Io`] when the lists or the log can't be read or
    /// written. Nothing was given then, in both.
    pub fn give(&self, workspace: &str, by: &str, mcp: &str, who: &TeamToolsWho, gives: &TeamToolsGives) -> Result<(), Error> {
        let gives = match gives {
            TeamToolsGives::Read => crate::team_tools::access::Gives::Read,
            TeamToolsGives::Tools(names) => crate::team_tools::access::Gives::Only(names.clone()),
        };
        crate::team_tools::places::with(self, workspace, |t| {
            crate::team_tools::places::there(t, who)?;
            t.give(by, mcp, who.to.clone(), &who.name, who.production.map(Some), gives)
        })
    }

    /// \[experimental\] Take the line of `who` away from the entry `mcp`. A person who has none of their own
    /// may still have a group's.
    ///
    /// # Errors
    ///
    /// As [`TeamTools::give`], but for whether they are there; they may still have it then.
    pub fn take(&self, workspace: &str, by: &str, mcp: &str, who: &TeamToolsWho) -> Result<(), Error> {
        crate::team_tools::places::with(self, workspace, |t| t.take_away(by, mcp, &who.to, &who.name))
    }

    /// \[experimental\] Take every line of `who` away: a person who left, or a key that was revoked. How many
    /// there were.
    ///
    /// # Errors
    ///
    /// As [`TeamTools::take`], and [`Error::Refused`] when an entry's record can't be read, as nobody can say
    /// who it names; some lines may still be there then.
    pub fn forget(&self, workspace: &str, by: &str, who: &TeamToolsWho) -> Result<usize, Error> {
        crate::team_tools::places::with(self, workspace, |t| {
            who.to.check().map_err(|w| (400, w))?;
            t.all_read()?;
            t.clear(by, |to| *to == who.to, &who.name)
        })
    }

    /// \[experimental\] Take every line away that is for everybody at some role in `space`: it was deleted, or
    /// another space is about to take its name. How many there were.
    ///
    /// # Errors
    ///
    /// As [`TeamTools::forget`]. Make no space of that name then.
    pub fn forget_space(&self, workspace: &str, by: &str, space: &str) -> Result<usize, Error> {
        crate::team_tools::places::with(self, workspace, |t| {
            crate::team_tools::access::To::Group(space.to_string(), Role::Reader).check().map_err(|w| (400, w))?;
            t.all_read()?;
            t.clear(by, |to| matches!(to, crate::team_tools::access::To::Group(s, _) if s == space), &crate::team_tools::access::space_words(space))
        })
    }

    /// \[experimental\] The entries that open to a person, or of which they could use more, once the spaces
    /// they open are `after` in the place of `before`, with their role in each. Ask it before you give, raise
    /// or take a role: taking one can also give more, since of two groups only the tools both have count. Leave
    /// out an archived space.
    ///
    /// # Errors
    ///
    /// As [`TeamTools::forget`]: nobody can say then, so leave the role as it is.
    pub fn gains(&self, workspace: &str, person: &str, before: &[(&str, Role)], after: &[(&str, Role)]) -> Result<Vec<String>, Error> {
        let who = |opens: &[(&str, Role)]| crate::team_tools::access::Who::Person { id: person.to_string(), opens: opens.iter().map(|(s, r)| (s.to_string(), *r)).collect() };
        let (before, after) = (who(before), who(after));
        crate::team_tools::places::with(self, workspace, |t| Ok(t.all_read()?.iter().filter(|e| crate::team_tools::access::crosses(e, &before, &after) || crate::team_tools::access::gains(e, &before, &after)).map(|e| e.name.clone()).collect()))
    }

    /// Whether a place is the app's own, which has to be told whose it is asked for.
    pub(crate) fn replaced(&self) -> bool {
        self.lists.is_some() || self.lock.is_some() || self.log.is_some() || self.limits.is_some()
    }
}

/// \[experimental\] Who is calling, for the team's other tools, as your app's sign-in says it
/// ([`HostCaller::team_tools`]). Needs the `team-tools` feature.
#[cfg(feature = "team-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamToolsCaller {
    pub(crate) who: Option<HostWho>,
    pub(crate) app: String,
    pub(crate) calls: Option<u32>,
}

#[cfg(feature = "team-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HostWho {
    Owner,
    Person(String),
    Key { id: String, production: Option<bool> },
}

#[cfg(feature = "team-tools")]
impl TeamToolsCaller {
    /// \[experimental\] Nothing of the team's other tools, for this call: the workspace is stopped,
    /// or nobody allowed this AI app to use them. Also what a caller without a word of yours gets.
    pub fn none() -> TeamToolsCaller {
        TeamToolsCaller { who: None, app: String::new(), calls: None }
    }

    /// \[experimental\] The workspace's owner. On the page, the owner alone adds entries and says who may use
    /// what.
    pub fn owner() -> TeamToolsCaller {
        TeamToolsCaller { who: Some(HostWho::Owner), app: String::new(), calls: None }
    }

    /// \[experimental\] A person, by an id that never becomes somebody else's. What they open, and as what,
    /// is [`HostCaller::access`].
    pub fn person(id: &str) -> TeamToolsCaller {
        TeamToolsCaller { who: Some(HostWho::Person(id.to_string())), app: String::new(), calls: None }
    }

    /// \[experimental\] An app key of your app's, by an id that never becomes another's, and what it is for:
    /// production, or not. It reaches only entries with the same mark, and makes 60 calls a minute at most
    /// unless [`TeamToolsCaller::calls`] says otherwise.
    pub fn key(id: &str, production: bool) -> TeamToolsCaller {
        TeamToolsCaller { who: Some(HostWho::Key { id: id.to_string(), production: Some(production) }), app: String::new(), calls: None }
    }

    /// \[experimental\] The most calls they make in a minute. Without it a person's AI apps have no such
    /// limit, and an app key has 60.
    pub fn calls(mut self, a_minute: u32) -> TeamToolsCaller {
        self.calls = Some(a_minute);
        self
    }

    /// \[experimental\] The AI app they call through, for the log: `Claude`.
    pub fn app(mut self, name: &str) -> TeamToolsCaller {
        self.app = name.to_string();
        self
    }
}
