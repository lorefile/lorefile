//! The order of things: what is new comes in, a request is answered, what it changed is saved, and only
//! then the answer leaves.
//!
//! A server that dies between two steps loses no save and leaves no half of one. Before the folder is
//! changed, `trying.json` says so; after, `known.json` says what the folder has, as the bucket has it.
//! A server that starts and finds `trying.json` puts the folder back to what `known.json` says, then
//! brings in the bucket as always: a save whose swap went in is there, one whose swap didn't never was.

use super::current::{file_for, file_ok, here, emptied, is_whole, lazy, line_up, log_line_up, new_people, of_workspace, one_name, only_here, piece_at, place, print, taken_off, without, Branch, Current, Mine, Piece, Saved, Who, ACCESS, SEEN, SPACES, TEAM_LOG, USAGE};
mod meet;
mod workspace;
pub use workspace::Home;
pub(crate) use workspace::{listed, relist, unlist};

use super::{google, most, time_for, Bucket, Fail, Got, Moved, KNOWN, TRYING};
use crate::edit;
use crate::history::packs;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime};

const CURRENT: &str = "current.json";
const FILES: &str = "bucket/files";
/// The lists somebody can also change outside this server's requests, and the lock of each.
const LISTS: [(&str, &str); 2] = [("team.json", crate::team::LOCK), ("tokens.json", crate::tokens::LOCK)];
/// The files that list whoever may come in: people, tokens, the apps that signed in.
const LISTED: [&str; 3] = ["team.json", "tokens.json", "oauth.json"];
const LOG: &str = "activity.jsonl";

/// Reads ask the bucket for news at most this often, and this often while it doesn't answer.
const LOOK: Duration = Duration::from_secs(2);
const LOOK_DOWN: Duration = Duration::from_secs(10);
/// How often at most it is asked because somebody shows a sign-in this server doesn't know.
const LOOK_SOON: Duration = Duration::from_millis(200);
/// How long a read waits for the bucket before it goes on with what is here.
const LOOK_LIMIT: Duration = Duration::from_secs(3);
/// How long a save waits for a bucket that gives no answer, and for one that is busy. Everybody who reads
/// waits with it. (A file gets the time its size needs: `time_for`.)
const DOWN: Duration = Duration::from_secs(5);
const BUSY: Duration = Duration::from_secs(10);
/// How long the first start in a folder waits for an answer: nobody is kept from anything yet, and a new
/// server on Google Cloud may have no account for its first seconds.
const START: Duration = Duration::from_secs(15);
/// How often a request is answered again because others saved the same thing first, and the wait before
/// it: short and never longer, as each time somebody else was faster.
const TRIES: u32 = 20;
const AGAIN: Duration = Duration::from_millis(30);
/// After this many, a branch's packs and the log's pieces are put into one.
const MANY: usize = 50;

/// What a save that could not be finished says. The page never says "saved" for one.
const OTHERS: &str = "Others are saving the same thing right now, so this was not saved. Try again in a moment.";
const UNSURE: &str = "The bucket stopped answering in the middle of this save, so Lorefile can't say whether it went in. Look again in a minute before you make the change a second time.";

/// What begins the sentence for a bucket that was emptied and filled since this folder knew it.
const FILLED_ANEW: &str = "Somebody emptied and filled ";

/// What the folder has, as the bucket has it.
#[derive(Serialize, Deserialize)]
struct Known {
    bucket: String,
    /// The version of `current.json` this is; `None` when the bucket has more than this by now, and 0 while
    /// it has none.
    generation: Option<u64>,
    current: Current,
    /// This is the folder's first save, written down before it was sent: nobody knows yet whether it went in.
    #[serde(default)]
    first: bool,
    /// The lists in saves that were cut off: one of them may be in the bucket. Whoever is on one and not on
    /// the list here was taken off since.
    #[serde(default)]
    perhaps: BTreeMap<String, BTreeSet<String>>,
    /// Goes up with each change: a look that took its time sees that it is out of date.
    #[serde(skip)]
    turn: u64,
    /// When the lists of who may come in were last the bucket's own, whatever became of the rest.
    #[serde(skip)]
    sure: Option<Instant>,
    /// This folder is a space of a workspace (slice B): its lists, if it keeps them, are in the workspace's folder,
    /// so a server started on this folder alone would take them for deleted.
    #[serde(default)]
    workspace: bool,
}

impl Known {
    fn new(bucket: &str) -> Known {
        Known { bucket: bucket.to_string(), generation: None, current: Current::default(), first: false, perhaps: BTreeMap::new(), turn: 0, sure: None, workspace: false }
    }
}

/// What is being done to the folder, for as long as it is (`trying.json`).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
enum Step {
    /// It was empty and is being filled (`Book::fill`).
    Fill,
    /// Only the lists of who may come in, and what is known of them, change.
    Lists,
    /// All of it may.
    All,
}

/// What to leave alone when the folder is put back.
#[derive(Serialize, Deserialize)]
struct Trying {
    step: Step,
    /// The new files that were there before.
    had: BTreeSet<String>,
    /// The lists somebody had changed in a terminal just before, so that the bucket doesn't have the change
    /// yet: what it has, and the list to put back in its place.
    left: BTreeMap<String, (Option<String>, String)>,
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
    /// What can't be saved, with why.
    cant: Vec<(PathBuf, String)>,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.branches.is_empty() && self.files.is_empty() && !self.log && self.cant.is_empty()
    }
}

/// A file's size and time, when its print was taken, and the print.
type Print = (u64, Option<SystemTime>, SystemTime, String);

/// Where a space's lists of who may come in are kept (slice B).
pub(super) enum Lists {
    /// In its own folder: a space alone, as before workspaces.
    Own,
    /// In the workspace's folder: the first space of a workspace.
    At(PathBuf),
    /// Nowhere: any other space of a workspace, which keeps none of them.
    None,
}

/// How a space sits on its server.
pub(super) struct Shape {
    pub lists: Lists,
    /// The lock of the working copy: one for every space of a workspace, as reads of one space read the spaces
    /// it builds on (decision 11).
    pub gate: Arc<RwLock<()>>,
}

impl Shape {
    /// A space alone, with a lock of its own.
    pub fn alone() -> Shape {
        Shape { lists: Lists::Own, gate: Arc::default() }
    }
}

pub struct Book {
    shown: String,
    bucket: Arc<dyn Bucket>,
    /// What brings a settled suggestions' piece when something asks for it (0.4.24), on the list `ASKED` while
    /// this Book lives.
    asked: Arc<Asked>,
    dir: PathBuf,
    /// Reads share it. Whoever changes the folder has it alone: a save, bringing in news, putting a try back.
    /// Always taken before `known`. Every space of a workspace has the same one.
    gate: Arc<RwLock<()>>,
    /// The folder whose `.lorefile/` holds the lists of who may come in, and the list of spaces; `None` for a space
    /// of a workspace other than the first.
    lists: Option<PathBuf>,
    /// The space is alone on its server, as before workspaces: nothing beside its folder is read.
    alone: bool,
    known: Mutex<Known>,
    /// When the bucket was last asked by a read, and whether it answered. Held while one read asks; the
    /// others go on with what is here.
    looked: Mutex<(Option<Instant>, bool)>,
    /// What is wrong, for the page: nothing is saved until it is settled.
    problem: Mutex<Option<String>>,
    prints: Mutex<HashMap<PathBuf, Print>>,
    /// The first settling is over: the start's own lines have said who can sign in.
    started: AtomicBool,
    /// The whole history is too large for one file of the bucket, so its packs are not put into one.
    apart: AtomicBool,
    faults: Faults,
    /// Held for as long as this server runs.
    _mine: std::fs::File,
}

/// What a test makes go wrong where no bucket can (#118): a process that runs out of open files halfway
/// through filling a folder, and again while it empties the folder. Set by src/bucket/tests.rs, or in a debug
/// build by `LOREFILE_TEST_BUCKET_FAULT=fill:3,empty:9`: the third step of a fill fails, and the next nine
/// tries to empty the folder. Nothing in a release build.
#[derive(Default)]
pub(super) struct Faults {
    /// Steps of a fill until one fails; 0: none does.
    pub(super) fill: AtomicUsize,
    /// How many tries to empty the folder fail.
    pub(super) empty: AtomicUsize,
    /// A fill is going on: the steps of one count.
    filling: AtomicBool,
}

impl Faults {
    fn from_env() -> Faults {
        let f = Faults::default();
        let said = if cfg!(debug_assertions) { std::env::var("LOREFILE_TEST_BUCKET_FAULT").unwrap_or_default() } else { String::new() };
        for (what, n) in said.split(',').filter_map(|p| p.split_once(':')) {
            let n = n.trim().parse().unwrap_or(0);
            match what.trim() {
                "fill" => f.fill.store(n, Relaxed),
                "empty" => f.empty.store(n, Relaxed),
                _ => {}
            }
        }
        f
    }

    /// One step of a fill: the error of a process out of open files, when it is the one to fail.
    fn fill_step(&self) -> std::io::Result<()> {
        if !self.filling.load(Relaxed) {
            return Ok(());
        }
        match self.fill.load(Relaxed) {
            0 => Ok(()),
            1 => {
                self.fill.store(0, Relaxed);
                Err(out_of_files())
            }
            n => {
                self.fill.store(n - 1, Relaxed);
                Ok(())
            }
        }
    }

    /// One try to empty the folder.
    fn empty_step(&self) -> std::io::Result<()> {
        match self.empty.load(Relaxed) {
            0 => Ok(()),
            n => {
                self.empty.store(n - 1, Relaxed);
                Err(out_of_files())
            }
        }
    }
}

/// What the system says to a process that has run out of open files.
fn out_of_files() -> std::io::Error {
    std::io::Error::from_raw_os_error(if cfg!(windows) { 4 } else { 24 })
}

#[cfg(test)]
pub(super) fn out_of_files_said() -> String {
    out_of_files().to_string()
}

impl Drop for Book {
    fn drop(&mut self) {
        if self.alone {
            crate::rules::forget_alone(&self.dir);
        }
    }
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

/// The space needs no other: one beside it would not be in the bucket.
fn stands_alone(dir: &Path, shown: &str) -> Result<(), String> {
    match crate::compose::base_dirs(dir).first() {
        Some(base) => Err(format!("this space uses {}, a space beside it, which {} would not have: a new server could not read this one", base.display(), shown)),
        None => Ok(()),
    }
}

/// The locks of a server that was killed. In a working copy (`ours`) nobody else takes them, as the folder is
/// ours now; only the lists of who may come in are changed from outside too. Those locks, and every lock in a
/// folder that isn't a working copy yet, stay while whoever made them runs.
fn old_locks(dir: &Path, ours: bool) {
    for e in std::fs::read_dir(dir.join(".lorefile")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let by = || std::fs::read_to_string(e.path()).ok().and_then(|t| t.trim().parse().ok());
        // whoever makes one writes their number into it at once, unless they were killed right there
        let soon = || {
            std::thread::sleep(Duration::from_millis(100));
            by()
        };
        let theirs = || (!ours || LISTS.iter().any(|(_, lock)| *lock == name)) && by().or_else(soon).is_some_and(runs);
        if name.ends_with(".lock") && !theirs() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Whether another process has this number now.
fn runs(pid: u32) -> bool {
    #[cfg(unix)]
    // SAFETY: with the signal 0, `kill` sends nothing and only says whether there is such a process.
    let gone = unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    #[cfg(not(unix))]
    let gone = false;
    pid != std::process::id() && !gone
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

/// What brings a settled suggestions' piece (0.4.24) into the folder of one Book, without the Book itself: a read or
/// a write may ask while the Book holds its own locks.
struct Asked {
    bucket: Arc<dyn Bucket>,
    dir: PathBuf,
    shown: String,
}

/// Each folder a Book of this process keeps, by the folder's real name.
static ASKED: LazyLock<Mutex<HashMap<PathBuf, Weak<Asked>>>> = LazyLock::new(Default::default);

/// `crate::bucket::bring_settled`.
pub(super) fn bring_settled(dir: &Path, piece: &str) -> Option<Result<(), String>> {
    let asked = {
        let mut all = locked(&ASKED);
        all.retain(|_, a| a.strong_count() > 0);
        all.get(&edit::canon(dir)).and_then(Weak::upgrade)?
    };
    Some(asked.bring(piece))
}

impl Asked {
    /// The piece's file, as `current.json` named it when this folder last heard from the bucket, written into the
    /// folder once it is what its name says.
    fn bring(&self, piece: &str) -> Result<(), String> {
        let at = piece_at(piece);
        let known = std::fs::read(self.dir.join(".lorefile").join(KNOWN)).map_err(|e| format!("reading what this folder knows of {}: {}", self.shown, e))?;
        let known: Json = serde_json::from_slice(&known).map_err(|e| format!("reading what this folder knows of {}: {}", self.shown, e))?;
        let Some(file) = known["current"]["files"][at.as_str()].as_str().filter(|f| file_ok(f)).map(str::to_string) else {
            return Err(format!("{} names no {}", self.shown, at));
        };
        let began = Instant::now();
        let mut wait = Duration::from_millis(150);
        let bytes = loop {
            match self.bucket.get(&file, None, DOWN) {
                Ok(Got::File { bytes, .. }) if is_whole(&file, &bytes) => break bytes,
                Ok(Got::File { .. }) => return Err(format!("{}/{} is not the file Lorefile saved there", self.shown, file)),
                Ok(_) => return Err(format!("{}/{} is gone", self.shown, file)),
                Err(Fail::Busy(_) | Fail::Unreachable(_)) if began.elapsed() + wait < DOWN => pause(wait),
                Err(Fail::Busy(e) | Fail::Unreachable(e) | Fail::Refused(e)) => return Err(format!("{} didn't give {} ({})", self.shown, file, e)),
                Err(Fail::Moved) => return Err(format!("{} didn't give {}", self.shown, file)),
            }
            wait = (wait * 2).min(Duration::from_secs(1));
        };
        let path = place(&self.dir, None, &at)?.ok_or_else(|| format!("{} has no place here", at))?;
        keep(&path, &bytes)
    }
}

impl Book {
    /// A space alone: the folder `dir` and the bucket, made one, as #110 has it.
    #[cfg(test)]
    pub(super) fn with(dir: &Path, shown: String, bucket: Box<dyn Bucket>) -> Result<Book, String> {
        Book::with_faults(dir, shown, bucket, Faults::from_env())
    }

    #[cfg(test)]
    pub(super) fn with_faults(dir: &Path, shown: String, bucket: Box<dyn Bucket>, faults: Faults) -> Result<Book, String> {
        Book::shaped(dir, shown, bucket, faults, Shape::alone())
    }

    /// One space of a server, as `shape` says it sits: an empty bucket is filled from the folder, an empty folder
    /// from the bucket, and the same space goes on where it was. Two different spaces are an error in words, with
    /// nothing changed.
    pub(super) fn shaped(dir: &Path, shown: String, bucket: Box<dyn Bucket>, faults: Faults, shape: Shape) -> Result<Book, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {}", dir.display(), e))?;
        let dir = edit::canon(dir);
        let alone = matches!(shape.lists, Lists::Own);
        let lists = match shape.lists {
            Lists::Own => Some(dir.clone()),
            Lists::At(root) => Some(edit::canon(&root)),
            Lists::None => None,
        };
        if alone && !crate::spaces::has_manifest(&dir) && std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| crate::spaces::has_manifest(&e.path()) && !e.file_name().to_string_lossy().starts_with('.')) {
            return Err(format!("{} holds several spaces, and --bucket keeps one: start a server for each, with a folder of its own (gs://restaurant/hr, gs://restaurant/kitchen)", dir.display()));
        }
        // a space of a workspace reads the spaces of its workspace, and only those (the workspace's folder stands alone)
        if alone {
            stands_alone(&dir, &shown)?;
        }
        let mine = take_folder(&dir)?;
        old_locks(&dir, super::kept_in(&dir).is_some());
        if let Some(root) = lists.as_ref().filter(|r| **r != dir) {
            old_locks(root, false);
        }
        let bucket: Arc<dyn Bucket> = Arc::from(bucket);
        let asked = Arc::new(Asked { bucket: bucket.clone(), dir: dir.clone(), shown: shown.clone() });
        let home = Book { _mine: mine, known: Mutex::new(Known::new(&shown)), shown, bucket, asked, dir, gate: shape.gate, lists, alone, looked: Mutex::new((None, true)), problem: Mutex::new(None), prints: Mutex::default(), started: Default::default(), apart: Default::default(), faults };
        {
            let mut k = locked(&home.known);
            match home.recall()? {
                // a space of a workspace whose lists are elsewhere: alone, it would take them for deleted
                Some(was) if alone && was.workspace => {
                    return Err(format!("{} is one space of a workspace's working copy, whose people, tokens and connections are in the folder above it. Start the server on that folder: lorefile serve --dir {} --bucket …", home.dir.display(), home.dir.parent().unwrap_or(&home.dir).display()));
                }
                Some(was) => *k = was,
                None => home.meet(&mut k)?,
            }
            let mut done = home.settle(&mut k, &mut Moved::default(), Ok(()));
            if done.as_ref().is_err_and(|e| e.starts_with(FILLED_ANEW)) {
                *k = Known::new(&home.shown);
                home.meet(&mut k)?;
                done = home.settle(&mut k, &mut Moved::default(), Ok(()));
            }
            // what is here is the bucket's, or an earlier copy of it: people can read it meanwhile
            if let Err(e) = done {
                home.say(Some(e));
            }
        }
        if !crate::spaces::has_manifest(&home.dir) {
            return Err(format!("{} has no ontology.yaml any more. Put it back (git checkout -- . there), or give --dir an empty folder, and {} is brought into it", home.dir.display(), home.shown));
        }
        home.started.store(true, Relaxed);
        locked(&ASKED).insert(home.dir.clone(), Arc::downgrade(&home.asked));
        // what is beside the folder is not the space's, and may be somebody else's: no rule reads it. Added
        // once the space is open, so a start that fails leaves nothing on the list; dropping the Book takes
        // it off again. (A workspace's folder stands alone instead, as a whole.)
        if home.alone {
            crate::rules::alone(&home.dir);
        }
        Ok(home)
    }

    /// Where the file kept at `at` is here (`current::place`), with this space's lists where they are.
    fn at(&self, at: &str) -> Result<Option<PathBuf>, String> {
        place(&self.dir, self.lists.as_deref(), at)
    }

    /// What the folder has beside the history (`current::here`).
    fn here(&self) -> Result<super::current::Here, String> {
        here(&self.dir, self.lists.as_deref())
    }

    /// The workspace's lists are in another folder than this space's: that folder says, while a step is going on,
    /// that it is (`list_lock` looks there). `true`: it begins; `false`: it is over.
    fn lists_step(&self, on: bool) {
        let Some(root) = self.lists.as_ref().filter(|r| **r != self.dir) else { return };
        let Ok(path) = crate::spaces::own_path(root, TRYING) else { return };
        let _ = match on {
            true => path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&path, "")),
            false => std::fs::remove_file(&path),
        };
    }

    /// A new folder for what is moved aside now: never one that another try in the same second has used.
    fn aside(&self) -> Result<PathBuf, String> {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let mut n = 1;
        loop {
            let path = self.own(&match n {
                1 => format!("bucket/kept-{}", stamp),
                n => format!("bucket/kept-{}-{}", stamp, n),
            })?;
            if std::fs::symlink_metadata(&path).is_err() {
                return Ok(path);
            }
            n += 1;
        }
    }

    /// The file `at` is the bucket's `file` here too: noted, with the copy a save that can't go in needs.
    fn the_same(&self, k: &mut Known, at: String, file: String, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("reading {}: {}", path.display(), e))?;
        keep(&self.copy_of(&file)?, &bytes)?;
        k.current.files.insert(at, file);
        Ok(())
    }

    /// How much of the activity log here the bucket has already, as pieces of the log: what comes after them
    /// is new to it.
    fn log_known(&self, theirs: &Current) -> Result<Vec<Piece>, String> {
        let here = std::fs::read(self.own(LOG)?).unwrap_or_default();
        let (mut at, mut out, mut rest) = (0, Vec::new(), theirs.log.clone());
        while let Some(i) = rest.iter().position(|p| p.bytes > 0 && here[at..].get(..p.bytes as usize).is_some_and(|part| is_whole(&p.file, part))) {
            let p = rest.remove(i);
            at += p.bytes as usize;
            out.push(p);
        }
        // its pieces may have been put into one since, with more after what is here
        if at < here.len() && !rest.is_empty() {
            let more = self.fetch(&rest.into_iter().map(|p| p.file).collect::<Vec<_>>())?.concat();
            let same = here[at..].iter().zip(&more).take_while(|(a, b)| a == b).count();
            let lines = here[at..at + same].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            if lines > 0 {
                out.push(Piece { file: format!("state/{}.jsonl", print(&here[at..at + lines])), bytes: lines as u64 });
            }
        }
        Ok(out)
    }

    // --- what the server asks ----------------------------------------------------------------

    /// A request that only reads: on the folder with the bucket's news in it, when it is time to look.
    /// `moved` is told what changed under the server, and `run` what changed since the request came in.
    pub fn read<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        let seen = self.look(LOOK, moved);
        let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
        run(seen)
    }

    /// A read for somebody who may have saved a moment ago through another server (0.4.29): the bucket is
    /// asked now, whatever this server asked a moment ago, so what they saved is here (`look_now`).
    pub fn read_now<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        let seen = self.look_now(moved);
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
            self.begins(&k.current, Step::All)?;
            let told = crate::events::mark();
            // decided suggestions move out of the way with a save, once there are enough of them (0.4.24)
            let out = super::inside(|| {
                let out = run(seen);
                crate::proposals::settled::tidy(&self.dir);
                out
            });
            let stop = match self.save(&mut k, How::Request { pack: again == 0 }) {
                Ok(swept) => {
                    self.try_ends();
                    if swept {
                        moved(Moved { space: false, access: true });
                    }
                    return Ok(out);
                }
                Err(stop) => stop,
            };
            drop(out);
            let back = self.go_back(&mut k, false);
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
        let list = || ACCESS.map(|at| self.at(at).ok().flatten().and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.len(), m.modified().ok())));
        let (out, changed) = {
            let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
            let was = list();
            let out = super::inside(|| run(seen));
            (out, was != list())
        };
        if changed && self.problem().is_none() {
            let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
            let _ = self.settle_and_tell(&mut locked(&self.known), moved);
        }
        out
    }

    /// Somebody signs in: with the bucket asked now, whenever it was last asked, and nothing else going on.
    /// `run` is told whether the lists of who may come in are the bucket's. What it wrote there is saved
    /// before the browser hears of it, or waits in the folder for the next look.
    pub fn sign_in<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(bool) -> T) -> T {
        // it was silent the last time: ask before anybody who reads has to wait for this
        if self.problem().is_some() && self.bucket.get(CURRENT, None, LOOK_LIMIT).is_err() {
            let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
            return super::inside(|| run(false));
        }
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let mut k = locked(&self.known);
        let began = Instant::now();
        let _ = self.settle_and_tell(&mut k, moved);
        let sure = k.sure.is_some_and(|at| at >= began);
        let out = super::inside(|| run(sure));
        if sure && self.changes(&k.current).is_ok_and(|c| !c.is_empty()) {
            let _ = self.settle_and_tell(&mut k, moved);
        }
        out
    }

    fn settle_and_tell(&self, k: &mut Known, moved: &dyn Fn(Moved)) -> Result<Moved, String> {
        let mut seen = Moved::default();
        // a request that stopped half way (a bug's panic) left its try here
        let done = self.own(TRYING).and_then(|t| {
            let mut back = Ok(());
            if t.exists() {
                seen = Moved { space: true, access: true };
                // the lists can be the bucket's again even while the rest can't be put back
                self.lists_back(k, self.trying()?.as_ref())?;
                back = self.go_back(k, true);
            }
            self.settle(k, &mut seen, back)
        });
        self.say(done.as_ref().err().cloned());
        if seen != Moved::default() {
            moved(seen);
        }
        done.map(|_| seen)
    }

    /// Settings > Storage.
    pub fn json(&self) -> Json {
        let saved = locked(&self.known).current.saved.clone();
        json!({ "bucket": self.place(), "last_save": { "at": saved.at, "by": saved.by }, "signed_in": self.bucket.signed_in(), "problem": self.problem() })
    }

    /// What the program's first lines say.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    pub fn line(&self) -> String {
        let problem = self.problem().map(|p| format!("\n        {}", p)).unwrap_or_default();
        format!("{}, signed in {}. It is the space's home: private/ and the suggestions still waiting are saved there too; the login token and the rows in data/ are not{}", self.place(), self.bucket.signed_in(), problem)
    }

    /// The bucket's address, and where that really is when it isn't at Google.
    fn place(&self) -> String {
        match self.bucket.elsewhere() {
            Some(host) => format!("{} at {}, not at Google", self.shown, host),
            None => self.shown.clone(),
        }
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
        self.at_once(names, |name| match self.patiently(DOWN, || self.bucket.get(name, None, DOWN)).map_err(|e| self.down(e))? {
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
        k.workspace = !self.alone;
        keep(&self.own(KNOWN)?, &serde_json::to_vec(k).map_err(|e| e.to_string())?)?;
        // copies nothing names any more
        let used: HashSet<String> = k.current.files.values().chain(k.perhaps.values().flatten()).map(|f| f.replace('/', "~")).collect();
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

    /// What the step that was going on here does; `None` when it had changed nothing yet. A note that is
    /// there and can't be read (a process out of open files) is an error, never a step that is forgotten.
    fn trying(&self) -> Result<Option<Trying>, String> {
        let path = self.own(TRYING)?;
        match std::fs::read(&path) {
            Ok(t) => Ok(serde_json::from_slice(&t).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("reading {}: {}", path.display(), e)),
        }
    }

    /// The folder is as `c`, and is about to change. Returns whether this step is the one that says when that
    /// is over: one that is part of another leaves the note alone. (With a list changed and not noted, or the
    /// other way round, and this server gone, somebody who is taken off in a terminal then could look to the
    /// next server like a new entry of the bucket's.)
    fn begins(&self, c: &Current, step: Step) -> Result<bool, String> {
        let path = self.own(TRYING)?;
        if path.exists() {
            return Ok(false);
        }
        let mut t = Trying { step, had: if step == Step::All { packs::uncommitted(&self.dir)?.1 } else { BTreeSet::new() }, left: BTreeMap::new() };
        let begins = path.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&path, ""));
        // (its own note first: a note where the lists are without one here would hold the lists up for good)
        if begins.is_ok() {
            self.lists_step(true);
        }
        let done = begins.map_err(|e| format!("writing {}: {}", path.display(), e)).and_then(|_| {
            // the file is there, and empty: nothing is changed yet. From here on nobody outside changes a list
            // of who may come in (`list_lock`); whoever was at it is done once its lock is free, and what they
            // changed must not go back with this step
            for at in LISTED {
                self.access_file(at, |here| {
                    let file = here.map(|h| file_for(at, &print(h)));
                    if let Some((file, bytes)) = file.zip(here).filter(|(f, _)| c.files.get(at) != Some(f)) {
                        keep(&self.copy_of(&file)?, bytes)?;
                        t.left.insert(at.into(), (c.files.get(at).cloned(), file));
                    }
                    Ok(here.map(<[u8]>::to_vec))
                })?;
            }
            keep(&path, &serde_json::to_vec(&t).unwrap_or_default())
        });
        // nothing was changed yet
        done.inspect_err(|_| self.try_ends()).map(|_| true)
    }

    fn try_ends(&self) {
        self.lists_step(false);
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
        let super::current::Here { files, cant } = self.here().map_err(|e| format!("{}, so nothing is saved to {}: what is in there would count as deleted. Let the user this server runs as read it.", e, self.shown))?;
        out.cant = cant;
        for (at, path) in &files {
            let now = file_for(at, &self.print(path).map_err(|e| format!("reading {}: {}", path.display(), e))?);
            if c.files.get(at) != Some(&now) {
                out.files.insert(at.clone(), Some(path.clone()));
            }
        }
        // a settled suggestions' piece that was never fetched is still the bucket's (0.4.24)
        for at in c.files.keys().filter(|at| !files.contains_key(*at) && !lazy(at)) {
            if self.at(at)?.is_some() {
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
            None => match packs::left_out(&self.dir, &edit::disk_yaml(&self.dir))? {
                None => Ok(()),
                Some(why) => Err(format!("{}, so {} would not have it, and a new server neither. Nothing is saved or brought in until that is put right.", why, self.shown)),
            },
            Some(one) => Err(format!("{} was changed in the folder {} and is not in its history, so nothing is saved to {} or brought in from it. Commit the change there with git (git add {}, then git commit), or undo it.{}", one, self.dir.display(), self.shown, one, if open.len() > 1 { format!(" ({} more like it.)", open.len() - 1) } else { String::new() })),
        }
    }

    // --- bringing in, saving, putting back -------------------------------------------------------

    /// Ask the bucket now, for a read by somebody who may have saved through another server a moment ago
    /// (0.4.29): `look` asks at most every `LOOK`, so they could miss their own save for up to that long.
    /// It costs one small question when nothing moved (the bucket answers "the same" without the file), and
    /// several such reads at once each ask in parallel. A save going on here is waited for, not skipped: it
    /// may have begun before the other server's save landed.
    fn look_now(&self, moved: &dyn Fn(Moved)) -> Moved {
        // a bucket that didn't answer the last time, or something here to put right: the usual pace, with its
        // pause while the bucket is down, so a slow bucket never holds up every read
        if self.looked.try_lock().is_ok_and(|l| !l.1) || self.problem().is_some() {
            return self.look(LOOK, moved);
        }
        let generation = locked(&self.known).generation;
        let asked = self.bucket.get(CURRENT, generation, LOOK_LIMIT);
        if let Ok(mut looked) = self.looked.try_lock() {
            *looked = (Some(Instant::now()), asked.is_ok());
        }
        match asked {
            Err(e) => {
                self.say(Some(self.down(e)));
                Moved::default()
            }
            // nothing new in the bucket: whatever anybody saved is here. What is left here unsaved is the usual
            // look's to put right, at its pace, so a read never takes the gate for it
            Ok(Got::Same) => Moved::default(),
            // the news, brought in once: reads that asked at the same moment find it here already and go on. Settling
            // asks the bucket itself, so news newer than this is brought in with it
            Ok(got) => {
                let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
                let mut k = locked(&self.known);
                if let (Got::File { generation: g, .. }, Some(have)) = (&got, k.generation) {
                    if have >= *g {
                        return Moved::default();
                    }
                }
                self.settle_and_tell(&mut k, moved).unwrap_or_default()
            }
        }
    }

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
    /// that changed. An error in words when it can't be; nothing is lost then. Who may come in comes first,
    /// whatever stands in the way of the rest (`ready`: what already does).
    fn settle(&self, k: &mut Known, seen: &mut Moved, ready: Result<(), String>) -> Result<(), String> {
        for again in 0..TRIES {
            let found = self.ask_current(k.generation).map_err(|e| self.down(e))?;
            let says = if let Got::File { bytes, .. } = &found { Who::read(bytes) } else { None };
            if says.as_ref().is_some_and(|w| w.space != k.current.space) {
                return Err(format!("{}{}, so nothing is saved there or brought in from it. Start this server again: that finds out whether it is the same space, and goes on or says what to do.", FILLED_ANEW, self.shown));
            }
            self.deleted_lists(k, seen)?;
            let who = match &found {
                Got::File { .. } => says.map(|who| self.bring_access(k, &who, seen)).transpose()?.is_some(),
                Got::Same => true,
                Got::Nothing => false,
            };
            if who {
                k.sure = Some(Instant::now());
            }
            ready.clone()?;
            let news = match found {
                Got::File { generation, bytes } => Some((generation, Current::read(&bytes).map_err(|e| format!("{} can't be used: {}", self.shown, e))?)),
                Got::Nothing => return Err(format!("{} has no current.json any more, so nothing is saved. Put the file back (the bucket may keep deleted files for a while); or, to fill the bucket again from {}, stop this server, delete .lorefile/bucket there and start it again.", self.shown, self.dir.display())),
                _ => None,
            };
            self.all_committed()?;
            // somebody cut the activity log here: it is the bucket's again
            if self.log_bytes() < k.current.log_bytes() {
                let pieces: Vec<String> = k.current.log.iter().map(|p| p.file.clone()).collect();
                keep(&self.own(LOG)?, &self.fetch(&pieces)?.concat())?;
            }
            let mut left = self.changes(&k.current)?;
            if let Some((_, why)) = left.cant.first() {
                return Err(format!("{}. Until then nothing is saved to {} or brought in from it.", why, self.shown));
            }
            if let Some((_, theirs)) = news.as_ref().filter(|_| !left.is_empty()) {
                self.agree(k, theirs, &left)?;
                left = self.changes(&k.current)?;
            }
            match news {
                None if left.is_empty() => return Ok(()),
                Some((generation, theirs)) if left.is_empty() => {
                    *seen |= self.bring(k, theirs, generation)?;
                    return Ok(());
                }
                news => match self.only_forward(&k.current, &left).map_err(Stop::Said).and_then(|_| self.save_left(k, again > 0)) {
                    Ok(swept) => seen.access |= swept,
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

    /// What something else left in the folder goes into the bucket.
    fn save_left(&self, k: &mut Known, alone: bool) -> Result<bool, Stop> {
        self.begins(&k.current, Step::Lists).map_err(Stop::Said)?;
        let done = self.save(k, How::Left { alone });
        match done {
            Ok(_) => self.try_ends(),
            Err(_) => self.go_back(k, false).map_err(Stop::Said)?,
        }
        done
    }

    /// A list somebody deleted is an empty one: whoever was on it was taken off, here and on every server.
    /// (One that is only looked for in another place now is not deleted.)
    fn deleted_lists(&self, k: &Known, seen: &mut Moved) -> Result<(), String> {
        let Some(root) = self.lists.as_deref() else { return Ok(()) };
        for at in LISTED {
            let gone = |p: &Path| std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            let Some(file) = k.current.files.get(at).filter(|_| gone(&root.join(".lorefile").join(at))) else { continue };
            if self.at(at)?.is_some_and(|p| gone(&p)) {
                self.fetch_copies(&[file])?;
                let empty = emptied(&self.read_copy(file)?);
                seen.access |= self.access_file(at, |here| Ok(here.map(<[u8]>::to_vec).or(empty)))?;
            }
        }
        Ok(())
    }

    /// Of what only this folder seemed to have, what the bucket has just the same: a save whose answer was
    /// lost on the way.
    fn agree(&self, k: &mut Known, theirs: &Current, left: &Changes) -> Result<(), String> {
        for (at, path) in left.files.iter().filter_map(|(at, p)| Some((at, p.as_ref()?))) {
            let file = file_for(at, &self.print(path).map_err(|e| format!("reading {}: {}", path.display(), e))?);
            if theirs.files.get(at) == Some(&file) {
                self.the_same(k, at.clone(), file, path)?;
            }
        }
        for at in left.files.iter().filter(|(at, p)| p.is_none() && !theirs.files.contains_key(*at)).map(|(at, _)| at) {
            k.current.files.remove(at);
        }
        for (name, tip) in left.branches.iter().filter(|(n, tip)| tip.as_deref() == theirs.tip(n)) {
            match tip {
                // (the bucket's packs may have more than this branch: they are still to come)
                Some(tip) => k.current.branches.entry(name.clone()).or_default().tip = tip.clone(),
                None => drop(k.current.branches.remove(name)),
            }
        }
        if left.log {
            k.current.log = self.log_known(theirs)?;
        }
        // it is no version of the bucket's any more, but some of two
        k.generation = None;
        Ok(())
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

    /// One of the files of who may come in, read and written with nobody else at it: not `lorefile team` and
    /// `lorefile token` in a terminal, an app's own `Team` and `Tokens`, or a request that isn't behind the
    /// gate. Whoever writes one of them holds its lock from reading it to writing it. (The others, and when
    /// somebody was last here, are this server's alone.) `change` gets what is there and says what is to be;
    /// `None` is no file. Returns whether it changed.
    fn access_file(&self, at: &str, change: impl FnOnce(Option<&[u8]>) -> Result<Option<Vec<u8>>, String>) -> Result<bool, String> {
        let Some(root) = self.lists.as_deref() else { return Ok(false) };
        let lock = LISTS.iter().find(|(list, _)| *list == at).map(|(_, lock)| *lock).or((at == TEAM_LOG).then_some(crate::team::LOG_LOCK));
        let _mine = lock.map(|lock| edit::SpaceLock::take(root, lock)).transpose()?;
        let Some(path) = self.at(at)? else { return Ok(false) };
        let here = match std::fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("reading {}: {}", path.display(), e)),
        };
        match change(here.as_deref())? {
            new if new == here => return Ok(false),
            Some(new) => keep(&path, &new)?,
            None => std::fs::remove_file(&path).map_err(|e| format!("removing {}: {}", path.display(), e))?,
        }
        Ok(true)
    }

    /// The lists of who may come in, as the bucket has them, with what changed here on top: a person one side
    /// took off is off. Nobody the bucket says is gone stays on one.
    fn bring_access(&self, k: &mut Known, who: &Who, seen: &mut Moved) -> Result<(), String> {
        let new: Vec<(&str, &String)> = who.files.iter().filter(|(at, file)| k.current.files.get(**at) != Some(*file)).map(|(at, file)| (*at, file)).collect();
        if new.is_empty() && k.current.gone == who.gone {
            return Ok(());
        }
        // what it was lined up with last is needed too: without it, whoever was taken off here would be new
        let base: Vec<&String> = new.iter().filter_map(|(at, _)| k.current.files.get(*at)).collect();
        self.fetch_copies(&new.iter().map(|(_, file)| *file).chain(base).collect::<Vec<_>>())?;
        let mine = self.begins(&k.current, Step::Lists)?;
        let done = new.into_iter().try_for_each(|(at, file)| self.bring_list(k, at, file, &who.gone, seen)).and_then(|_| {
            k.current.gone = who.gone.clone();
            // what else is new is still to come
            k.generation = None;
            self.remember(k)
        });
        // (with an error the list and what is known of it may be apart: that is for the next look)
        if mine && done.is_ok() {
            self.try_ends();
        }
        done
    }

    fn bring_list(&self, k: &mut Known, at: &str, file: &str, gone: &[String], seen: &mut Moved) -> Result<(), String> {
        let base = k.current.files.get(at).map(|f| self.read_copy(f)).transpose()?;
        let theirs = self.read_copy(file)?;
        let perhaps = k.perhaps.get(at).into_iter().flatten().map(|f| self.read_copy(f)).collect::<Result<Vec<_>, _>>()?;
        let mut new = Vec::new();
        let changed = self.access_file(at, |ours| {
            let all = match ours {
                // what AIs read (0.4.23) adds up; the rest are lists and times
                Some(o) if base.as_deref() != Some(o) && at == USAGE => crate::usage::add_up(base.as_deref().unwrap_or_default(), o, &theirs),
                // the team's log: both sides' lines
                Some(o) if base.as_deref() != Some(o) && at == TEAM_LOG => log_line_up(base.as_deref().unwrap_or_default(), o, &theirs),
                Some(o) if base.as_deref() != Some(o) => line_up(base.as_deref().unwrap_or_default(), o, &theirs),
                _ => theirs.clone(),
            };
            let off = perhaps.iter().flat_map(|p| taken_off(p, ours.unwrap_or_default()));
            let all = without(all, &off.chain(gone.iter().cloned()).collect::<Vec<_>>());
            new = new_people(ours.unwrap_or_default(), &all);
            Ok(Some(all))
        })?;
        if !new.is_empty() && self.started.load(Relaxed) {
            crate::notice(&format!("Team    {} can sign in to the page now, and accept changes: {} brought {}. Somebody you don't know? Remove them in Settings › Team, and look at who can write to the bucket", new.join(", "), self.shown, if new.len() == 1 { "this person" } else { "these people" }));
        }
        k.current.files.insert(at.to_string(), file.to_string());
        seen.access |= changed && ACCESS.contains(&at);
        Ok(())
    }

    /// Nobody who was removed goes into the bucket again, whatever wrote them on a list here: of the lists
    /// about to be saved, taken off. Returns whether somebody was.
    fn sweep(&self, k: &Known, c: &Changes) -> Result<bool, String> {
        let mut any = false;
        for at in c.files.iter().filter(|(at, p)| p.is_some() && ACCESS.contains(&at.as_str())).map(|(at, _)| at) {
            if self.access_file(at, |here| Ok(here.map(|h| without(h.to_vec(), &k.current.gone))))? {
                crate::notice(&format!("Bucket  {} here had an entry that was removed before; it was taken off again", at));
                any = true;
            }
        }
        Ok(any)
    }

    /// The files, when all of them can be kept.
    fn all_fit(&self, here: super::current::Here) -> Result<BTreeMap<String, PathBuf>, String> {
        match here.cant.into_iter().next() {
            Some((_, why)) => Err(format!("This space can't be kept in {}: {}.", self.shown, why)),
            None => Ok(here.files),
        }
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
            let tree = crate::history::plain_files(crate::history::current(), &self.dir, tip)?;
            names_fit(&tree, &theirs.files).map_err(|e| format!("{} can't be brought in: {}.", self.shown, e))?;
        }
        let mut seen = Moved::default();
        let mut files: Vec<(&String, PathBuf, Option<&String>)> = Vec::new();
        // a settled suggestions' piece is fetched when something asks for it, not now (0.4.24)
        for at in was.files.keys().chain(theirs.files.keys().filter(|f| !was.files.contains_key(*f))).filter(|f| was.files.get(*f) != theirs.files.get(*f) && !lazy(f)) {
            let (Some(path), file) = (self.at(at)?, theirs.files.get(at)) else { continue };
            // a file nobody knew of is in the way
            let there = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir());
            if !meet::is_who(at) && !was.files.contains_key(at) && there && self.print(&path).ok().map(|p| file_for(at, &p)).as_ref() != file {
                return Err(format!("{} is in the folder {} already, and {} brings another one. Move it away and start again.", at, self.dir.display(), self.shown));
            }
            // (the lists of who may come in are here already; an older bucket's may be without one)
            let who = ACCESS.contains(&at.as_str());
            seen |= Moved { space: !who, access: who };
            files.push((at, path, file));
        }
        self.fetch_copies(&files.iter().filter_map(|(_, _, f)| *f).collect::<Vec<_>>())?;
        let log = self.log_as(was, &theirs)?;
        let mine = self.begins(was, Step::All)?;
        let step = |what: &Path| self.faults.fill_step().map_err(|e| format!("writing {}: {}", what.display(), e));
        let done = (|| {
            let _writing = edit::Writing::start(&self.dir);
            step(&self.dir)?;
            for name in std::iter::once(&was.main).chain(was.branches.keys()).chain(theirs.branches.keys()).filter(|n| was.tip(n) != theirs.tip(n)) {
                seen.space = true;
                match theirs.tip(name) {
                    Some(tip) if *name == was.main => packs::lay(&self.dir, tip).map_err(|e| format!("{} can't be brought in: {}.", self.shown, e))?,
                    tip => packs::point(&self.dir, name, tip)?,
                }
            }
            // what goes away first: a file whose name only changed its capitals is one file on a Mac
            for (at, path, file) in files.iter().filter(|(_, _, f)| f.is_none()).chain(files.iter().filter(|(_, _, f)| f.is_some())) {
                step(path)?;
                self.put_file(at, path, file.map(|f| self.read_copy(f)).transpose()?)?;
            }
            step(&self.own(LOG)?)?;
            match &log {
                Some(log) => keep(&self.own(LOG)?, log),
                None => Ok(()),
            }
        })();
        if let Err(e) = done {
            if mine {
                self.go_back(k, false)?;
            }
            return Err(e);
        }
        k.current = theirs;
        k.generation = Some(generation);
        self.remember(k)?;
        if mine {
            self.try_ends();
        }
        Ok(seen)
    }

    fn put_file(&self, at: &str, path: &Path, to: Option<Vec<u8>>) -> Result<(), String> {
        let done = match to {
            to if ACCESS.contains(&at) => return self.access_file(at, |_| Ok(to)).map(drop),
            Some(bytes) if at.starts_with("private/") => std::fs::create_dir_all(path.parent().unwrap_or(&self.dir)).and_then(|_| self.spelled(path)).and_then(|_| edit::write_beside(path, &bytes, edit::Perms::AsItWas)),
            Some(bytes) => return keep(path, &bytes),
            None => std::fs::remove_file(path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).map(|_| {
                // a folder goes with its last file, as a file may take its name
                let _ = self.private_folders(path).iter().rev().try_for_each(std::fs::remove_dir);
            }),
        };
        done.map_err(|e| format!("writing {}: {}", path.display(), e))
    }

    /// The folders between `private/` and this file in it, the outer ones first.
    fn private_folders(&self, path: &Path) -> Vec<PathBuf> {
        let private = self.dir.join("private");
        let mut all: Vec<PathBuf> = path.ancestors().skip(1).take_while(|p| p.starts_with(&private) && **p != private).map(Path::to_path_buf).collect();
        all.reverse();
        all
    }

    /// The folders on the way to this file are spelled as it says: on a Mac, `Pay` may be there for `pay`, and
    /// two Macs would save the two names back and forth.
    fn spelled(&self, path: &Path) -> std::io::Result<()> {
        for folder in self.private_folders(path) {
            let (Some(up), Some(name)) = (folder.parent(), folder.file_name()) else { continue };
            let names = std::fs::read_dir(up)?.map(|e| e.map(|e| e.file_name())).collect::<std::io::Result<Vec<_>>>()?;
            let fold = |n: &std::ffi::OsStr| crate::onename::fold(&n.to_string_lossy());
            if let Some(other) = names.iter().find(|n| !names.iter().any(|n| n == name) && fold(n) == fold(name)) {
                std::fs::rename(up.join(other), &folder)?;
            }
        }
        Ok(())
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
    /// then the one swap. Returns whether somebody was taken off a list here (`sweep`).
    fn save(&self, k: &mut Known, how: How) -> Result<bool, Stop> {
        let said = Stop::Said;
        if matches!(how, How::Request { .. }) && self.all_committed().is_err() {
            let why = packs::locked(&self.dir, Duration::ZERO).unwrap_or_else(|| "Is the server's disk full?".into());
            return Err(said(format!("The change could not be put into the space's history, so it was not saved. {}", why)));
        }
        let mut c = self.changes(&k.current).map_err(said)?;
        let swept = self.sweep(k, &c).map_err(said)?;
        if swept {
            c = self.changes(&k.current).map_err(said)?;
        }
        if c.is_empty() {
            return Ok(swept);
        }
        if let Some((_, why)) = c.cant.first() {
            return Err(Stop::Said(format!("This was not saved: {}.", why)));
        }
        let (may_pack, alone) = (matches!(how, How::Request { pack: true }), matches!(how, How::Left { alone: true }));
        let was = k.current.clone();
        let mut mine = Mine { checked: matches!(how, How::Request { .. }), alone, ..Default::default() };
        let mut up: Vec<(String, Vec<u8>)> = Vec::new();
        let heads = packs::heads(&self.dir).map_err(said)?;
        let main = heads.get(&was.main).ok_or_else(|| Stop::Said(format!("this folder has no branch {} any more, so nothing is saved", was.main)))?;
        // nothing goes out that a server that starts with an empty folder would refuse: what `bring` asks of
        // the bucket is asked here, of the folder
        let moves = c.branches.contains_key(&was.main);
        if moves && self.alone {
            stands_alone(&self.dir, &self.shown).map_err(|e| Stop::Said(format!("This was not saved: {}.", e)))?;
        }
        if moves || c.files.keys().any(|f| f.starts_with("private/")) {
            // what is in the bucket was looked at when it was saved: only what is new since
            let tree = match moves {
                true => packs::fits(&self.dir, was.main_tip(), main).map_err(|e| format!("{}. (A server that takes this one's place could not read the space back from {}.)", e.trim_end_matches('.'), self.shown)),
                false => crate::history::plain_files(crate::history::current(), &self.dir, main),
            };
            tree.and_then(|t| names_fit(&t, &self.here()?.files)).map_err(|e| Stop::Said(format!("This was not saved: {}.", e)))?;
        }
        for (name, tip) in c.branches {
            let Some(tip) = tip else {
                mine.branches.insert(name, None);
                continue;
            };
            let old = was.branches.get(&name);
            let mut b = old.cloned().unwrap_or_default();
            let mut whole = may_pack && b.packs.len() >= MANY && !self.apart.load(Relaxed);
            let is_main = name == was.main;
            let old_tip = || old.map(|b| b.tip.as_str()).into_iter();
            let parts = || match (alone, is_main) {
                // on packs somebody may have put into one since: with all it needs
                (true, _) => packs::pack(&self.dir, &[&tip], &[]),
                (_, true) => packs::pack(&self.dir, &[&tip], &old_tip().collect::<Vec<_>>()),
                (_, false) => packs::pack(&self.dir, &[&tip], &old_tip().chain([main.as_str()]).collect::<Vec<_>>()),
            };
            let mut pack = match (whole, is_main) {
                (false, _) => parts(),
                // every branch's, so nothing one of them leaned on is left out
                (true, true) => packs::pack(&self.dir, &heads.values().map(String::as_str).collect::<Vec<_>>(), &[]),
                (true, false) => packs::pack(&self.dir, &[&tip], &[main]),
            }
            .map_err(said)?;
            if whole && pack.as_ref().is_some_and(|p| p.len() as u64 > most()) {
                // too large for one file: its packs stay as they are
                self.apart.store(true, Relaxed);
                (whole, pack) = (false, parts().map_err(said)?);
            }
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
            if ACCESS.contains(&at.as_str()) {
                let before = was.files.get(&at).and_then(|f| self.read_copy(f).ok()).unwrap_or_default();
                mine.gone.extend(taken_off(&before, bytes.as_deref().unwrap_or_default()));
            }
            // a piece never changes, so no save of it is ever put back: it needs no copy here (0.4.24)
            match lazy(&at) {
                true => up.extend(file.clone().zip(bytes)),
                false => copies.extend(file.clone().zip(bytes)),
            }
            mine.files.insert(at, file);
        }
        up.extend(copies.iter().cloned());
        let mut by = None;
        if c.log {
            let all = std::fs::read(self.own(LOG).map_err(said)?).map_err(|e| Stop::Said(e.to_string()))?;
            mine.whole_log = may_pack && was.log.len() >= MANY && all.len() as u64 <= most();
            let piece = if mine.whole_log { all } else { all[was.log_bytes() as usize..].to_vec() };
            by = who(&piece);
            let file = format!("state/{}.jsonl", print(&piece));
            mine.piece = Some(Piece { file: file.clone(), bytes: piece.len() as u64 });
            up.push((file, piece));
        }
        // when somebody was last here is no save of theirs
        let saved = match by {
            None if mine.branches.is_empty() && !was.saved.at.is_empty() => was.saved.clone(),
            by => Saved { at: crate::proposals::now(), by: by.unwrap_or_else(|| "Lorefile".into()) },
        };
        if let Some((name, bytes)) = up.iter().find(|(_, b)| b.len() as u64 > most()) {
            let mb = |n: usize| format!("{:.0} MB", (n as f64 / 1048576.0).ceil());
            let what = match mine.files.iter().find(|(_, f)| f.as_ref() == Some(name)) {
                Some((at, _)) => at.clone(),
                None => format!("the space's history ({})", packs::largest(&self.dir, main).map(|(f, n)| format!("its largest file is {}, {}", f, mb(n))).unwrap_or_default()),
            };
            return Err(Stop::Said(format!("This was not saved: {} is {} in one piece, and Lorefile reads no more than {} of a bucket's file, so no new server could read it back. Rows don't belong in a space: keep them where they are, or in a data/ folder that git leaves out. To get rid of what is in the history already, start again with a copy of the folder that has no .git.", what, mb(bytes.len()), mb(most() as usize))));
        }
        self.reads_back(&mine.on(&was, &saved, None))?;
        // named by what they hold: one that is there already is the same one
        let limit = time_for(up.iter().map(|(_, b)| b.len() as u64).sum());
        self.at_once(&up, |(name, bytes)| match self.patiently(DOWN, || self.bucket.put(name, bytes, 0, limit)) {
            Ok(_) | Err(Fail::Moved) => Ok(()),
            Err(e) => Err(format!("This was not saved. {}", self.down(e))),
        })
        .map_err(said)?;
        let id = number().map_err(said)?;
        if k.generation == Some(0) {
            // a folder that isn't known yet: whatever happens now, the next start can tell whether it went in
            let first = Known { generation: None, current: mine.on(&was, &saved, Some(&id)), first: true, ..Known::new(&self.shown) };
            keep(&self.own(KNOWN).map_err(said)?, &serde_json::to_vec(&first).unwrap_or_default()).map_err(said)?;
        }
        let (generation, now) = self.swap(k.generation, &was, &mine, &saved, &id)?;
        // the folder has what it knew and this save; somebody else's news comes with the next look
        k.current = now.unwrap_or_else(|| mine.on(&was, &saved, None));
        k.generation = generation;
        // and no save from before it can go in any more
        k.perhaps.clear();
        // it is in the bucket, whatever this folder's notes say: a server that starts reads it there
        let noted = copies.iter().try_for_each(|(file, bytes)| keep(&self.copy_of(file)?, bytes)).and_then(|_| self.remember(k));
        if let Err(e) = noted {
            crate::notice(&format!("Bucket  {}", e));
        }
        Ok(swept)
    }

    /// `next` as it goes into the bucket, once this server could read it there.
    fn reads_back(&self, next: &Current) -> Result<Vec<u8>, Stop> {
        let text = next.text();
        Current::read(&text).map_err(|e| Stop::Said(format!("This was not saved: {}. No new server could read it back from {}.", e, self.shown)))?;
        Ok(text)
    }

    /// The one step that counts: `current.json` with this save on top, only if it is still the version this
    /// was made on. If only other things moved, on top of those. Returns the version and the file when it is
    /// this folder's whole news, and neither when others' changes are in it too.
    fn swap(&self, generation: Option<u64>, was: &Current, mine: &Mine, saved: &Saved, id: &str) -> Result<(Option<u64>, Option<Current>), Stop> {
        let began = Instant::now();
        let mut base = generation.map(|g| (g, was.clone()));
        let (mut unsure, mut wait) = (false, Duration::from_millis(150));
        loop {
            let mut why = None;
            if let Some((g, on)) = &base {
                let next = mine.on(on, saved, Some(id));
                let text = self.reads_back(&next)?;
                match self.bucket.put(CURRENT, &text, *g, time_for(text.len() as u64)) {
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
                        if now.saves.iter().any(|s| s == id) {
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
    fn go_back(&self, k: &mut Known, found: bool) -> Result<(), String> {
        let done = self.trying().and_then(|trying| {
            self.lists_back(k, trying.as_ref())?;
            match &trying {
                Some(t) if t.step == Step::All => self.rest_back(k, t, found),
                _ => Ok(()),
            }
        });
        done.map_err(|e| format!("The last save did not go in, and the folder {} can't be put back to how it was before ({}), so nothing is saved now, and nobody can be taken off a list here. Start this server again: that also takes away a lock that a git which was stopped left behind. If it stays like this: everything that was saved is in {}, so stop this server, move the folder away, and start again with an empty one.", self.dir.display(), e.trim_end_matches('.'), self.shown))?;
        self.try_ends();
        Ok(())
    }

    /// The lists of who may come in, as they were before the step, with what somebody had changed in a
    /// terminal. The save that was to bring that change into the bucket may have gone in all the same.
    fn lists_back(&self, k: &mut Known, trying: Option<&Trying>) -> Result<(), String> {
        let Some(t) = trying else { return Ok(()) };
        let lists = || ACCESS.into_iter().filter(|at| t.step == Step::All || LISTED.contains(at));
        self.fetch_copies(&lists().filter_map(|at| k.current.files.get(at)).collect::<Vec<_>>())?;
        for at in lists() {
            let saved = k.current.files.get(at);
            let to = match t.left.get(at) {
                // what is known moved on, or the copy is gone with it: the step was over, and the list here is
                // what it left
                Some((on, left)) => match self.read_copy(left).ok().filter(|_| on.as_ref() == saved) {
                    Some(l) => Some(l),
                    None => continue,
                },
                None => saved.map(|f| self.read_copy(f)).transpose()?,
            };
            self.access_file(at, |_| Ok(to))?;
        }
        let before = k.perhaps.clone();
        for (at, (_, left)) in t.left.iter().filter(|(_, (_, left))| self.copy_of(left).is_ok_and(|p| p.exists())) {
            k.perhaps.entry(at.clone()).or_default().insert(left.clone());
        }
        if k.perhaps == before { Ok(()) } else { self.remember(k) }
    }

    fn rest_back(&self, k: &Known, trying: &Trying, found: bool) -> Result<(), String> {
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
        for (path, _) in &now.cant {
            let done = match path.file_name().filter(|_| found) {
                Some(name) => std::fs::create_dir_all(&aside).and_then(|_| std::fs::rename(path, aside.join(name))),
                None => std::fs::remove_file(path),
            };
            done.map_err(|e| format!("removing {}: {}", path.display(), e))?;
        }
        for name in now.branches.keys() {
            packs::point(&self.dir, name, c.tip(name))?;
        }
        let (back, gone): (Vec<&String>, Vec<&String>) = now.files.keys().filter(|at| !ACCESS.contains(&at.as_str())).partition(|at| c.files.contains_key(*at));
        self.fetch_copies(&back.iter().filter_map(|at| c.files.get(*at)).collect::<Vec<_>>())?;
        for at in gone.into_iter().chain(back) {
            let Some(path) = self.at(at)? else { continue };
            self.put_file(at, &path, c.files.get(at).map(|f| self.read_copy(f)).transpose()?)?;
        }
        if now.log {
            std::fs::OpenOptions::new().write(true).open(self.own(LOG)?).and_then(|f| f.set_len(c.log_bytes())).map_err(|e| format!("writing the activity log: {}", e))?;
        }
        Ok(())
    }
}

/// A number nobody else has.
fn number() -> Result<String, String> {
    let mut id = [0; 12];
    getrandom::getrandom(&mut id).map_err(|e| e.to_string())?;
    Ok(crate::serve::base64url(&id))
}

/// No two files of the space, `main`'s (`tree`) and those under `private/`, are one on a Mac.
fn names_fit<T>(tree: &HashSet<String>, files: &BTreeMap<String, T>) -> Result<(), String> {
    match crate::history::taken_for_one(tree.iter().chain(files.keys().filter(|f| f.starts_with("private/"))).map(String::as_str)) {
        None => Ok(()),
        Some((a, b)) => Err(one_name(&a, &b)),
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
        let open = |dir: &str| Book::with(&at.join(dir), "gs://restaurant/hr".into(), Box::new(google::Google::at(&b.url, "hr/")));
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
