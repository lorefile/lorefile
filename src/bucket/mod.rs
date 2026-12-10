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
pub use home::Home;
#[cfg(all(test, feature = "bucket"))]
#[path = "../../tests/support/bucket.rs"]
mod stand_in;
#[cfg(all(test, feature = "bucket"))]
mod tests;

use std::path::Path;

/// Where a working copy keeps what it knows of its bucket, in `.lorefile/`.
const KNOWN: &str = "bucket/known.json";
/// There while its server changes the folder.
const TRYING: &str = "bucket/trying.json";

/// What changed in the folder under the server: what it keeps in memory is read again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moved {
    /// Definitions, drafts or suggestions.
    pub space: bool,
    /// Who may come in.
    pub access: bool,
}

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
    /// How this server signs in, in words, with nothing of the key.
    fn signed_in(&self) -> &'static str;
    /// Where the files really go when that isn't the company's own address.
    fn elsewhere(&self) -> Option<String>;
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
        Some(b) => Err(format!("{} is the working copy of a space kept in {}, and only its server writes to it: start it with lorefile serve --dir {} --bucket {}, and make the change on its page. To make this an ordinary folder again, stop that server and delete .lorefile/bucket in it.", dir.display(), b, dir.display(), b)),
    }
}

thread_local! {
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
pub fn list_lock(dir: &Path, name: &str) -> Result<crate::edit::SpaceLock, String> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(if cfg!(test) { 2 } else { 15 });
    loop {
        let lock = crate::edit::SpaceLock::take(dir, name)?;
        if INSIDE.get() || !dir.join(".lorefile").join(TRYING).exists() {
            return Ok(lock);
        }
        drop(lock);
        if std::time::Instant::now() > until {
            return Err(format!("the server of {} is in the middle of a save, so nothing was changed. Try again in a moment; if that server has stopped, start it first", dir.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A build without the `bucket` feature: there is never one.
#[cfg(not(feature = "bucket"))]
pub enum Home {}

#[cfg(not(feature = "bucket"))]
impl Home {
    pub fn open(_dir: &Path, _address: &str) -> Result<Home, String> {
        Err("this Lorefile was built without the `bucket` feature, so it can't keep a space in a bucket".into())
    }

    pub fn read<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnOnce(Moved) -> T) -> T {
        match *self {}
    }

    pub fn look_soon(&self, _moved: &dyn Fn(Moved)) -> Moved {
        match *self {}
    }

    pub fn write<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnMut(Moved) -> T) -> Result<T, String> {
        match *self {}
    }

    pub fn access<T>(&self, _moved: &dyn Fn(Moved), _run: impl FnOnce(Moved) -> T) -> T {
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
