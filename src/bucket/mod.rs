//! A space whose home is a bucket (#110): `lorefile serve --dir ./hr --bucket gs://restaurant/hr`.
//!
//! The folder is a working copy, where git runs as it always has. For each request the server brings in
//! what is new in the bucket, lets Lorefile answer, saves what that changed, and only then sends the
//! answer. A save uploads new files under new names, which nobody reads yet, and then swaps one small
//! file, `current.json`, "only if it is still the version I read": so `main`, a branch and a suggestion's
//! card are saved together or not at all, and nobody overwrites anybody.
//!
//! ```text
//! gs://restaurant/hr/
//!   current.json                 what counts now
//!   main/<print>.pack            git objects, never changed once written
//!   drafts/sam/<print>.pack
//!   proposals/<id>/<print>.json  a suggestion's card
//!   state/<print>                private/, the activity log, who may come in
//!   team-tools-log/<time>.json   a call to another service, or a change of who may use what, for 90 days (team tools; no part of a save)
//! ```
//!
//! `home` has the order of things, `current` what may be in `current.json`, `google` Google's part.

#[cfg(feature = "bucket")]
mod current;
#[cfg(feature = "bucket")]
mod google;
#[cfg(feature = "bucket")]
mod home;
#[cfg(feature = "bucket")]
pub use google::Opening;
#[cfg(feature = "bucket")]
pub use home::Home;
#[cfg(feature = "bucket")]
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use home::{listed, relist, unlist};
#[cfg(all(test, feature = "bucket"))]
#[path = "../../tests/support/bucket.rs"]
mod stand_in;
#[cfg(all(test, feature = "bucket"))]
mod tests;
/// TRIAL for the slice B spec (specs/2026-12-18-workspace-in-a-bucket.md): a workspace of several spaces in one
/// bucket, tried with today's `Home` on the stand-in. Not the feature; its tests are ignored unless asked for.
#[cfg(all(test, feature = "bucket"))]
mod trial_workspace;
#[cfg(all(test, feature = "bucket"))]
mod tests_workspace;

use std::path::Path;

/// How a space stands on a workspace's list of spaces (`crate::space_list`), for the access rules to read.
pub(crate) use crate::space_list::State;

/// A space as a workspace kept in a bucket lists it (`listed`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Listed {
    pub id: String,
    /// The name it is shown by, when it isn't its id.
    pub name: Option<String>,
    pub state: State,
    /// Whose branch it is on, in `State::Branch`.
    pub by: Option<String>,
    /// The workspace's first space, which keeps the people, tokens and connections.
    pub first: bool,
}

/// What a request may change of how a space is listed (`relist`): never its folder.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Listing {
    pub name: Option<String>,
    pub state: State,
    pub by: Option<String>,
}

/// A build without the `bucket` feature: no folder is a workspace kept in a bucket.
#[cfg(not(feature = "bucket"))]
#[allow(dead_code)]
pub(crate) fn listed(_root: &Path) -> Result<Option<Vec<Listed>>, String> {
    Ok(None)
}

#[cfg(not(feature = "bucket"))]
#[allow(dead_code)]
pub(crate) fn relist(root: &Path, _id: &str, _change: impl FnOnce(&mut Listing)) -> Result<(), String> {
    Err(format!("{} is no workspace kept in a bucket", root.display()))
}

#[cfg(not(feature = "bucket"))]
#[allow(dead_code)]
pub(crate) fn unlist(root: &Path, _id: &str) -> Result<(), String> {
    Err(format!("{} is no workspace kept in a bucket", root.display()))
}

/// Where a working copy keeps what it knows of its bucket, in `.lorefile/`.
const KNOWN: &str = "bucket/known.json";
/// There while its server changes the folder.
#[cfg(feature = "serve")]
const TRYING: &str = "bucket/trying.json";

/// A pass an app lends for its bucket (#115, `ServeOptions::bucket_pass`): a function that gives a short-lived
/// Google access token and the time it ends, or the app's own sentence for why it has none.
#[cfg(feature = "serve")]
pub type Pass = std::sync::Arc<dyn Fn() -> Result<(String, std::time::SystemTime), String> + Send + Sync>;

/// What changed in the folder under the server: what it keeps in memory is read again.
#[cfg(feature = "serve")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moved {
    /// Definitions, drafts or suggestions.
    pub space: bool,
    /// Who may come in.
    pub access: bool,
}

#[cfg(feature = "serve")]
impl std::ops::BitOrAssign for Moved {
    fn bitor_assign(&mut self, m: Moved) {
        self.space |= m.space;
        self.access |= m.access;
    }
}

/// The most one file of the bucket may be: one that is larger is neither saved nor read. A whole history of
/// text is far smaller. (A debug build's tests have less.)
#[cfg(feature = "bucket")]
fn most() -> u64 {
    let test = if cfg!(debug_assertions) { std::env::var("LOREFILE_TEST_BUCKET_MOST").ok().and_then(|v| v.parse().ok()) } else { None };
    test.unwrap_or(512 * 1024 * 1024)
}

/// How long so many bytes may be on their way: a few seconds for a small file, so a bucket that stopped
/// answering holds nobody up for long, and for a large one what a slow line needs (100 KB a second).
#[cfg(feature = "bucket")]
fn time_for(bytes: u64) -> std::time::Duration {
    std::time::Duration::from_secs(5 + bytes / 100_000)
}

/// Why the bucket did not do what was asked.
#[cfg(feature = "bucket")]
#[derive(Debug, Clone, PartialEq)]
enum Fail {
    /// The file is no longer the version the call named.
    Moved,
    /// Not done: asked too often. Try again in a moment.
    Busy(String),
    /// No answer, or a broken one: done or not, nobody knows.
    Unreachable(String),
    /// Not done, and it won't be until a person changes something.
    Refused(String),
}

/// A file as the bucket has it.
#[cfg(feature = "bucket")]
enum Got {
    File { generation: u64, bytes: Vec<u8> },
    /// Still the version the call named.
    Same,
    Nothing,
}

/// What Lorefile asks of a bucket, and all that differs from one company's to the next.
#[cfg(feature = "bucket")]
trait Bucket: Send + Sync {
    /// The file, unless it is still this version. One that turns out to be long gets the time that takes.
    fn get(&self, name: &str, unless: Option<u64>, limit: std::time::Duration) -> Result<Got, Fail>;
    /// Write the file, only if it is this version (0: only if there is none). Returns the new version.
    fn put(&self, name: &str, bytes: &[u8], only_if: u64, limit: std::time::Duration) -> Result<u64, Fail>;
    /// The first files' names.
    fn list(&self, limit: std::time::Duration) -> Result<Vec<String>, Fail>;
    /// The names that start with `folder`, from `after` on, in order, `most` of them (1000 at most).
    #[cfg(feature = "team-tools")]
    fn names(&self, folder: &str, after: &str, most: usize, limit: std::time::Duration) -> Result<Vec<String>, Fail>;
    /// Take a file out for good; one that isn't there is no error.
    #[cfg(feature = "team-tools")]
    fn delete(&self, name: &str, limit: std::time::Duration) -> Result<(), Fail>;
    /// How this server signs in, in words, with nothing of the key.
    fn signed_in(&self) -> &'static str;
    /// Where the files really go when that isn't the company's own address.
    fn elsewhere(&self) -> Option<String>;
}

/// The first space of the workspace kept in a bucket whose working copy `dir` is, as the folder's own note says;
/// `None` for any other folder (a plain one, or a space alone in a bucket).
pub(crate) fn workspace_first(dir: &Path) -> Option<String> {
    let note: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(".lorefile").join(KNOWN)).ok()?).ok()?;
    (note["workspace"] == true).then(|| note["first"].as_str().map(str::to_string)).flatten()
}

/// The bucket this folder is a working copy of, if it is one.
pub fn kept_in(dir: &Path) -> Option<String> {
    let text = std::fs::read(dir.join(".lorefile").join(KNOWN)).ok()?;
    serde_json::from_slice::<serde_json::Value>(&text).ok()?["bucket"].as_str().map(str::to_string)
}

/// What a command that would write to the folder by itself says when the folder is a working copy: what it
/// wrote could be lost when the server puts a save of its own back.
pub fn refuse_elsewhere(dir: &Path) -> Result<(), String> {
    match kept_in(dir) {
        None => Ok(()),
        Some(b) => Err(format!("{} is the working copy of a space kept in {}, and only its server writes to it, so nothing was changed. Send the change to that server: a person's on its page (a program signs in there too and sends what the page sends, such as POST /api/proposals/accept), an AI app's to its /mcp. It is started with lorefile serve --dir {} --bucket {}. To make this an ordinary folder again, stop that server and delete .lorefile/bucket in it.", dir.display(), b, dir.display(), b)),
    }
}

/// The same for an AI app in a session of the library's own.
pub const ONLY_READS: &str = "this folder is the working copy of a space kept in a bucket, and only its server writes to it, so nothing was changed: send this to that server's /mcp";

/// A file somebody saves on the page, or a script: whether a bucket would have it, when this is a request to a
/// bucket's server.
pub fn can_be_kept(rel: &str) -> Result<(), String> {
    let rows = rel.starts_with("private/") && rel.split('/').rev().skip(1).any(|p| p == "data");
    let litter = rel.split('/').any(|p| crate::spaces::litter(std::ffi::OsStr::new(p)));
    match INSIDE.get() && (rows || litter || crate::history::is_own_path(rel)) {
        true if litter => Err(format!("{} has a folder in it that is named like a computer's own file (desktop.ini, Thumbs.db), which is never kept. Use another name", rel)),
        true if rows => Err(format!("{} is in a folder named data, where rows are kept: the bucket doesn't have those, and nothing there is read as a definition. Use another folder", rel)),
        true => Err(format!("{} has a name that some computers read as .git or .lorefile, so the bucket can't have it. Use another name", rel)),
        false => Ok(()),
    }
}

thread_local! {
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread answers a request that saves to a bucket: what it changes in the folder goes into that save,
/// or goes back with it (0.4.24: decided suggestions move out of the way only then).
pub(crate) fn writing() -> bool {
    INSIDE.get()
}

/// Bring a settled suggestions' piece (0.4.24) from the bucket this folder is a working copy of, into the folder:
/// a new server fetches none until something asks for one of its cards. `None` when no server of this process keeps
/// the folder in a bucket.
#[cfg(feature = "bucket")]
pub(crate) fn bring_settled(dir: &Path, piece: &str) -> Option<Result<(), String>> {
    home::bring_settled(dir, piece)
}

/// A build without the `bucket` feature: no folder is kept in one.
#[cfg(not(feature = "bucket"))]
pub(crate) fn bring_settled(_dir: &Path, _piece: &str) -> Option<Result<(), String>> {
    None
}

/// Run a request that has its turn with the folder: the save that is going on is its own.
#[cfg(feature = "bucket")]
fn inside<T>(run: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            INSIDE.set(self.0);
        }
    }
    let _back = Back(INSIDE.replace(true));
    run()
}

/// The lock of a list of who may come in, for whoever reads it, changes it and writes it back. A change
/// from outside a working copy's server (`lorefile team` and `lorefile token` in a terminal, an app's own
/// `Team` and `Tokens`) waits until no save is going on there: one that can't go in is put back, and the
/// change would go back with it. The server brings the new list to the bucket.
#[cfg(feature = "serve")]
pub fn list_lock(dir: &Path, name: &str) -> Result<crate::edit::SpaceLock, String> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(if cfg!(test) { 2 } else { 15 });
    loop {
        let lock = crate::edit::SpaceLock::take(dir, name)?;
        if INSIDE.get() || !dir.join(".lorefile").join(TRYING).exists() {
            return Ok(lock);
        }
        drop(lock);
        if std::time::Instant::now() > until {
            return Err(format!("the server of {} is in the middle of a save, so nothing was changed. Try again in a moment. If that server has stopped, or its page says that the folder can't be put back, start it again first", dir.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A build without the `bucket` feature: there is never one.
#[cfg(all(feature = "serve", not(feature = "bucket")))]
pub enum Home {}

/// A build without the `bucket` feature: nothing to share.
#[cfg(all(feature = "serve", not(feature = "bucket")))]
#[derive(Clone)]
pub struct Opening;

#[cfg(all(feature = "serve", not(feature = "bucket")))]
impl Opening {
    pub fn new(_lent: Option<Pass>) -> Opening {
        Opening
    }
}

#[cfg(all(feature = "serve", not(feature = "bucket")))]
impl Home {
    pub fn open(dir: &Path, address: &str) -> Result<Home, String> {
        Home::open_with(dir, address, &Opening)
    }

    pub fn open_with(_dir: &Path, _address: &str, _opening: &Opening) -> Result<Home, String> {
        Err("this Lorefile was built without the `bucket` feature, so it can't keep a space in a bucket".into())
    }

    pub fn read_in<T>(&self, _space: Option<&str>, _moved: &dyn Fn(Moved), _run: impl FnOnce(Moved) -> T) -> T {
        match *self {}
    }

    pub fn read_in_now<T>(&self, _space: Option<&str>, _moved: &dyn Fn(Moved), _run: impl FnOnce(Moved) -> T) -> T {
        match *self {}
    }

    pub fn look_soon(&self, _moved: &dyn Fn(Moved)) -> Moved {
        match *self {}
    }

    pub fn write<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnMut(Moved) -> T) -> Result<T, String> {
        match *self {}
    }

    pub fn write_in<T>(&self, _space: Option<&str>, _moved: &dyn Fn(Moved), _run: impl FnMut(Moved) -> T) -> Result<T, String> {
        match *self {}
    }

    pub fn access<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnOnce(Moved) -> T) -> T {
        match *self {}
    }

    #[cfg(feature = "team-tools")]
    pub fn write_lists<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnMut(Moved) -> T) -> Result<T, String> {
        match *self {}
    }

    #[cfg(feature = "team-tools")]
    pub fn note_put(&self, _name: &str, _bytes: &[u8], _was: Option<u64>) -> Result<u64, String> {
        match *self {}
    }

    #[cfg(feature = "team-tools")]
    pub fn note_names(&self, _folder: &str, _after: &str, _most: usize) -> Result<Vec<String>, String> {
        match *self {}
    }

    #[cfg(feature = "team-tools")]
    pub fn notes(&self, _names: &[String]) -> Result<Vec<Vec<u8>>, String> {
        match *self {}
    }

    #[cfg(feature = "team-tools")]
    pub fn note_drop(&self, _names: &[String]) {
        match *self {}
    }

    pub fn sign_in<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnOnce(bool) -> T) -> T {
        match *self {}
    }

    pub fn json(&self) -> serde_json::Value {
        match *self {}
    }

    pub fn mark(&self) -> String {
        match *self {}
    }

    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    pub fn line(&self) -> String {
        match *self {}
    }
}
