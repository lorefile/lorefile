//! Stores for the tests of #72: a folder wrapped as any store (so `Space::open` reads it through
//! the store path, not as a folder), and a store of the test's own, as an app's database would be:
//! it counts commits, can be changed from outside, and can have a writer land just before a commit.
#![allow(dead_code)]

use lorefile::{Commit, Error, FolderStore, HistoryEntry, LockGuard, MemoryStore, Rev, StateStore, Store};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A `FolderStore` behind a store of another type: every call goes to the folder, but `Space::open`
/// can't tell it is one, so it reads and writes the space through the store, as for any app's store.
pub struct Wrapped(pub FolderStore);

impl Wrapped {
    pub fn new(dir: impl AsRef<Path>) -> Wrapped {
        Wrapped(FolderStore::new(dir).unwrap())
    }
}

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
    fn history(&self, path: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, Error> {
        self.0.history(path, limit)
    }
    fn state(&self) -> &dyn StateStore {
        self.0.state()
    }
    fn rows(&self) -> Option<PathBuf> {
        self.0.rows()
    }
}

/// An app's own store: files and a version of its own, every commit kept, a change from outside
/// (`poke`), a change that lands just before the next commit (`land_before_commit`), as a second
/// writer would, and one call that fails (`fail_call`), as a database that drops a connection. Its
/// state is a `MemoryStore`'s.
#[derive(Default)]
pub struct Db {
    inner: Mutex<Inner>,
    state: MemoryStore,
    rows: Option<PathBuf>,
    /// The calls made since `fail_call`, and which of them fails.
    calls: Mutex<(usize, Option<usize>)>,
    odd: Mutex<Odd>,
}

/// The ways this store is not a good one, for the test that asks.
#[derive(Default)]
struct Odd {
    list_as: Option<Vec<String>>,
    lose_answer: bool,
    loose_lock: bool,
    during_commit: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Default)]
struct Inner {
    files: BTreeMap<String, String>,
    version: u64,
    commits: Vec<Commit>,
    before_commit: Option<(String, String)>,
}

impl Db {
    /// From now on, call number `n` (from 0) to this store fails, once; `None`: none does.
    pub fn fail_call(&self, n: Option<usize>) {
        *self.calls.lock().unwrap() = (0, n);
    }

    /// The calls made since `fail_call`.
    pub fn calls(&self) -> usize {
        self.calls.lock().unwrap().0
    }

    /// `list` answers this, whatever the store holds.
    pub fn list_as(&self, paths: &[&str]) {
        self.odd.lock().unwrap().list_as = Some(paths.iter().map(|p| p.to_string()).collect());
    }

    /// The next commit is written, and its answer is lost on the way back.
    pub fn lose_answer(&self) {
        self.odd.lock().unwrap().lose_answer = true;
    }

    /// `lock` lets everyone in at once.
    pub fn loose_lock(&self) {
        self.odd.lock().unwrap().loose_lock = true;
    }

    /// Run `f` once, inside the next commit and before it looks at the version.
    pub fn during_commit(&self, f: impl FnOnce() + Send + 'static) {
        self.odd.lock().unwrap().during_commit = Some(Box::new(f));
    }

    /// The proposals it keeps, by id, with their JSON; no call is counted.
    pub fn kept(&self) -> BTreeMap<String, String> {
        self.state.proposals().unwrap().into_iter().map(|t| (serde_json::from_str::<serde_json::Value>(&t).unwrap()["id"].as_str().unwrap().to_string(), t)).collect()
    }

    fn tick(&self) -> Result<(), Error> {
        let mut c = self.calls.lock().unwrap();
        c.0 += 1;
        match c.1 {
            Some(n) if n + 1 == c.0 => Err(Error::Io { message: DROPPED.into() }),
            _ => Ok(()),
        }
    }

    /// The YAML files of a folder (as `MemoryStore::from_folder` reads them), its rows read there.
    pub fn of_folder(dir: impl AsRef<Path>) -> Db {
        let mem = MemoryStore::from_folder(dir.as_ref()).unwrap();
        Db { inner: Mutex::new(Inner { files: mem.files(), ..Default::default() }), rows: Some(dir.as_ref().to_path_buf()), ..Default::default() }
    }

    /// An empty store, its rows read from `dir`.
    pub fn empty(rows: impl AsRef<Path>) -> Db {
        Db { rows: Some(rows.as_ref().to_path_buf()), ..Default::default() }
    }

    pub fn with_files(files: &[(&str, &str)]) -> Db {
        Db { inner: Mutex::new(Inner { files: files.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect(), ..Default::default() }), ..Default::default() }
    }

    /// A write from outside Lorefile: the app changed a file in its database.
    pub fn poke(&self, path: &str, text: &str) {
        let mut i = self.inner.lock().unwrap();
        i.files.insert(path.to_string(), text.to_string());
        i.version += 1;
    }

    /// The next commit finds this file changed by another writer first.
    pub fn land_before_commit(&self, path: &str, text: &str) {
        self.inner.lock().unwrap().before_commit = Some((path.to_string(), text.to_string()));
    }

    pub fn files(&self) -> BTreeMap<String, String> {
        self.inner.lock().unwrap().files.clone()
    }

    pub fn commits(&self) -> Vec<Commit> {
        self.inner.lock().unwrap().commits.clone()
    }

}

impl Store for Db {
    fn read(&self, path: &str) -> Result<Option<String>, Error> {
        self.tick()?;
        Ok(self.inner.lock().unwrap().files.get(path).cloned())
    }
    fn list(&self) -> Result<Vec<String>, Error> {
        self.tick()?;
        if let Some(l) = &self.odd.lock().unwrap().list_as {
            return Ok(l.clone());
        }
        Ok(self.inner.lock().unwrap().files.keys().cloned().collect())
    }
    fn version(&self) -> Result<Rev, Error> {
        self.tick()?;
        Ok(Rev::new(format!("v{}", self.inner.lock().unwrap().version)))
    }
    fn commit(&self, change: &Commit) -> Result<Rev, Error> {
        self.tick()?;
        let meanwhile = self.odd.lock().unwrap().during_commit.take();
        if let Some(f) = meanwhile {
            f();
        }
        let mut i = self.inner.lock().unwrap();
        if let Some((p, t)) = i.before_commit.take() {
            i.files.insert(p, t);
            i.version += 1;
        }
        if change.expect().as_str() != format!("v{}", i.version) {
            return Err(Error::Conflict { message: format!("the database is at v{}", i.version) });
        }
        for (p, t) in change.files() {
            match t {
                Some(t) => i.files.insert(p.clone(), t.clone()),
                None => i.files.remove(p),
            };
        }
        i.version += 1;
        i.commits.push(change.clone());
        if std::mem::take(&mut self.odd.lock().unwrap().lose_answer) {
            return Err(Error::Io { message: DROPPED.into() });
        }
        Ok(Rev::new(format!("v{}", i.version)))
    }
    fn state(&self) -> &dyn StateStore {
        self
    }
    fn rows(&self) -> Option<PathBuf> {
        self.rows.clone()
    }
}

impl StateStore for Db {
    fn proposals(&self) -> Result<Vec<String>, Error> {
        self.tick()?;
        self.state.proposals()
    }
    fn proposal(&self, id: &str) -> Result<Option<String>, Error> {
        self.tick()?;
        self.state.proposal(id)
    }
    fn put_proposal(&self, id: &str, json: &str, new: bool) -> Result<(), Error> {
        self.tick()?;
        self.state.put_proposal(id, json, new)
    }
    fn append_activity(&self, line: &str) -> Result<(), Error> {
        self.tick()?;
        self.state.append_activity(line)
    }
    fn activity(&self, limit: usize) -> Result<Vec<String>, Error> {
        self.tick()?;
        self.state.activity(limit)
    }
    fn lock(&self, name: &str) -> Result<LockGuard, Error> {
        self.tick()?;
        if self.odd.lock().unwrap().loose_lock {
            return Ok(LockGuard::new(|| {}));
        }
        self.state.lock(name)
    }
    fn earlier(&self) -> Result<Vec<HistoryEntry>, Error> {
        self.tick()?;
        self.state.earlier()
    }
    fn put_earlier(&self, changes: &[HistoryEntry]) -> Result<(), Error> {
        self.tick()?;
        self.state.put_earlier(changes)
    }
}

/// What `Db::fail_call`'s failed call says.
pub const DROPPED: &str = "the database dropped the connection";

/// A store that can't be read: every call fails, in its own words.
pub struct Broken;

impl Store for Broken {
    fn read(&self, _: &str) -> Result<Option<String>, Error> {
        Err(Error::Io { message: "the database is down".into() })
    }
    fn list(&self) -> Result<Vec<String>, Error> {
        Err(Error::Io { message: "the database is down".into() })
    }
    fn version(&self) -> Result<Rev, Error> {
        Err(Error::Io { message: "the database is down".into() })
    }
    fn commit(&self, _: &Commit) -> Result<Rev, Error> {
        Err(Error::Io { message: "the database is down".into() })
    }
    fn state(&self) -> &dyn StateStore {
        self
    }
}

impl StateStore for Broken {
    fn proposals(&self) -> Result<Vec<String>, Error> {
        Ok(vec![])
    }
    fn proposal(&self, _: &str) -> Result<Option<String>, Error> {
        Ok(None)
    }
    fn put_proposal(&self, _: &str, _: &str, _: bool) -> Result<(), Error> {
        Err(Error::Io { message: "the database is down".into() })
    }
    fn append_activity(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }
    fn activity(&self, _: usize) -> Result<Vec<String>, Error> {
        Ok(vec![])
    }
    fn lock(&self, _: &str) -> Result<LockGuard, Error> {
        Ok(LockGuard::new(|| {}))
    }
}
