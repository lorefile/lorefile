//! The four places an app that runs Lorefile inside it may replace (specs/2027-01-01-team-tools-open-source.md, Part 9): the
//! lists, the lock, the log and the limits. They are public, so they are written down in `src/api.rs`. A server of your own
//! keeps them in `.lorefile/` (`src/serve_team_tools.rs`).
//!
//! And what such an app does with its own lists beside a request (`TeamTools::give` and the ones after it).

pub use crate::api::{TeamToolsLimits, TeamToolsLists, TeamToolsLock, TeamToolsLog, TeamToolsRecord};

use super::access::To;
use super::outside::Doors;
use super::{store, Memory, Tools, Why};
use crate::api::{Error, TeamTools, TeamToolsWho};
use std::sync::Arc;

/// None of these calls opens a key, or locks one.
struct NoLock;

impl TeamToolsLock for NoLock {
    fn lock(&self, _: &str, _: &str, _: &str) -> Result<String, String> {
        Err("no key is locked here".into())
    }

    fn unlock(&self, _: &str, _: &str, _: &str) -> Result<String, String> {
        Err("no key is opened here".into())
    }
}

/// Whether whoever something is given to is there, as the page looks before it gives: of an app's own people, keys and spaces
/// only the app knows.
pub fn there(t: &Tools, who: &TeamToolsWho) -> Result<(), Why> {
    who.to.check().map_err(|w| (400, w))?;
    match &who.to {
        To::Owner => Ok(()),
        To::Group(s, _) => match t.lists.spaces(t.ws).map_err(store)? {
            Some(all) if all.contains(s) => Ok(()),
            Some(_) => Err((400, format!("no space named '{}'", s))),
            None => Err((400, "Nobody said which spaces there are, so nothing is given to everybody in one. Say it in TeamToolsLists::spaces first.".into())),
        },
        To::Person(id) | To::Key(id) => match t.lists.names(t.ws).map_err(store)? {
            None => Ok(()),
            Some(all) => match all.iter().find(|w| w.to == who.to) {
                None => Err((400, format!("TeamToolsLists::names doesn't name {}, so nothing is given to them.", id))),
                Some(w) if w.production != who.production => Err((403, format!("TeamToolsLists::names says something else of what {} is for.", who.name))),
                Some(_) => Ok(()),
            },
        },
    }
}

/// Something done with the lists of an app's own. Without them, or without a log, it is refused: what is given is never
/// left unsaid.
pub fn with<T>(set: &TeamTools, workspace: &str, f: impl FnOnce(&Tools) -> Result<T, Why>) -> Result<T, Error> {
    let (Some(lists), Some(log)) = (&set.lists, &set.log) else {
        return Err(Error::Refused { message: "Lorefile keeps the lists or the log of these team tools itself, so this is done on its page. Give TeamTools both of your app's own first: TeamTools::lists and TeamTools::log.".into() });
    };
    let memory = Memory::default();
    let tools = Tools {
        ws: workspace,
        lists: &**lists,
        lock: &NoLock,
        lock_far: false,
        log: &**log,
        limits: &memory,
        doors: Arc::new(Doors { typed_only: true, ..Default::default() }),
        memory: &memory,
        here_at_once: 1,
        most_at_once: 1,
    };
    f(&tools).map_err(|(status, message)| if status >= 500 { Error::Io { message } } else { Error::Refused { message } })
}
