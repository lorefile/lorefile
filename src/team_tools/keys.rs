//! App keys: what the page's "Make the key" and `lorefile token add … --mcp` both do. A key is made, and then given what it
//! may use; one that can't be given all of it isn't made.

use super::access::{Gives, To};
use super::files::Files;
use super::keeper::OwnLock;
use super::{mark, now_secs, Memory, Tools, Why};
use crate::tokens::{self, AppKey, Fail, Level};
use std::path::Path;
use std::sync::Arc;

/// What changes the folder's own list of keys, saved however that folder is saved.
pub type Save<'a> = &'a dyn Fn(&mut dyn FnMut() -> Result<(), Fail>) -> Result<(), Why>;

/// A change to the folder's keys, saved by itself: a folder without a bucket.
pub fn here(f: &mut dyn FnMut() -> Result<(), Fail>) -> Result<(), Why> {
    f().map_err(why)
}

pub fn why(e: Fail) -> Why {
    match e {
        Fail::Refused(e) => (400, e),
        Fail::Io(e) => (500, e),
    }
}

/// The app keys of a folder: every named token that is no person's, no customer's and makes no keys.
pub fn all(root: &Path) -> Vec<tokens::Row> {
    tokens::list(root).unwrap_or_default().into_iter().filter(|r| r.person.is_none() && r.kind.is_none()).collect()
}

/// What a key is for, as the log says it: `not production, held by Priya, until 1 Apr 2027`.
pub fn words(k: &AppKey) -> String {
    format!("{}, held by {}, {}", mark(k.production), k.holder.as_ref().map(|p| p.name.as_str()).unwrap_or("the owner"), k.ends.map(|e| format!("until {}, UTC", day(e))).unwrap_or_else(|| "with no end".into()))
}

pub fn day(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
}

/// A new key.
pub struct NewKey<'a> {
    pub name: &'a str,
    pub level: Level,
    pub private: bool,
    pub acts_as: Option<&'a str>,
    pub tools: Option<&'a crate::mcp::ToolSet>,
    pub spaces: &'a [String],
    pub is: &'a AppKey,
    /// What it may use, for each entry.
    pub uses: &'a [(String, Gives)],
}

/// Make it, and give it what it may use: its secret, to be shown once.
pub fn make(t: &Tools, root: &Path, save: Save, by: &str, new: &NewKey) -> Result<String, Why> {
    // refused before anything is made, when it can be
    if tokens::list(root).is_ok_and(|l| l.iter().any(|r| r.name == new.name)) {
        return Err((409, format!("There is a key or an AI app called {} already. Pick another name, or revoke that one first.", new.name)));
    }
    for (mcp, gives) in new.uses {
        t.may_be_given(mcp, &To::Key(String::new()), new.name, Some(Some(new.is.production)), gives)?;
    }
    let mut secret = String::new();
    t.done(by, &format!("made the key {} ({})", new.name, words(new.is)), || {
        save(&mut || {
            secret = tokens::add_for(root, new.name, new.level, new.private, new.acts_as, new.tools, new.spaces, Some(new.is))?;
            Ok(())
        })
    })?;
    let id = all(root).into_iter().find(|r| r.name == new.name).map(|r| r.id);
    let given = match &id {
        None => Err((500, "the key was saved and isn't there".to_string())),
        Some(id) => new.uses.iter().try_for_each(|(mcp, g)| t.give(by, mcp, To::Key(id.clone()), new.name, Some(Some(new.is.production)), g.clone())),
    };
    if let Err(w) = given {
        // a key that got less than was asked for would fail somewhere else, later
        let _ = t.clear(by, |to| matches!(to, To::Key(k) if Some(k) == id.as_ref()), new.name);
        // (taken back also when that can't be written in the log)
        let back = || save(&mut || tokens::revoke_said(root, new.name).map(|_| ()));
        if t.done(by, &format!("revoked the key {}: it couldn't be given what was asked", new.name), back).is_err() {
            let _ = back();
        }
        return Err(w);
    }
    Ok(secret)
}

/// Say, once, what a key made before is for.
pub fn say(t: &Tools, root: &Path, save: Save, by: &str, name: &str, is: &AppKey) -> Result<(), Why> {
    t.done(by, &format!("said what the key {} is for ({})", name, words(is)), || save(&mut || tokens::mark(root, name, is).map(|_| ())))
}

/// The secret before the one a key has now, while both work: until when. It stops at once when the key is replaced again.
pub fn before(root: &Path, name: &str) -> Option<String> {
    all(root).into_iter().find(|r| r.name == name).and_then(|r| r.old_until)
}

/// A new secret for a key: to be shown once. The old one stops in seven days, or `at_once`; one from before that, now.
pub fn replace(t: &Tools, root: &Path, save: Save, by: &str, name: &str, at_once: bool, ends: Option<Option<i64>>) -> Result<String, Why> {
    let mut secret = String::new();
    let older = if before(root, name).is_some() && !at_once { ", and the one from before that stopped at once" } else { "" };
    t.done(by, &format!("replaced the key {}: the old one {}{}", name, if at_once { "stopped at once" } else { "stops in 7 days" }, older), || {
        save(&mut || {
            secret = tokens::replace(root, name, at_once, ends)?;
            Ok(())
        })
    })?;
    Ok(secret)
}

/// A folder's team tools without a server: the command line's, on a folder that keeps its lists itself. It calls nobody.
pub fn at_rest<T>(root: &Path, f: impl FnOnce(&Tools) -> T) -> T {
    let (files, lock, memory) = (Files::new(root, None), OwnLock::new(root, false), Memory::default());
    f(&Tools { ws: "", lists: &files, lock: &lock, lock_far: false, log: &files, limits: &memory, doors: Arc::default(), memory: &memory, here_at_once: 0, most_at_once: 0 })
}

/// Take a folder's lines away that are over, without a server: of a key that was revoked, or a person who left.
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
pub fn forget(root: &Path, by: &str, named: &str, gone: impl Fn(&To) -> bool) {
    at_rest(root, |t| {
        if t.all().is_ok_and(|all| all.iter().any(|e| e.may.iter().any(|m| gone(&m.to)))) {
            let _ = t.clear(by, gone, named);
        }
    })
}

/// Whether a key ends within `days`, or has: in how many days (0: today, or it is over).
pub fn left(r: &tokens::Row) -> Option<i64> {
    r.ends.as_deref().map(|e| (tokens::moment(e) - now_secs()).max(0) / 86_400)
}
