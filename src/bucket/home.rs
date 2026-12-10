//! The order of things: what is new comes in, a request is answered, what it changed is saved, and only
//! then the answer leaves.
//!
//! A server that dies between two steps loses no save and leaves no half of one. Before the folder is
//! changed, `trying.json` says so; after, `known.json` says what the folder has, as the bucket has it.
//! A server that starts and finds `trying.json` puts the folder back to what `known.json` says, then
//! brings in the bucket as always: a save whose swap went in is there, one whose swap didn't never was.

use super::current::{file_for, file_ok, here, is_whole, line_up, one_name, place, print, Branch, Current, Mine, Piece, Saved, ACCESS, SEEN};
use super::{google, Bucket, Fail, Got, Moved, KNOWN, TRYING};
use crate::edit;
use crate::history::packs;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant, SystemTime};

const CURRENT: &str = "current.json";
const FILES: &str = "bucket/files";
const LOG: &str = "activity.jsonl";

/// Reads ask the bucket for news at most this often, and this often while it doesn't answer.
const LOOK: Duration = Duration::from_secs(2);
const LOOK_DOWN: Duration = Duration::from_secs(10);
/// How often at most it is asked because somebody shows a sign-in this server doesn't know.
const LOOK_SOON: Duration = Duration::from_millis(200);
/// How long a read waits for the bucket before it goes on with what is here.
const LOOK_LIMIT: Duration = Duration::from_secs(3);
/// How long a save waits for a bucket that gives no answer, for one that is busy, and for one file.
const DOWN: Duration = Duration::from_secs(5);
const BUSY: Duration = Duration::from_secs(30);
const ONE_FILE: Duration = Duration::from_secs(90);
/// How often a request is answered again because others saved the same thing first, and the wait before
/// it: short and never longer, as each time somebody else was faster.
const TRIES: u32 = 20;
const AGAIN: Duration = Duration::from_millis(30);
/// After this many, a branch's packs and the log's pieces are put into one.
const MANY: usize = 50;

/// What a save that could not be finished says. The page never says "saved" for one.
const OTHERS: &str = "Others are saving the same thing right now, so this was not saved. Try again in a moment.";
const UNSURE: &str = "The bucket stopped answering in the middle of this save, so Lorefile can't say whether it went in. Look again in a minute before you make the change a second time.";

/// What the folder has, as the bucket has it.
#[derive(Serialize, Deserialize)]
struct Known {
    bucket: String,
    /// The version of `current.json` this is; `None` when the bucket has more than this by now.
    generation: Option<u64>,
    current: Current,
    /// Goes up with each change: a look that took its time sees that it is out of date.
    #[serde(skip)]
    turn: u64,
}

/// The folder is being changed: what to leave alone when it is put back.
#[derive(Serialize, Deserialize, Default)]
struct Trying {
    /// The new files that were there before.
    had: BTreeSet<String>,
}

/// Why a save did not go in. The folder still has it.
enum Stop {
    /// Somebody changed the same thing first.
    Moved,
    Said(String),
}

/// Whose change a save is.
#[derive(Clone, Copy)]
enum How {
    /// A request's, checked against the definitions as they were. `pack`: long lists of small files are put
    /// into one.
    Request { pack: bool },
    /// Left in the folder by something else. `alone`: its packs lean on nothing in the bucket.
    Left { alone: bool },
}

/// What the folder has that `Current` hasn't.
#[derive(Default)]
struct Changes {
    branches: BTreeMap<String, Option<String>>,
    files: BTreeMap<String, Option<PathBuf>>,
    log: bool,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.branches.is_empty() && self.files.is_empty() && !self.log
    }
}

/// A file's size and time, when its print was taken, and the print.
type Print = (u64, Option<SystemTime>, SystemTime, String);

pub struct Home {
    shown: String,
    bucket: Box<dyn Bucket>,
    dir: PathBuf,
    /// Reads share it. Whoever changes the folder has it alone: a save, bringing in news, putting a try back.
    /// Always taken before `known`.
    gate: RwLock<()>,
    known: Mutex<Known>,
    /// When the bucket was last asked by a read, and whether it answered. Held while one read asks; the
    /// others go on with what is here.
    looked: Mutex<(Option<Instant>, bool)>,
    /// What is wrong, for the page: nothing is saved until it is settled.
    problem: Mutex<Option<String>>,
    prints: Mutex<HashMap<PathBuf, Print>>,
    /// Held for as long as this server runs.
    _mine: std::fs::File,
}

/// The folder for this server alone: two on one working copy would each take the other's save for something
/// to put back. The system lets go of it when the server ends, however it ends. One that is just stopping,
/// as when a new version takes its place, is waited for.
fn take_folder(dir: &Path) -> Result<std::fs::File, String> {
    let path = crate::spaces::own_path(dir, "bucket/lock").map_err(|e| e.to_string())?;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let got = std::fs::create_dir_all(path.parent().unwrap_or(dir)).and_then(|_| open_alone(&path));
        match got {
            Ok(Some(f)) => return Ok(f),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            Ok(None) => return Err(format!("another server has the folder {} as its working copy: give each server a folder of its own, and both the same bucket", dir.display())),
            Err(e) => return Err(format!("opening {}: {}", path.display(), e)),
        }
    }
}

/// The file, locked; `None` while another process has it.
#[cfg(unix)]
fn open_alone(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    use std::os::fd::AsRawFd;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    // SAFETY: `flock` takes a file descriptor and two flags, touches no memory, and `f` is open here.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(f));
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock { Ok(None) } else { Err(e) }
}

#[cfg(windows)]
fn open_alone(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    use std::os::windows::fs::OpenOptionsExt;
    // shared with nobody: a second open fails while this one lasts (32: a sharing violation)
    match std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(path) {
        Err(e) if e.raw_os_error() == Some(32) => Ok(None),
        done => done.map(Some),
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A wait that two servers don't take at the same length.
fn pause(about: Duration) {
    let mut part = [128];
    let _ = getrandom::getrandom(&mut part);
    std::thread::sleep(about / 2 + about * part[0] as u32 / 255);
}

/// Write one of Lorefile's own files, for this user alone, on the disk before it has its name.
fn keep(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let done = path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| edit::write_beside(path, bytes, edit::Perms::OwnerOnly));
    done.map_err(|e| format!("writing {}: {}", path.display(), e))
}

impl Home {
    /// The folder `dir` and the bucket at `address` (`gs://restaurant/hr`), made one: an empty bucket is
    /// filled from the folder, an empty folder from the bucket, and the same space goes on where it was.
    /// Two different spaces are an error in words, with nothing changed.
    pub fn open(dir: &Path, address: &str) -> Result<Home, String> {
        let (bucket, folder) = google::address(address)?;
        let shown = format!("gs://{}/{}", bucket, folder).trim_end_matches('/').to_string();
        Home::with(dir, shown, Box::new(google::Google::open(&bucket, &folder)))
    }

    pub(super) fn with(dir: &Path, shown: String, bucket: Box<dyn Bucket>) -> Result<Home, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {}", dir.display(), e))?;
        let dir = edit::canon(dir);
        if !crate::spaces::has_manifest(&dir) && std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| crate::spaces::has_manifest(&e.path()) && !e.file_name().to_string_lossy().starts_with('.')) {
            return Err(format!("{} holds several spaces, and --bucket keeps one: start a server for each, with a folder of its own (gs://restaurant/hr, gs://restaurant/kitchen)", dir.display()));
        }
        if let Some(base) = crate::compose::base_dirs(&dir).first() {
            return Err(format!("this space uses {}, a space beside it, which {} would not have: a new server could not read this one", base.display(), shown));
        }
        let mine = take_folder(&dir)?;
        let home = Home { _mine: mine, shown: shown.clone(), bucket, dir, gate: RwLock::new(()), known: Mutex::new(Known { bucket: shown, generation: None, current: Current::default(), turn: 0 }), looked: Mutex::new((None, true)), problem: Mutex::new(None), prints: Mutex::default() };
        let was: Option<Known> = std::fs::read(home.own(KNOWN)?).ok().and_then(|t| serde_json::from_slice(&t).ok());
        if home.own(TRYING)?.exists() {
            match &was {
                Some(k) => home.go_back(k, true)?,
                None => home.set_aside()?,
            }
        }
        let was = was.filter(|k| k.bucket == home.shown);
        let known_here = was.is_some();
        {
            let mut k = locked(&home.known);
            match was {
                Some(was) => *k = was,
                None => home.begin(&mut k)?,
            }
            match home.settle(&mut k, &mut Moved::default()) {
                Ok(()) => {}
                // what is here is an earlier copy of the bucket's: people can read it meanwhile
                Err(e) if known_here => home.say(Some(e)),
                Err(e) => return Err(e),
            }
        }
        if !crate::spaces::has_manifest(&home.dir) {
            return Err(format!("{} holds no space: it has no ontology.yaml", home.shown));
        }
        Ok(home)
    }

    /// The last start stopped while it filled this folder from the bucket. It was empty then, so what is
    /// here came from that start; it is moved aside, not deleted, in case somebody put a file here since.
    fn set_aside(&self) -> Result<(), String> {
        let to = self.aside()?;
        let moved = (|| {
            std::fs::create_dir_all(&to)?;
            for e in std::fs::read_dir(&self.dir)?.flatten().filter(|e| e.file_name() != ".lorefile") {
                std::fs::rename(e.path(), to.join(e.file_name()))?;
            }
            std::io::Result::Ok(())
        })();
        moved.map_err(|e| format!("moving what the last start left in {} aside: {}", self.dir.display(), e))?;
        self.try_ends();
        Ok(())
    }

    fn aside(&self) -> Result<PathBuf, String> {
        self.own(&format!("bucket/kept-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S")))
    }

    /// The first time this folder and this bucket meet: what the two have in common, if anything.
    fn begin(&self, k: &mut Known) -> Result<(), String> {
        let has_space = crate::spaces::has_manifest(&self.dir);
        let found = self.ask_current(None).map_err(|e| self.down(e))?;
        let bytes = match found {
            Got::File { bytes, .. } => bytes,
            _ if !has_space => return Err(format!("{} and {} are both empty: make a space in the folder first (lorefile init {}), then start again", self.dir.display(), self.shown, self.dir.display())),
            _ => {
                let files = self.patiently(DOWN, || self.bucket.list(LOOK_LIMIT)).map_err(|e| self.down(e))?;
                if let Some(other) = files.iter().find(|f| !file_ok(f)) {
                    return Err(format!("{} holds files that are not Lorefile's ({}): give the space a folder of its own in the bucket", self.shown, other));
                }
                self.own_history()?;
                crate::oauth::make_key(&self.dir).map_err(|e| format!("writing oauth.key: {}", e))?;
                k.current = Current::new(&self.branch()?);
                k.generation = Some(0);
                return Ok(());
            }
        };
        let theirs = Current::read(&bytes).map_err(|e| format!("{} can't be used: {}", self.shown, e))?;
        k.current = Current::new(&theirs.main);
        if !has_space {
            if std::fs::symlink_metadata(self.dir.join(".git")).is_ok() {
                return Err(format!("{} has a history but no space: give --dir an empty folder, and {} is brought into it", self.dir.display(), self.shown));
            }
            self.take_access(k, &theirs)?;
            self.try_begins()?;
            return packs::start(&self.dir, &theirs.main);
        }
        // both hold a space: the same one, or one of them is further on
        let differ = |what: &str| format!("{} and {} hold two different spaces ({}), and Lorefile puts neither over the other. Start with an empty folder to work on the bucket's space, or with another folder of the bucket for this one.", self.dir.display(), self.shown, what);
        self.own_history()?;
        if self.branch()? != theirs.main {
            return Err(differ("their main branches have different names"));
        }
        let packs: Vec<String> = theirs.branches.values().flat_map(|b| b.packs.clone()).collect();
        self.take_packs(&packs)?;
        for (name, tip) in packs::heads(&self.dir)? {
            let Some(b) = theirs.branches.get(&name) else { continue };
            let h = crate::history::current();
            let older = if h.is_ancestor(&self.dir, &tip, &b.tip)? {
                Branch { tip, packs: Vec::new() }
            } else if h.is_ancestor(&self.dir, &b.tip, &tip)? {
                b.clone()
            } else {
                return Err(differ(&format!("{} went two ways", name)));
            };
            k.current.branches.insert(name, older);
        }
        for (at, path) in here(&self.dir)? {
            let mine = file_for(&at, &self.print(&path).map_err(|e| format!("reading {}: {}", path.display(), e))?);
            let who = ACCESS.contains(&at.as_str()) || SEEN.iter().any(|(name, _)| *name == at);
            match theirs.files.get(&at).filter(|_| !who) {
                Some(f) if *f != mine => return Err(differ(&at)),
                Some(_) => drop(k.current.files.insert(at, mine)),
                None => {}
            }
        }
        self.take_access(k, &theirs)
    }

    /// The folder's history is its own, started now if it has none.
    fn own_history(&self) -> Result<(), String> {
        if edit::home(&self.dir, &self.dir) == edit::Home::Nowhere {
            edit::init_space_with(&self.dir, &self.dir, "Lorefile", "Start history");
        }
        match edit::home(&self.dir, &self.dir) {
            edit::Home::Own(top) if top == self.dir => Ok(()),
            edit::Home::Unreadable(why) => Err(why),
            h => Err(format!("--bucket saves the space's history, and here history is {}: give the space a folder that is in no other repository", h.word())),
        }
    }

    fn branch(&self) -> Result<String, String> {
        let head = crate::history::current().symbolic_head(&self.dir)?;
        head.strip_prefix("refs/heads/").map(str::to_string).ok_or_else(|| "the folder has no branch checked out".to_string())
    }

    // --- what the server asks ----------------------------------------------------------------

    /// A request that only reads: on the folder with the bucket's news in it, when it is time to look.
    /// `moved` is told what changed under the server, and `run` what changed since the request came in.
    pub fn read<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        let seen = self.look(LOOK, moved);
        let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
        run(seen)
    }

    /// Somebody shows a sign-in this server doesn't know: it may be one that another server made a moment ago.
    pub fn look_soon(&self, moved: &dyn Fn(Moved)) -> Moved {
        self.look(LOOK_SOON, moved)
    }

    /// A request that may write: answered on the bucket as it is now, saved, and only then given back. When
    /// somebody saved the same thing first, the folder goes back and it is answered again. An error in
    /// words when it was not saved; then the folder is as it was.
    pub fn write<T>(&self, moved: &dyn Fn(Moved), mut run: impl FnMut(Moved) -> T) -> Result<T, String> {
        // it was silent the last time: ask before anybody who reads has to wait for this
        if self.problem().is_some() {
            self.bucket.get(CURRENT, None, LOOK_LIMIT).map_err(|e| self.down(e)).inspect_err(|e| self.say(Some(e.clone())))?;
        }
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let mut k = locked(&self.known);
        let mut seen = Moved::default();
        for again in 0..TRIES {
            seen |= self.settle_and_tell(&mut k, moved)?;
            self.try_begins()?;
            let told = crate::events::mark();
            let out = run(seen);
            let stop = match self.save(&mut k, How::Request { pack: again == 0 }) {
                Ok(()) => {
                    self.try_ends();
                    return Ok(out);
                }
                Err(stop) => stop,
            };
            drop(out);
            let back = self.go_back(&k, false);
            let all = Moved { space: true, access: true };
            moved(all);
            crate::events::back_to(told);
            seen |= all;
            back.inspect_err(|e| self.say(Some(e.clone())))?;
            if let Stop::Said(why) = stop {
                return Err(why);
            }
            pause(AGAIN);
        }
        Err(OTHERS.into())
    }

    /// An app's sign-in, or a Sign out. Anybody can send one, so it holds nobody up, as reading doesn't, and
    /// it goes on when the bucket doesn't answer. If it changed who may come in, that is saved before the
    /// answer leaves; a change the bucket can't take now waits in the folder for the next look.
    pub fn access<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        let seen = self.look(LOOK_SOON, moved);
        let list = || ACCESS.map(|at| place(&self.dir, at).ok().flatten().and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.len(), m.modified().ok())));
        let (out, changed) = {
            let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
            let was = list();
            let out = run(seen);
            (out, was != list())
        };
        if changed {
            self.certain(moved, |_| ());
        }
        out
    }

    /// With the bucket as it is now, whenever it was last asked: for somebody who is about to come in.
    pub fn certain<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let seen = if self.problem().is_none() { self.settle_and_tell(&mut locked(&self.known), moved).unwrap_or_default() } else { Moved::default() };
        run(seen)
    }

    fn settle_and_tell(&self, k: &mut Known, moved: &dyn Fn(Moved)) -> Result<Moved, String> {
        let mut seen = Moved::default();
        let done = (|| {
            // a request that stopped half way (a bug's panic) left its try here
            if self.own(TRYING)?.exists() {
                self.go_back(k, true)?;
                seen = Moved { space: true, access: true };
            }
            self.settle(k, &mut seen)
        })();
        self.say(done.as_ref().err().cloned());
        if seen != Moved::default() {
            moved(seen);
        }
        done.map(|_| seen)
    }

    /// Settings > Storage.
    pub fn json(&self) -> Json {
        let saved = locked(&self.known).current.saved.clone();
        json!({ "bucket": self.shown, "last_save": { "at": saved.at, "by": saved.by }, "signed_in": self.bucket.signed_in(), "problem": self.problem() })
    }

    /// What the program's first lines say.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    pub fn line(&self) -> String {
        let problem = self.problem().map(|p| format!("\n        {}", p)).unwrap_or_default();
        format!("{}, signed in {}. It is the space's home: private/ and the suggestions still waiting are saved there too; the login token and the rows in data/ are not{}", self.shown, self.bucket.signed_in(), problem)
    }

    /// The page's cookie name ends with this: one for all the servers of a bucket, whatever port each is on,
    /// so a browser that signed in on one is signed in on the next.
    pub fn mark(&self) -> String {
        print(self.shown.as_bytes())[..8].to_string()
    }

    fn problem(&self) -> Option<String> {
        locked(&self.problem).clone()
    }

    fn say(&self, problem: Option<String>) {
        let mut p = locked(&self.problem);
        if problem.is_some() && *p != problem {
            crate::notice(&format!("Bucket  {}", problem.as_deref().unwrap_or_default()));
        }
        *p = problem;
    }

    // --- the bucket ------------------------------------------------------------------------------

    /// `f` until the bucket answers: a busy one is asked for longer than a silent one.
    fn patiently<T>(&self, silent: Duration, mut f: impl FnMut() -> Result<T, Fail>) -> Result<T, Fail> {
        let began = Instant::now();
        let mut wait = Duration::from_millis(150);
        loop {
            let limit = match f() {
                Err(Fail::Unreachable(e)) if began.elapsed() + wait >= silent => return Err(Fail::Unreachable(e)),
                Err(Fail::Busy(e)) if began.elapsed() + wait >= BUSY => return Err(Fail::Busy(e)),
                Err(Fail::Unreachable(_) | Fail::Busy(_)) => wait,
                done => return done,
            };
            pause(limit);
            wait = (wait * 2).min(Duration::from_secs(2));
        }
    }

    fn ask_current(&self, unless: Option<u64>) -> Result<Got, Fail> {
        self.patiently(DOWN, || self.bucket.get(CURRENT, unless, DOWN))
    }

    /// Why nothing can be saved, in words.
    fn down(&self, e: Fail) -> String {
        match e {
            Fail::Refused(why) => format!("{} can't be used, so nothing is saved: {}.", self.shown, why),
            Fail::Busy(why) | Fail::Unreachable(why) => format!("{} can't be reached, so nothing is saved until it answers again ({}).", self.shown, why),
            Fail::Moved => OTHERS.into(),
        }
    }

    /// Each of these files, as its name says it must be.
    fn fetch(&self, names: &[String]) -> Result<Vec<Vec<u8>>, String> {
        self.at_once(names, |name| match self.patiently(DOWN, || self.bucket.get(name, None, ONE_FILE)).map_err(|e| self.down(e))? {
            Got::File { bytes, .. } if is_whole(name, &bytes) => Ok(bytes),
            Got::File { .. } => Err(format!("{}/{} is not the file Lorefile saved there, so nothing was brought in. Put the file back (the bucket may keep older versions).", self.shown, name)),
            _ => Err(format!("{}/{} is gone, so nothing was brought in. Put the file back (the bucket may keep deleted files for a while).", self.shown, name)),
        })
    }

    /// `f` for each, a few at a time; the first error ends it.
    fn at_once<A: Sync, B: Send>(&self, all: &[A], f: impl Fn(&A) -> Result<B, String> + Sync) -> Result<Vec<B>, String> {
        let mut out = Vec::new();
        for some in all.chunks(8) {
            let done: Vec<Result<B, String>> = std::thread::scope(|s| {
                let going: Vec<_> = some.iter().map(|a| s.spawn(|| f(a))).collect();
                going.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("a call to the bucket stopped by itself".into()))).collect()
            });
            for d in done {
                out.push(d?);
            }
        }
        Ok(out)
    }

    fn take_packs(&self, names: &[String]) -> Result<(), String> {
        for (name, pack) in names.iter().zip(self.fetch(names)?) {
            packs::take(&self.dir, &pack).map_err(|e| format!("{}/{} can't be read: {}", self.shown, name, e))?;
        }
        Ok(())
    }

    // --- the folder ------------------------------------------------------------------------------

    fn own(&self, rel: &str) -> Result<PathBuf, String> {
        crate::spaces::own_path(&self.dir, rel).map_err(|e| e.to_string())
    }

    /// This folder's own copy of a file of the bucket: what is put back when a save did not go in.
    fn copy_of(&self, file: &str) -> Result<PathBuf, String> {
        self.own(&format!("{}/{}", FILES, file.replace('/', "~")))
    }

    fn remember(&self, k: &mut Known) -> Result<(), String> {
        k.turn += 1;
        keep(&self.own(KNOWN)?, &serde_json::to_vec(k).map_err(|e| e.to_string())?)?;
        // copies nothing names any more
        let used: HashSet<String> = k.current.files.values().map(|f| f.replace('/', "~")).collect();
        for e in std::fs::read_dir(self.own(FILES)?).into_iter().flatten().flatten() {
            if !used.contains(&*e.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Ok(())
    }

    /// How long the activity log here is. A link in its place is none.
    fn log_bytes(&self) -> u64 {
        std::fs::symlink_metadata(self.dir.join(".lorefile").join(LOG)).ok().filter(|m| m.is_file()).map(|m| m.len()).unwrap_or(0)
    }

    fn try_begins(&self) -> Result<(), String> {
        let had = if self.dir.join(".git").exists() { packs::uncommitted(&self.dir)?.1 } else { BTreeSet::new() };
        keep(&self.own(TRYING)?, &serde_json::to_vec(&Trying { had }).unwrap_or_default())
    }

    fn try_ends(&self) {
        if let Ok(p) = self.own(TRYING) {
            let _ = std::fs::remove_file(p);
        }
    }

    /// A file's print, taken again only when its size or time changed, or when it changed so lately that a
    /// second change could have the same time.
    fn print(&self, path: &Path) -> std::io::Result<String> {
        let m = std::fs::metadata(path)?;
        let (len, time, now) = (m.len(), m.modified().ok(), SystemTime::now());
        if let Some((l, t, at, p)) = locked(&self.prints).get(path) {
            if *l == len && *t == time && time.is_some_and(|t| at.duration_since(t).is_ok_and(|d| d > Duration::from_secs(1))) {
                return Ok(p.clone());
            }
        }
        let p = print(&std::fs::read(path)?);
        locked(&self.prints).insert(path.to_path_buf(), (len, time, now, p.clone()));
        Ok(p)
    }

    /// What the folder has that `c` hasn't.
    fn changes(&self, c: &Current) -> Result<Changes, String> {
        let mut out = Changes::default();
        let heads = packs::heads(&self.dir)?;
        for name in heads.keys().chain(c.branches.keys()) {
            if heads.get(name).map(String::as_str) != c.tip(name) {
                out.branches.insert(name.clone(), heads.get(name).cloned());
            }
        }
        let files = here(&self.dir)?;
        for (at, path) in &files {
            let now = file_for(at, &self.print(path).map_err(|e| format!("reading {}: {}", path.display(), e))?);
            if c.files.get(at) != Some(&now) {
                out.files.insert(at.clone(), Some(path.clone()));
            }
        }
        for at in c.files.keys().filter(|at| !files.contains_key(*at)) {
            if place(&self.dir, at)?.is_some() {
                out.files.insert(at.clone(), None);
            }
        }
        out.log = self.log_bytes() > c.log_bytes();
        Ok(out)
    }

    /// The folder's files are as its last commit has them, so what is saved is what is here: else an error
    /// in words, naming one that isn't.
    fn all_committed(&self) -> Result<(), String> {
        let (mut open, new) = packs::uncommitted(&self.dir)?;
        open.extend(new.into_iter().filter(|p| edit::loader_reads(p)));
        match open.first() {
            None => Ok(()),
            Some(one) => Err(format!("{} was changed in the folder {} and is not in its history, so nothing is saved to {} or brought in from it. Commit the change there with git (git add {}, then git commit), or undo it.{}", one, self.dir.display(), self.shown, one, if open.len() > 1 { format!(" ({} more like it.)", open.len() - 1) } else { String::new() })),
        }
    }

    // --- bringing in, saving, putting back -------------------------------------------------------

    /// When it is time, or something was left here unsaved: ask the bucket, and bring in what is new.
    fn look(&self, every: Duration, moved: &dyn Fn(Moved)) -> Moved {
        let Ok(mut looked) = self.looked.try_lock() else { return Moved::default() };
        let every = if looked.1 { every } else { LOOK_DOWN };
        if looked.0.is_some_and(|at| at.elapsed() < every) {
            return Moved::default();
        }
        // a save is going on: it asks the bucket itself
        let Ok((generation, turn, left)) = self.known.try_lock().map(|k| (k.generation, k.turn, self.changes(&k.current).is_ok_and(|c| !c.is_empty()))) else { return Moved::default() };
        let asked = self.bucket.get(CURRENT, generation, LOOK_LIMIT);
        *looked = (Some(Instant::now()), asked.is_ok());
        match asked {
            Err(e) => {
                self.say(Some(self.down(e)));
                return Moved::default();
            }
            Ok(Got::Same) if !left && self.problem().is_none() => return Moved::default(),
            Ok(_) => {}
        }
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let mut k = locked(&self.known);
        if k.turn != turn {
            return Moved::default();
        }
        self.settle_and_tell(&mut k, moved).unwrap_or_default()
    }

    /// The folder as the bucket is now: what only this folder has is saved (a token made in a terminal, a
    /// commit made with git, everything on the first start), and the news comes in, with `seen` told what
    /// that changed. An error in words when it can't be; nothing is lost then.
    fn settle(&self, k: &mut Known, seen: &mut Moved) -> Result<(), String> {
        for again in 0..TRIES {
            let found = self.ask_current(k.generation.filter(|g| *g > 0)).map_err(|e| self.down(e))?;
            let news = match found {
                Got::File { generation, bytes } => Some((generation, Current::read(&bytes).map_err(|e| format!("{} can't be used: {}", self.shown, e))?)),
                Got::Nothing if k.generation != Some(0) => return Err(format!("{} has no current.json any more, so nothing is saved. Put the file back (the bucket may keep deleted files for a while); or, to fill the bucket again from {}, stop this server, delete .lorefile/bucket there and start it again.", self.shown, self.dir.display())),
                _ => None,
            };
            // nothing is checked out yet in a folder that is about to be filled
            let filling = k.current.main_tip().is_none() && k.generation != Some(0);
            if !filling {
                self.all_committed()?;
                // somebody cut the activity log here: it is the bucket's again
                if self.log_bytes() < k.current.log_bytes() {
                    let pieces: Vec<String> = k.current.log.iter().map(|p| p.file.clone()).collect();
                    keep(&self.own(LOG)?, &self.fetch(&pieces)?.concat())?;
                }
            }
            let left = self.changes(&k.current)?;
            if let Some((_, theirs)) = &news {
                seen.access |= self.line_up_access(k, theirs, &left)?;
            }
            match news {
                None if left.is_empty() => return Ok(()),
                Some((generation, theirs)) if left.is_empty() || filling => {
                    *seen |= self.bring(k, theirs, generation)?;
                    if left.is_empty() {
                        return Ok(());
                    }
                }
                news => match self.only_forward(&k.current, &left).map_err(Stop::Said).and_then(|_| self.save(k, How::Left { alone: again > 0 })) {
                    Ok(()) => {}
                    Err(Stop::Said(why)) => return Err(why),
                    Err(Stop::Moved) => {
                        if let Some(what) = news.and_then(|(_, t)| twice(&k.current, &t, &left)) {
                            return Err(format!("{} was changed in the folder {} outside Lorefile, and differently in {}, so nothing is saved or brought in. Keep a copy of what is here, stop this server, and start it with an empty folder.", what, self.dir.display(), self.shown));
                        }
                        pause(AGAIN);
                    }
                },
            }
        }
        Err(OTHERS.into())
    }

    /// What something else did to a branch here only adds to it: a branch set back or taken away in this
    /// folder would take other people's work out of the bucket.
    fn only_forward(&self, was: &Current, left: &Changes) -> Result<(), String> {
        for (name, tip) in &left.branches {
            let Some(old) = was.tip(name) else { continue };
            let on = tip.as_ref().is_some_and(|t| crate::history::current().is_ancestor(&self.dir, old, t).unwrap_or(false));
            if !on {
                return Err(format!("the branch {} was set back or taken away in the folder {} outside Lorefile, so nothing is saved to {} or brought in from it. Put it back there with git: git {} {}", name, self.dir.display(), self.shown, if *name == was.main { "reset --hard".to_string() } else { format!("branch -f {}", name) }, old));
            }
        }
        Ok(())
    }

    /// Who may come in changed here and in the bucket: the folder gets both changes, as one of its own on
    /// top of the bucket's. Returns whether that was so.
    fn line_up_access(&self, k: &mut Known, theirs: &Current, left: &Changes) -> Result<bool, String> {
        let mut any = false;
        for at in ACCESS.into_iter().chain(SEEN.map(|(name, _)| name)) {
            let (Some(Some(path)), Some(file)) = (left.files.get(at), theirs.files.get(at)) else { continue };
            if k.current.files.get(at) == Some(file) {
                continue;
            }
            self.fetch_copies(&[file])?;
            let base = k.current.files.get(at).and_then(|f| self.read_copy(f).ok()).unwrap_or_default();
            let ours = std::fs::read(path).map_err(|e| format!("reading {}: {}", path.display(), e))?;
            keep(path, &line_up(&base, &ours, &self.read_copy(file)?))?;
            k.current.files.insert(at.to_string(), file.clone());
            any |= ACCESS.contains(&at);
        }
        Ok(any)
    }

    /// Who may come in is the bucket's to say when a folder comes to it, or comes back: a list of this
    /// folder's own could bring back somebody who was removed since. It is kept aside.
    fn take_access(&self, k: &mut Known, theirs: &Current) -> Result<(), String> {
        for (at, file) in ACCESS.into_iter().filter_map(|at| theirs.files.get(at).map(|f| (at, f))) {
            let Some(path) = place(&self.dir, at)? else { continue };
            self.fetch_copies(&[file])?;
            let (here, new) = (std::fs::read(&path).ok(), self.read_copy(file)?);
            if let Some(old) = here.filter(|h| *h != new) {
                keep(&self.aside()?.join(at), &old)?;
            }
            keep(&path, &new)?;
            k.current.files.insert(at.to_string(), file.clone());
        }
        Ok(())
    }

    /// This folder's own copies of these files of the bucket, fetched when they aren't here yet.
    fn fetch_copies(&self, files: &[&String]) -> Result<(), String> {
        let want: Vec<String> = files.iter().filter(|f| self.copy_of(f).is_ok_and(|p| !p.exists())).map(|f| f.to_string()).collect();
        want.iter().zip(self.fetch(&want)?).try_for_each(|(f, bytes)| keep(&self.copy_of(f)?, &bytes))
    }

    fn read_copy(&self, file: &str) -> Result<Vec<u8>, String> {
        let p = self.copy_of(file)?;
        std::fs::read(&p).map_err(|e| format!("reading {}: {}", p.display(), e))
    }

    /// Bring the folder, which is as `k` says, to `theirs`.
    fn bring(&self, k: &mut Known, theirs: Current, generation: u64) -> Result<Moved, String> {
        let was = &k.current;
        if was.main != theirs.main {
            return Err(format!("{} has {} as its main branch and this folder {}: start with an empty folder", self.shown, theirs.main, was.main));
        }
        // everything is fetched before anything is changed
        let have: HashSet<&String> = was.branches.values().flat_map(|b| &b.packs).collect();
        let new: BTreeSet<&String> = theirs.branches.values().flat_map(|b| &b.packs).filter(|p| !have.contains(p)).collect();
        self.take_packs(&new.into_iter().cloned().collect::<Vec<_>>())?;
        if let Some((name, _)) = theirs.branches.iter().find(|(_, b)| !packs::has(&self.dir, &b.tip)) {
            return Err(format!("{} can't be used: its packs don't have the branch {}", self.shown, name));
        }
        if let Some(tip) = theirs.main_tip() {
            self.names_fit(tip, &theirs.files).map_err(|e| format!("{} can't be brought in: {}.", self.shown, e))?;
        }
        let mut seen = Moved::default();
        let mut files: Vec<(PathBuf, Option<&String>)> = Vec::new();
        for at in was.files.keys().chain(theirs.files.keys().filter(|f| !was.files.contains_key(*f))).filter(|f| was.files.get(*f) != theirs.files.get(*f)) {
            let (Some(path), file) = (place(&self.dir, at)?, theirs.files.get(at)) else { continue };
            // a file nobody knew of is in the way
            if !was.files.contains_key(at) && path.exists() && self.print(&path).ok().map(|p| file_for(at, &p)).as_ref() != file {
                return Err(format!("{} is in the folder {} already, and {} brings another one. Move it away and start again.", at, self.dir.display(), self.shown));
            }
            let who = ACCESS.contains(&at.as_str());
            seen |= Moved { space: !who && !SEEN.iter().any(|(name, _)| name == at), access: who };
            files.push((path, file));
        }
        self.fetch_copies(&files.iter().filter_map(|(_, f)| *f).collect::<Vec<_>>())?;
        let log = self.log_as(was, &theirs)?;
        self.try_begins()?;
        let done = (|| {
            let _writing = edit::Writing::start(&self.dir);
            for name in std::iter::once(&was.main).chain(was.branches.keys()).chain(theirs.branches.keys()).filter(|n| was.tip(n) != theirs.tip(n)) {
                seen.space = true;
                match theirs.tip(name) {
                    Some(tip) if *name == was.main => packs::lay(&self.dir, tip).map_err(|e| format!("{} can't be brought in: {}.", self.shown, e))?,
                    tip => packs::point(&self.dir, name, tip)?,
                }
            }
            // what goes away first: a file whose name only changed its capitals is one file on a Mac
            for (path, file) in files.iter().filter(|(_, f)| f.is_none()).chain(files.iter().filter(|(_, f)| f.is_some())) {
                self.put_file(path, file.map(|f| self.read_copy(f)).transpose()?.as_deref())?;
            }
            match &log {
                Some(log) => keep(&self.own(LOG)?, log),
                None => Ok(()),
            }
        })();
        if let Err(e) = done {
            // a folder that was being filled is moved aside by the next start
            if was.main_tip().is_some() {
                self.go_back(k, false)?;
            }
            return Err(e);
        }
        k.current = theirs;
        k.generation = Some(generation);
        self.remember(k)?;
        self.try_ends();
        Ok(seen)
    }

    /// No two files of the space, `main`'s and those under `private/`, are one on a Mac.
    fn names_fit<T>(&self, main: &str, files: &BTreeMap<String, T>) -> Result<(), String> {
        let tree = crate::history::plain_files(crate::history::current(), &self.dir, main)?;
        match crate::history::taken_for_one(tree.iter().chain(files.keys().filter(|f| f.starts_with("private/"))).map(String::as_str)) {
            None => Ok(()),
            Some((a, b)) => Err(one_name(&a, &b)),
        }
    }

    fn put_file(&self, path: &Path, to: Option<&[u8]>) -> Result<(), String> {
        let done = match to {
            Some(bytes) if path.starts_with(self.dir.join("private")) => std::fs::create_dir_all(path.parent().unwrap_or(&self.dir)).and_then(|_| edit::write_beside(path, bytes, edit::Perms::AsItWas)),
            Some(bytes) => return keep(path, bytes),
            None => std::fs::remove_file(path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
        };
        done.map_err(|e| format!("writing {}: {}", path.display(), e))
    }

    /// The activity log as `theirs` has it, with what only this folder has at its end; `None` when it is that.
    fn log_as(&self, was: &Current, theirs: &Current) -> Result<Option<Vec<u8>>, String> {
        let path = self.own(LOG)?;
        if was.log == theirs.log {
            return Ok(None);
        }
        // the pieces that are here already are cut out of the file
        let here = std::fs::read(&path).unwrap_or_default();
        let whole = here.len() as u64 >= was.log_bytes();
        let mut at = 0;
        let mut have: HashMap<&String, &[u8]> = HashMap::new();
        for p in was.log.iter().filter(|_| whole) {
            let part = &here[at..at + p.bytes as usize];
            if is_whole(&p.file, part) {
                have.insert(&p.file, part);
            }
            at += p.bytes as usize;
        }
        let want: Vec<String> = theirs.log.iter().map(|p| &p.file).filter(|f| !have.contains_key(f)).cloned().collect();
        let come: HashMap<&String, Vec<u8>> = want.iter().zip(self.fetch(&want)?).collect();
        let mut out = Vec::new();
        for p in &theirs.log {
            let part = have.get(&p.file).copied().or(come.get(&p.file).map(Vec::as_slice)).unwrap_or_default();
            if part.len() as u64 != p.bytes {
                return Err(format!("{} can't be used: its current.json is wrong about {}", self.shown, p.file));
            }
            out.extend_from_slice(part);
        }
        out.extend_from_slice(here.get(at..).filter(|_| whole).unwrap_or_default());
        Ok(Some(out))
    }

    /// Save what the folder has that the bucket hasn't: the new files first, under names nobody reads yet,
    /// then the one swap.
    fn save(&self, k: &mut Known, how: How) -> Result<(), Stop> {
        let said = Stop::Said;
        if matches!(how, How::Request { .. }) && self.all_committed().is_err() {
            return Err(said("The change could not be put into the space's history, so it was not saved. Is the server's disk full?".into()));
        }
        let c = self.changes(&k.current).map_err(said)?;
        if c.is_empty() {
            return Ok(());
        }
        let (may_pack, alone) = (matches!(how, How::Request { pack: true }), matches!(how, How::Left { alone: true }));
        let was = k.current.clone();
        let mut mine = Mine { checked: matches!(how, How::Request { .. }), alone, ..Default::default() };
        let mut up: Vec<(String, Vec<u8>)> = Vec::new();
        let heads = packs::heads(&self.dir).map_err(said)?;
        let main = heads.get(&was.main).ok_or_else(|| Stop::Said(format!("this folder has no branch {} any more, so nothing is saved", was.main)))?;
        if c.branches.contains_key(&was.main) || c.files.keys().any(|f| f.starts_with("private/")) {
            let kept = here(&self.dir).map_err(said)?;
            self.names_fit(main, &kept).map_err(|e| Stop::Said(format!("This was not saved: {}.", e)))?;
        }
        for (name, tip) in c.branches {
            let Some(tip) = tip else {
                mine.branches.insert(name, None);
                continue;
            };
            let old = was.branches.get(&name);
            let mut b = old.cloned().unwrap_or_default();
            let whole = may_pack && b.packs.len() >= MANY;
            let is_main = name == was.main;
            let pack = match (whole, is_main) {
                // every branch's, so nothing one of them leaned on is left out
                (true, true) => packs::pack(&self.dir, &heads.values().map(String::as_str).collect::<Vec<_>>(), &[]),
                (true, false) => packs::pack(&self.dir, &[&tip], &[main]),
                // on packs somebody may have put into one since: with all it needs
                _ if alone => packs::pack(&self.dir, &[&tip], &[]),
                (false, true) => packs::pack(&self.dir, &[&tip], &old.map(|b| b.tip.as_str()).into_iter().collect::<Vec<_>>()),
                (false, false) => packs::pack(&self.dir, &[&tip], &old.map(|b| b.tip.as_str()).into_iter().chain([main.as_str()]).collect::<Vec<_>>()),
            }
            .map_err(said)?;
            if whole {
                b.packs.clear();
                mine.whole = true;
            }
            if let Some(pack) = pack {
                let file = format!("{}/{}.pack", name, print(&pack));
                if !b.packs.contains(&file) {
                    b.packs.push(file.clone());
                }
                up.push((file, pack));
            }
            b.tip = tip;
            mine.branches.insert(name, Some(b));
        }
        let mut copies: Vec<(String, Vec<u8>)> = Vec::new();
        for (at, path) in c.files {
            let bytes = path.map(|p| std::fs::read(&p).map_err(|e| Stop::Said(format!("reading {}: {}", p.display(), e)))).transpose()?;
            let file = bytes.as_ref().map(|b| file_for(&at, &print(b)));
            copies.extend(file.clone().zip(bytes));
            mine.files.insert(at, file);
        }
        up.extend(copies.iter().cloned());
        let mut by = None;
        if c.log {
            let all = std::fs::read(self.own(LOG).map_err(said)?).map_err(|e| Stop::Said(e.to_string()))?;
            mine.whole_log = may_pack && was.log.len() >= MANY;
            let piece = if mine.whole_log { all } else { all[was.log_bytes() as usize..].to_vec() };
            by = who(&piece);
            let file = format!("state/{}.jsonl", print(&piece));
            mine.piece = Some(Piece { file: file.clone(), bytes: piece.len() as u64 });
            up.push((file, piece));
        }
        // named by what they hold: one that is there already is the same one
        self.at_once(&up, |(name, bytes)| match self.patiently(DOWN, || self.bucket.put(name, bytes, 0, ONE_FILE)) {
            Ok(_) | Err(Fail::Moved) => Ok(()),
            Err(e) => Err(format!("This was not saved. {}", self.down(e))),
        })
        .map_err(said)?;
        // when somebody was last here is no save of theirs
        let saved = match by {
            None if mine.branches.is_empty() && !was.saved.at.is_empty() => was.saved.clone(),
            by => Saved { at: crate::proposals::now(), by: by.unwrap_or_else(|| "Lorefile".into()) },
        };
        let (generation, now) = self.swap(k.generation, &was, &mine, &saved)?;
        // the folder has what it knew and this save; somebody else's news comes with the next look
        k.current = now.unwrap_or_else(|| mine.on(&was, &saved, None));
        k.generation = generation;
        // it is in the bucket, whatever this folder's notes say: a server that starts reads it there
        let noted = copies.iter().try_for_each(|(file, bytes)| keep(&self.copy_of(file)?, bytes)).and_then(|_| self.remember(k));
        if let Err(e) = noted {
            crate::notice(&format!("Bucket  {}", e));
        }
        Ok(())
    }

    /// The one step that counts: `current.json` with this save on top, only if it is still the version this
    /// was made on. If only other things moved, on top of those. Returns the version and the file when it is
    /// this folder's whole news, and neither when others' changes are in it too.
    fn swap(&self, generation: Option<u64>, was: &Current, mine: &Mine, saved: &Saved) -> Result<(Option<u64>, Option<Current>), Stop> {
        let mut id = [0; 12];
        getrandom::getrandom(&mut id).map_err(|e| Stop::Said(e.to_string()))?;
        let id = crate::serve::base64url(&id);
        let began = Instant::now();
        let mut base = generation.map(|g| (g, was.clone()));
        let (mut unsure, mut wait) = (false, Duration::from_millis(150));
        loop {
            let mut why = None;
            if let Some((g, on)) = &base {
                let next = mine.on(on, saved, Some(&id));
                match self.bucket.put(CURRENT, &next.text(), *g, DOWN) {
                    Ok(new) => return Ok(if on == was { (Some(new), Some(next)) } else { (None, None) }),
                    Err(Fail::Moved) => {}
                    Err(Fail::Busy(e)) => why = Some(Fail::Busy(e)),
                    Err(Fail::Unreachable(e)) => {
                        unsure = true;
                        why = Some(Fail::Unreachable(e));
                    }
                    Err(Fail::Refused(_)) if unsure => return Err(Stop::Said(UNSURE.into())),
                    Err(Fail::Refused(e)) => return Err(Stop::Said(format!("This was not saved. {}", self.down(Fail::Refused(e))))),
                }
            }
            if !matches!(why, Some(Fail::Busy(_))) {
                match self.bucket.get(CURRENT, None, DOWN) {
                    Ok(Got::File { generation: g, bytes }) => {
                        let now = Current::read(&bytes).map_err(|e| Stop::Said(format!("{} can't be used: {}", self.shown, e)))?;
                        if now.saves.contains(&id) {
                            return Ok((None, None));
                        }
                        if base.as_ref().is_none_or(|(b, _)| *b != g) {
                            // it moved, so a swap still on its way can't go in any more
                            unsure = false;
                            if mine.clashes(was, &now) {
                                return Err(Stop::Moved);
                            }
                            base = Some((g, now));
                            why = None;
                        }
                    }
                    Ok(_) if base.as_ref().is_some_and(|(g, _)| *g == 0) => {}
                    Ok(_) => return Err(Stop::Said(format!("This was not saved: {} has no current.json any more.", self.shown))),
                    Err(e) => why = Some(e),
                }
            }
            let Some(e) = why else { continue };
            if began.elapsed() + wait >= if matches!(e, Fail::Unreachable(_)) { DOWN * 2 } else { BUSY } {
                return Err(Stop::Said(if unsure { UNSURE.into() } else { format!("This was not saved. {}", self.down(e)) }));
            }
            pause(wait);
            wait = (wait * 2).min(Duration::from_secs(2));
        }
    }

    /// Put the folder back to what `k` says it has: a save that did not go in, or a step a server died in.
    /// `found`: nobody knows who was here since, so a text git doesn't have is kept aside first.
    fn go_back(&self, k: &Known, found: bool) -> Result<(), String> {
        let trying: Trying = std::fs::read(self.own(TRYING)?).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        let aside = self.aside()?;
        let _writing = edit::Writing::start(&self.dir);
        let c = &k.current;
        let kept = match c.main_tip() {
            Some(tip) => packs::go_back(&self.dir, tip, &trying.had, found.then_some(aside.as_path()))?,
            None => Vec::new(),
        };
        if !kept.is_empty() {
            crate::notice(&format!("Bucket  {} had changes that were never saved; a copy is in {}", kept.join(", "), aside.display()));
        }
        let now = self.changes(c)?;
        for name in now.branches.keys() {
            packs::point(&self.dir, name, c.tip(name))?;
        }
        let (back, gone): (Vec<&String>, Vec<&String>) = now.files.keys().partition(|at| c.files.contains_key(*at));
        for at in gone.into_iter().chain(back) {
            let Some(path) = place(&self.dir, at)? else { continue };
            self.put_file(&path, c.files.get(at).map(|f| self.read_copy(f)).transpose()?.as_deref())?;
        }
        if now.log {
            std::fs::OpenOptions::new().write(true).open(self.own(LOG)?).and_then(|f| f.set_len(c.log_bytes())).map_err(|e| format!("writing the activity log: {}", e))?;
        }
        self.try_ends();
        Ok(())
    }
}

/// The first thing changed both here (`left`) and in the bucket since `was`, and not to the same.
fn twice(was: &Current, theirs: &Current, left: &Changes) -> Option<String> {
    let branch = left.branches.iter().find(|(n, to)| was.tip(n) != theirs.tip(n) && to.as_deref() != theirs.tip(n)).map(|(n, _)| n);
    branch.or_else(|| left.files.keys().find(|f| was.files.get(*f) != theirs.files.get(*f))).cloned()
}

/// Who the last line of a piece of the activity log is by, as History says it: "Sam", "Claude".
fn who(log: &[u8]) -> Option<String> {
    let last = log.split(|b| *b == b'\n').rfind(|l| !l.is_empty())?;
    let who = serde_json::from_slice::<Json>(last).ok()?["who"].as_str()?.to_string();
    Some(crate::branch::who_words(&who))
}

#[cfg(test)]
mod tests {
    use super::super::stand_in::StandIn;
    use super::*;
    use crate::history::Ident;

    /// A commit somebody made on Linux, with two files that are one on a Mac: it is brought in nowhere, and
    /// what was there stays.
    #[test]
    fn two_names_that_are_one_file_on_a_mac_stop_the_news() {
        let at = std::env::temp_dir().join(format!("lorefile-bucket-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("a/types")).unwrap();
        std::fs::write(at.join("a/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        std::fs::write(at.join("a/types/shift.yaml"), "entity: Shift\n").unwrap();
        let b = StandIn::start();
        let open = |dir: &str| Home::with(&at.join(dir), "gs://restaurant/hr".into(), Box::new(google::Google::at(&b.url, "hr/")));
        let a = open("a").map_err(|e| panic!("{}", e)).unwrap();
        let dir = edit::canon(&at.join("a"));
        let current = || serde_json::from_slice::<Json>(&b.files()["hr/current.json"]).unwrap();
        let good = current();
        let was = good["branches"]["main"]["tip"].as_str().unwrap().to_string();
        let sam = Ident::new("Sam", "sam@localhost");
        for (file, other) in [("types/Shift.yaml", "types/shift.yaml"), ("Types/rota.yaml", "types")] {
            let tip = crate::history::current().commit_tree(&dir, &was, &[&was], &[(file.into(), Some("entity: Other\n".into()))], &sam, None, "On Linux").unwrap();
            let pack = packs::pack(&dir, &[&tip], &[&was]).unwrap().unwrap();
            let name = format!("main/{}.pack", print(&pack));
            b.put(&format!("hr/{}", name), &pack);
            let mut bad = good.clone();
            bad["branches"]["main"]["tip"] = json!(tip);
            bad["branches"]["main"]["packs"].as_array_mut().unwrap().push(json!(name));
            b.put("hr/current.json", bad.to_string().as_bytes());
            let said = open("new").err().unwrap();
            assert!(said.contains(other) && said.contains(file.split('/').next().unwrap()) && said.contains("are one file to a Mac"), "{}", said);
            assert!(!at.join("new/ontology.yaml").exists());
            let said = a.write(&|_| {}, |_| ()).unwrap_err();
            assert!(said.contains("are one file to a Mac"), "{}", said);
            assert_eq!(std::fs::read_to_string(dir.join("types/shift.yaml")).unwrap(), "entity: Shift\n");
            assert_eq!(packs::heads(&dir).unwrap()["main"], was);
        }
        b.put("hr/current.json", good.to_string().as_bytes());
        a.write(&|_| {}, |_| ()).unwrap();
        let _ = std::fs::remove_dir_all(&at);
    }
}
