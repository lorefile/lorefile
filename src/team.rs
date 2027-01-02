//! The people who share this server (#108). The owner, who has the login token, adds Sam and gets a
//! sign-in link for Sam, shown once; from then on Sam's browser is Sam to the server, whatever it
//! sends. A person's sign-in opens the page and never `/mcp`; the tokens of their AI apps
//! (`tokens.rs`) open `/mcp` and never the page.
//!
//! `<dir>/.lorefile/team.json` keeps a name, an id, when the person was added and two hashes: of the
//! token in the link (`lfp_`, 256 random bits, so no slow hash) and of the cookie made from it. It is
//! kept as `tokens.json` is: the same lock, the same place (`signin`), mode 0600, read again when its
//! size or time changes, and a file that can't be read signs everybody out, never in. When each person
//! was last here goes to `team-seen.json`, so a page load can't race a Remove and put a person back.
//!
//! Access per space (specs/2026-12-18-access-per-space-in-workspace.md): a person may carry `access`,
//! the spaces they open and their role in each, or one role in every space. One without it opens every
//! space as an Editor, as everybody did before. The file is version 2 once anybody carries `access`, so
//! a Lorefile before that refuses it and signs nobody in but the owner, never everybody everywhere.
//! Every change to who opens what is a line in `team-log.jsonl`, beside the file, never in git.

use crate::api::{Access, Role};
use crate::oauth::{hash, hmac, random, stamp, write_private};
use crate::serve::{base64url, same_token};
use crate::tokens::Fail;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

/// What every person's token starts with.
pub const PREFIX: &str = "lfp_";
/// The most people one folder keeps.
pub const MAX: usize = 100;
/// "Last here" is saved at most this often for one person, in seconds.
const SEEN_SAVE_EVERY: i64 = 300;
const VERSION: u32 = 1;
/// The file's version once a person carries `access`: an older Lorefile refuses it, and so signs nobody
/// in but the owner, rather than reading it without the lists and opening every space to everybody.
const VERSION_ACCESS: u32 = 2;
const NAME: &str = "team.json";
const SEEN: &str = "team-seen.json";
/// Who changed what, one JSON line each (access per space, Part 8).
const LOG: &str = "team-log.jsonl";
/// Who a change from the command line is by, in the log.
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
pub const BY_CLI: &str = "the command line";
/// Who a change from an app's `lorefile::Team` is by, in the log.
pub const BY_LIBRARY: &str = "an app (lorefile::Team)";
pub(crate) const LOCK: &str = "team.lock";

/// One person, as the rest of the server knows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    who: Person,
    /// The hash of the token in the sign-in link.
    hash: String,
    /// The hash of the cookie their browsers hold; none after Sign out, until the link is opened again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<String>,
    /// What the last Sign out changed their cookie to; empty before the first.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sign_out: String,
    created: String,
    /// The spaces they open and their role in each (access per space); `None`: every space, as an Editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access: Option<Access>,
}

impl Stored {
    /// What they open: their `access`, or every space as an Editor.
    fn access(&self) -> Access {
        self.access.clone().unwrap_or_else(|| Access::every(Role::Editor))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    version: u32,
    people: Vec<Stored>,
}

/// One person as every list shows them (Settings › Team, `lorefile team list`, the library's
/// `Team::list`): never the token, never a hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub name: String,
    pub created: String,
    pub last_seen: Option<String>,
    /// Which spaces they open, and as what.
    pub access: Access,
    /// Spaces of their list the folder no longer holds.
    pub gone: Vec<String>,
}

/// Two names that stand for one person, or that would share one draft.
pub fn same_person(a: &str, b: &str) -> bool {
    crate::policy::one_person(a, b) || crate::branch::draft_id(a) == crate::branch::draft_id(b)
}

/// The cookie made from a person's token: never the token, and another after each Sign out.
fn cookie_of(token: &str, sign_out: &str) -> String {
    base64url(&hmac(token.as_bytes(), format!("lorefile page sign-in, a person, version 1\n{}", sign_out).as_bytes()))
}

/// Where the people are now (`signin`).
pub fn file_of(root: &Path) -> PathBuf {
    crate::signin::now(root, NAME)
}

fn seen_file_of(root: &Path) -> PathBuf {
    file_of(root).with_file_name(SEEN)
}

fn read_at(at: &crate::signin::Place) -> Result<Vec<Stored>, String> {
    let text = match at.read() {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let f: File = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if !(VERSION..=VERSION_ACCESS).contains(&f.version) {
        return Err(format!("it is version {}, and this Lorefile reads versions {} and {}", f.version, VERSION, VERSION_ACCESS));
    }
    // a version 1 file that holds a list is not one Lorefile wrote: an older one would read it without
    if f.version == VERSION {
        if let Some(p) = f.people.iter().find(|p| p.access.is_some()) {
            return Err(format!("the entry `{}` says which spaces they open, which a version 1 file never does", p.who.name.chars().take(40).collect::<String>()));
        }
    }
    let hashed = |h: &str| h.strip_prefix("sha256:").is_some_and(|x| x.len() == 64);
    for (i, p) in f.people.iter().enumerate() {
        if p.who.id.is_empty() || name_ok(&p.who.name).as_deref() != Ok(p.who.name.as_str()) || !hashed(&p.hash) || !p.page.as_deref().is_none_or(hashed) || f.people[..i].iter().any(|q| q.who.id == p.who.id || same_person(&q.who.name, &p.who.name)) {
            return Err(format!("the entry `{}` is not one Lorefile writes", p.who.name.chars().take(40).collect::<String>()));
        }
    }
    Ok(f.people)
}

fn write(root: &Path, people: &[Stored]) -> Result<(), String> {
    let at = crate::signin::place(root, NAME, true);
    let path = at.to_write().map_err(|e| format!("could not save {}: {}", at.path.display(), e))?;
    // version 2 once anybody carries a list, or a space is archived or made on somebody's branch (an older Lorefile
    // would show it, and publish it space by space), back to 1 when the last of these goes
    let archived = crate::space_list::read(root).map(|l| l.spaces.values().any(|e| !e.state.is_live())).unwrap_or(true);
    let version = if archived || people.iter().any(|p| p.access.is_some()) { VERSION_ACCESS } else { VERSION };
    let text = serde_json::to_string_pretty(&File { version, people: people.to_vec() }).map_err(|e| e.to_string())? + "\n";
    write_private(&path, &text).map_err(|e| format!("could not save {}: {}", path.display(), e))
}

fn read_seen(root: &Path) -> HashMap<String, String> {
    crate::spaces::read_plain(&seen_file_of(root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Read the file, change it and write it back, under its lock.
fn change<T>(root: &Path, how: impl FnOnce(&mut Vec<Stored>) -> Result<T, Fail>) -> Result<T, Fail> {
    let _lock = crate::bucket::list_lock(root, LOCK).map_err(Fail::Io)?;
    let mut people = read_at(&crate::signin::place(root, NAME, false)).map_err(|why| Fail::Io(unread(root, &why)))?;
    let out = how(&mut people)?;
    write(root, &people).map_err(Fail::Io)?;
    Ok(out)
}

fn unread(root: &Path, why: &str) -> String {
    format!("{} could not be read ({}): nobody but the owner can sign in until it is fixed or deleted", file_of(root).display(), why)
}

/// A name a person can have: one that stands in history as it is typed (`trust::by_words`) and is a
/// person's (`run::person_ok`).
pub fn name_ok(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err("type the person's name".into());
    }
    if crate::trust::who_said(&crate::trust::by_words(Some(&name), "page")) != name {
        return Err(format!("\"{}\" can't be a name here: up to 60 letters, digits, spaces and . - ' _ (no \"agent\", and not the words \"via\" or \"as\")", name.chars().take(60).collect::<String>()));
    }
    crate::run::person_ok(&name).map_err(|_| format!("\"{}\" reads as an AI app's name or a stand-in: add the person by name. Their AI apps get tokens of their own.", name))
}

/// Add a person: who they are now, and the token of their sign-in link, to be shown once.
pub fn add(root: &Path, name: &str) -> Result<(Person, String), Fail> {
    add_with(root, name, None, BY_LIBRARY)
}

/// Add a person who opens what `access` says (`None`: every space, as an Editor), by `by` (the log's
/// name for whoever added them). A space id the folder doesn't hold is refused.
pub fn add_with(root: &Path, name: &str, access: Option<&Access>, by: &str) -> Result<(Person, String), Fail> {
    let name = name_ok(name).map_err(Fail::Refused)?;
    let access = match access.filter(|a| !plain(a)) {
        Some(a) => Some(known(root, a).map_err(Fail::Refused)?),
        None => None,
    };
    let made = change(root, |people| {
        if let Some(p) = people.iter().find(|p| same_person(&p.who.name, &name)) {
            return Err(Fail::Refused(if p.who.name == name { format!("{} is on the team already. Remove {} first to make a new link.", name, name) } else { format!("\"{}\" and {}, who is on the team, would read as one person. Add a family name or an initial.", name, p.who.name) }));
        }
        if people.len() >= MAX {
            return Err(Fail::Refused(format!("{} people is the most. Remove one first.", MAX)));
        }
        let none = || Fail::Io("the operating system gave no random bytes for the sign-in link".into());
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(none)?);
        let who = Person { id: format!("u{}", random(9).ok_or_else(none)?), name };
        people.push(Stored { who: who.clone(), hash: hash(&token), page: Some(hash(&cookie_of(&token, ""))), sign_out: String::new(), created: stamp(chrono::Utc::now().timestamp()), access: access.clone() });
        Ok((who, token))
    })?;
    let opens = access.clone().unwrap_or_else(|| Access::every(Role::Editor));
    log(root, by, &made.0.name, &touched(None, &opens), &format!("added {}: {}", made.0.name, opens_words(&opens)));
    Ok(made)
}

/// What a person opens, as the log says it: `every space, Editor`, `acme-base (Reader), client-globex (Suggester)`.
pub fn opens_words(a: &Access) -> String {
    match a.spaces() {
        None => format!("every space, {}", a.every_role().unwrap_or(Role::Editor).title()),
        Some(l) if l.is_empty() => "no space".into(),
        Some(l) => l.iter().map(|(k, r)| format!("{} ({})", k, r.title())).collect::<Vec<_>>().join(", "),
    }
}

/// Every space as an Editor: what a person with no `access` opens, so it is kept as none (and the file stays version
/// 1 while nobody opens less).
fn plain(a: &Access) -> bool {
    *a == Access::every(Role::Editor)
}

/// The spaces a change from `before` to `after` touches, for the log and the event: those either names, or
/// none when both are every space.
fn touched(before: Option<&Access>, after: &Access) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in before.into_iter().chain(std::iter::once(after)) {
        for (k, _) in a.spaces().unwrap_or_default() {
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// The spaces of the folder `root`, by id.
fn spaces_here(root: &Path) -> Vec<String> {
    crate::spaces::Registry::discover(root, false, false).map(|r| r.user_spaces().iter().map(|s| s.id.clone()).collect()).unwrap_or_default()
}

/// `a` with each space resolved to the folder's own id (in any capitals); one the folder doesn't hold is
/// refused with the registry's sentence, so a typo never gives somebody a space that isn't there.
fn known(root: &Path, a: &Access) -> Result<Access, String> {
    let Some(list) = a.spaces() else { return Ok(a.clone()) };
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let mut out: Vec<(String, Role)> = Vec::new();
    for (id, role) in list {
        if id.trim().is_empty() {
            return Err("a space is named by its id, like acme-dev".into());
        }
        let found = reg.resolve(Some(&id))?;
        if reg.info(&found).is_some_and(|s| s.builtin) {
            return Err(format!("{} is a shipped example: everybody who opens every space reads it, and nobody else", found));
        }
        out.retain(|(k, _)| *k != found);
        out.push((found, role));
    }
    Ok(Access::only(out.iter().map(|(k, r)| (k.as_str(), *r))))
}

/// One change to who opens what, as it was made.
#[derive(Debug, Clone)]
pub struct Changed {
    pub person: Person,
    /// The spaces it touches, by id; empty for every space.
    pub spaces: Vec<String>,
    /// In words, as the log keeps it: `gave Priya client-northwind as Reader`.
    pub said: String,
}

/// Change what a person opens to `access` (`None`: every space, as an Editor), by `by`. A space id the folder
/// doesn't hold is refused. Nothing is written, and nothing logged, when it is what they open already.
pub fn set_access(root: &Path, name: &str, access: Option<&Access>, by: &str) -> Result<Changed, Fail> {
    let access = match access.filter(|a| !plain(a)) {
        Some(a) => Some(known(root, a).map_err(Fail::Refused)?),
        None => None,
    };
    let (who, before) = change(root, |people| {
        let p = find(people, name)?;
        let before = p.access();
        p.access = access.clone();
        Ok((p.who.clone(), before))
    })?;
    let after = access.unwrap_or_else(|| Access::every(Role::Editor));
    let said = if before == after { format!("left {} as they were: {}", who.name, opens_words(&after)) } else { format!("changed {}: {} → {}", who.name, opens_words(&before), opens_words(&after)) };
    let spaces = touched(Some(&before), &after);
    if before != after {
        log(root, by, &who.name, &spaces, &said);
    }
    Ok(Changed { person: who, spaces, said })
}

/// Give a person `role` in one space, or take the space away (`None`), by `by`. `as_owner_of`: the change is
/// made by an Owner of that space, not the workspace's owner (Part 8): it is refused for somebody set to every
/// space, whom only the workspace's owner changes. For the workspace's owner, a person set to every space who
/// is given one space opens that space only from then on (the answer says so).
pub fn set_role(root: &Path, name: &str, space: &str, role: Option<Role>, by: &str, as_owner_of: bool) -> Result<Changed, Fail> {
    let space = match role {
        // taking a space away needs no folder of that name: a list may name one that is gone
        None => space.trim().to_string(),
        Some(_) => known(root, &Access::only([(space, Role::Reader)])).map_err(Fail::Refused)?.spaces().unwrap_or_default().into_iter().next().map(|(k, _)| k).unwrap_or_default(),
    };
    let (who, before, after) = change(root, |people| {
        let p = find(people, name)?;
        let before = p.access();
        if before.every_role().is_some() {
            if as_owner_of {
                return Err(Fail::Refused(format!("{} opens every space, as {}: only the workspace's owner changes that.", p.who.name, before.every_role().unwrap_or(Role::Editor).title())));
            }
            if role.is_none() {
                return Err(Fail::Refused(format!("{} opens every space. Give them a list of their own first: lorefile team access {} --space <id>=<role>", p.who.name, p.who.name)));
            }
        }
        let after = match (before.every_role(), role) {
            (Some(_), Some(r)) => Access::only([(space.as_str(), r)]),
            _ => before.with(&space, role),
        };
        p.access = Some(after.clone()).filter(|a| !plain(a));
        Ok((p.who.clone(), before, after))
    })?;
    let said = match (before.role_in(&space).filter(|_| before.every_role().is_none()), role) {
        (_, _) if before == after => format!("left {} as they were in {}", who.name, space),
        (None, Some(r)) if before.every_role().is_some() => format!("gave {} {} as {}; they open that space only now (was: {})", who.name, space, r.title(), opens_words(&before)),
        (None, Some(r)) => format!("gave {} {} as {}", who.name, space, r.title()),
        (Some(b), Some(r)) => format!("changed {} in {}: {} → {}", who.name, space, b.title(), r.title()),
        (Some(b), None) => format!("took {} away from {} (was {})", space, who.name, b.title()),
        (None, None) => format!("left {} as they were in {}", who.name, space),
    };
    if before != after {
        log(root, by, &who.name, std::slice::from_ref(&space), &said);
    }
    Ok(Changed { person: who, spaces: vec![space], said })
}

/// Several of `set_role`'s changes to one person as one: each space in `give` with its role, then each in `take` taken
/// away, checked together first and written once, with one line in the log (`lorefile team access` with several
/// `--space` and `--remove-space`). Any one refused leaves the person as they were. By the workspace's owner.
pub fn set_roles(root: &Path, name: &str, give: &[(String, Role)], take: &[String], by: &str) -> Result<Changed, Fail> {
    let give = match give.is_empty() {
        true => Vec::new(),
        false => known(root, &Access::only(give.iter().map(|(k, r)| (k.as_str(), *r)))).map_err(Fail::Refused)?.spaces().unwrap_or_default(),
    };
    let take: Vec<String> = take.iter().map(|s| s.trim().to_string()).collect();
    let (who, before, after) = change(root, |people| {
        let p = find(people, name)?;
        let before = p.access();
        let mut after = match (before.every_role(), give.is_empty()) {
            // somebody set to every space who is given spaces opens those only from then on, as with one
            (Some(_), false) => Access::only(give.iter().map(|(k, r)| (k.as_str(), *r))),
            (Some(_), true) if !take.is_empty() => return Err(Fail::Refused(format!("{} opens every space. Give them a list of their own first: lorefile team access {} --space <id>=<role>", p.who.name, p.who.name))),
            _ => give.iter().fold(before.clone(), |a, (k, r)| a.with(k, Some(*r))),
        };
        for id in &take {
            after = after.with(id, None);
        }
        p.access = Some(after.clone()).filter(|a| !plain(a));
        Ok((p.who.clone(), before, after))
    })?;
    let said = if before == after { format!("left {} as they were: {}", who.name, opens_words(&after)) } else { format!("changed {}: {} → {}", who.name, opens_words(&before), opens_words(&after)) };
    let spaces = touched(Some(&before), &after);
    if before != after {
        log(root, by, &who.name, &spaces, &said);
    }
    Ok(Changed { person: who, spaces, said })
}

/// The people whose list names the space `id`, by name (access per space, Part 10: a new space that takes an id
/// still on somebody's list asks first). Somebody set to every space has no list, and is not one of them.
pub fn listing(root: &Path, id: &str) -> Result<Vec<String>, String> {
    let people = read_at(&crate::signin::place(root, NAME, false)).map_err(|why| format!("{} can't be read ({})", NAME, why))?;
    Ok(people.iter().filter(|p| p.access.as_ref().and_then(|a| a.spaces()).is_some_and(|l| l.iter().any(|(k, _)| k == id))).map(|p| p.who.name.clone()).collect())
}

/// Take the space `id` out of every person's list, by `by`, a line in the log each: what a new space that takes
/// the id does when its maker says "Clear them". The people it was taken from.
pub fn drop_space(root: &Path, id: &str, by: &str) -> Result<Vec<String>, Fail> {
    if listing(root, id).map_err(Fail::Io)?.is_empty() {
        return Ok(Vec::new());
    }
    let gone = change(root, |people| {
        let mut gone = Vec::new();
        for p in people.iter_mut() {
            if let Some(a) = p.access.as_ref().filter(|a| a.role_in(id).is_some() && a.every_role().is_none()) {
                p.access = Some(a.with(id, None));
                gone.push(p.who.name.clone());
            }
        }
        Ok(gone)
    })?;
    for name in &gone {
        log(root, by, name, &[id.to_string()], &format!("took {} away from {}: a new space took its id", id, name));
    }
    Ok(gone)
}

/// The person a typed name is, in the file as it is being changed.
fn find<'a>(people: &'a mut [Stored], name: &str) -> Result<&'a mut Stored, Fail> {
    let i = people.iter().position(|p| p.who.name == name.trim()).or_else(|| people.iter().position(|p| same_person(&p.who.name, name)));
    let i = i.ok_or_else(|| Fail::Refused(format!("nobody named {} is on the team. lorefile team list shows who is.", name.trim())))?;
    Ok(&mut people[i])
}

/// Where the log is: beside `team.json`.
fn log_file_of(root: &Path) -> PathBuf {
    file_of(root).with_file_name(LOG)
}

/// One line in the log. A log that can't be written loses the line, never the change: the change is in
/// `team.json` already.
fn log(root: &Path, by: &str, person: &str, spaces: &[String], said: &str) {
    let line = json!({ "at": stamp(chrono::Utc::now().timestamp()), "by": by, "person": person, "spaces": spaces, "said": said }).to_string() + "\n";
    let path = log_file_of(root);
    let _lock = crate::bucket::list_lock(root, LOG_LOCK);
    let had = crate::spaces::read_plain(&path).unwrap_or_default();
    // the newest 2,000 lines are kept
    let mut lines: Vec<&str> = had.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() >= 2000 {
        lines.drain(..lines.len() + 1 - 2000);
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&line);
    let _ = write_private(&path, &text);
}

/// Held while a line is added to the log (a bucket's server holds it too, while it lines the log up with the bucket's).
pub(crate) const LOG_LOCK: &str = "team-log.lock";

/// A line in the team's log about something else than one person (a space archived or restored, Part 14).
pub fn log_line(root: &Path, by: &str, person: &str, spaces: &[String], said: &str) {
    log(root, by, person, spaces, said);
}

/// Write `team.json` again, unchanged but for its version: after a space is archived or restored, so a Lorefile
/// before this release refuses it while any space is archived. No file, nothing to write.
pub fn write_again(root: &Path) {
    if read_at(&crate::signin::place(root, NAME, false)).is_ok_and(|p| !p.is_empty()) {
        let _ = change(root, |_| Ok(()));
    }
}

/// The log, newest first: each line `{at, by, person, spaces, said}`. `only`: the lines that touch this space.
pub fn read_log(root: &Path, only: Option<&str>) -> Vec<Json> {
    let text = crate::spaces::read_plain(&log_file_of(root)).unwrap_or_default();
    let touches = |j: &Json, s: &str| j["spaces"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(s)));
    let all: Vec<Json> = text.lines().filter_map(|l| serde_json::from_str::<Json>(l).ok()).collect();
    // a space's own lines start after its id was last deleted for good: a new space with that id has a log of its own
    let from = only.and_then(|s| all.iter().rposition(|j| touches(j, s) && j["said"].as_str() == Some(deleted_said(s).as_str())).map(|i| i + 1)).unwrap_or(0);
    let mut out: Vec<Json> = all.into_iter().skip(from).filter(|j| only.is_none_or(|s| touches(j, s))).collect();
    out.reverse();
    out
}

/// The log's line for a space deleted for good (`workspace::delete`), which ends that space's own log.
pub(crate) fn deleted_said(id: &str) -> String {
    format!("deleted {} for good", id)
}

/// Every person, in the order they were added. Reads only.
pub fn list(root: &Path) -> Result<Vec<Row>, String> {
    let people = read_at(&crate::signin::place(root, NAME, false)).map_err(|why| unread(root, &why))?;
    let seen = read_seen(root);
    let here = if people.iter().any(|p| p.access.as_ref().is_some_and(|a| a.spaces().is_some())) { spaces_here(root) } else { Vec::new() };
    Ok(people
        .iter()
        .map(|p| {
            let access = p.access();
            let gone = access.spaces().unwrap_or_default().into_iter().map(|(k, _)| k).filter(|k| !here.contains(k)).collect();
            Row { name: p.who.name.clone(), created: p.created.clone(), last_seen: seen.get(&p.who.id).cloned(), access, gone }
        })
        .collect())
}

/// Remove a person: their sign-in, and with it every token and connection that is theirs, is refused
/// from the server's next request. Their tokens leave `tokens.json` too; their draft stays.
pub fn remove(root: &Path, name: &str) -> Result<Person, Fail> {
    remove_by(root, name, BY_LIBRARY)
}

/// `remove`, said in the log as by `by`.
pub fn remove_by(root: &Path, name: &str, by: &str) -> Result<Person, Fail> {
    let (gone, had) = change(root, |people| {
        let i = people.iter().position(|p| p.who.name == name.trim()).or_else(|| people.iter().position(|p| same_person(&p.who.name, name)));
        let i = i.ok_or_else(|| Fail::Refused(format!("nobody named {} is on the team. lorefile team list shows who is.", name.trim())))?;
        let p = people.remove(i);
        let had = p.access();
        Ok((p.who, had))
    })?;
    log(root, by, &gone.name, &touched(None, &had), &format!("removed {} (was: {})", gone.name, opens_words(&had)));
    // refused already, as the person they belong to is gone: this only tidies the list
    let _ = crate::tokens::revoke_theirs(root, &gone.id);
    Ok(gone)
}

#[derive(Default)]
struct State {
    /// The file's size and time when last read; `None` when there was none.
    file: Option<(u64, Option<SystemTime>)>,
    people: Vec<Stored>,
    /// Why the file couldn't be read.
    broken: Option<String>,
    seen: HashMap<String, i64>,
    saved: HashMap<String, i64>,
    /// The server has started: what it knows stands while git gives no answer.
    read: bool,
    told: Option<crate::signin::Told>,
}

/// The server's view of `team.json`.
pub struct Live {
    root: PathBuf,
    state: Mutex<State>,
}

impl Live {
    pub fn open(root: &Path) -> Live {
        let t = Live { root: root.to_path_buf(), state: Mutex::new(State::default()) };
        t.lock().read = true;
        t
    }

    /// The state, its file read again when it changed.
    fn lock(&self) -> MutexGuard<'_, State> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.reload(&mut st);
        st
    }

    fn reload(&self, st: &mut State) {
        let now = std::fs::metadata(file_of(&self.root)).ok().map(|m| (m.len(), m.modified().ok()));
        if now == st.file {
            return;
        }
        let at = if st.read { crate::signin::place_while_running(&self.root, NAME) } else { crate::signin::place(&self.root, NAME, false) };
        if st.read && at.told.as_ref().is_some_and(|t| t.unchecked()) {
            return;
        }
        st.file = now;
        st.told = at.told.clone();
        (st.people, st.broken) = match read_at(&at) {
            Ok(people) => (people, None),
            Err(why) => {
                crate::notice(&format!("Team    {}", unread(&self.root, &why)));
                (Vec::new(), Some(why))
            }
        };
    }

    /// What the server's first lines say of the file.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))] // the program's lines
    pub fn told(&self) -> Option<crate::signin::Told> {
        self.lock().told.clone()
    }

    /// Everybody's name, for the start-up line.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))] // the program's lines
    pub fn names(&self) -> Vec<String> {
        self.lock().people.iter().map(|p| p.who.name.clone()).collect()
    }

    /// A person the page removed: gone from what this server knows, even while git gives no answer about
    /// the file and it can't be read again.
    pub fn forget(&self, id: &str) {
        self.lock().people.retain(|p| p.who.id != id);
    }

    /// Whether anybody was added.
    pub fn any(&self) -> bool {
        !self.lock().people.is_empty()
    }

    /// Whether the person `id` is still on the team: what their tokens and connections hang on.
    pub fn has(&self, id: &str) -> bool {
        self.lock().people.iter().any(|p| p.who.id == id)
    }

    /// What the person `id` opens, read from the file as it is now (access per space): `None` when they are
    /// not on the team, so their tokens and connections open nothing.
    pub fn access_of(&self, id: &str) -> Option<Access> {
        self.lock().people.iter().find(|p| p.who.id == id).map(Stored::access)
    }

    /// The people set to every space, by name (0.4.38: who opens a new one).
    pub fn every_space(&self) -> Vec<String> {
        self.lock().people.iter().filter(|p| p.access().every_role().is_some()).map(|p| p.who.name.clone()).collect()
    }

    /// Whether anybody opens some spaces only, or another role than Editor (Settings › Team starts the
    /// invite's "Choose spaces and roles" open then, decision 3; the start-up lines mention it).
    pub fn any_limited(&self) -> bool {
        self.lock().people.iter().any(|p| p.access.is_some())
    }

    /// Everybody, with what they open: for a space's own people card.
    pub fn everyone(&self) -> Vec<(Person, Access)> {
        self.lock().people.iter().map(|p| (p.who.clone(), p.access())).collect()
    }

    /// The person a typed name would be taken for.
    pub fn named(&self, name: &str) -> Option<Person> {
        self.lock().people.iter().find(|p| same_person(&p.who.name, name)).map(|p| p.who.clone())
    }

    /// Whose browser holds this cookie.
    pub fn by_cookie(&self, cookie: &str) -> Option<Person> {
        let mut st = self.lock();
        if st.people.is_empty() || cookie.is_empty() {
            return None;
        }
        let h = hash(cookie);
        let who = st.people.iter().find(|p| p.page.as_deref().is_some_and(|want| same_token(&h, want)))?.who.clone();
        let now = chrono::Utc::now().timestamp();
        st.seen.insert(who.id.clone(), now);
        if st.saved.get(&who.id).is_none_or(|at| now - at >= SEEN_SAVE_EVERY) {
            st.saved.insert(who.id.clone(), now);
            self.save_seen(&st);
        }
        Some(who)
    }

    fn save_seen(&self, st: &State) {
        let mut seen = read_seen(&self.root);
        seen.extend(st.seen.iter().map(|(id, at)| (id.clone(), stamp(*at))));
        seen.retain(|id, _| st.people.iter().any(|p| &p.who.id == id));
        if let Ok(text) = serde_json::to_string_pretty(&seen) {
            let _ = write_private(&seen_file_of(&self.root), &(text + "\n"));
        }
    }

    /// Whether this is the token of somebody on the team. Nothing is written.
    pub fn knows(&self, token: &str) -> bool {
        let h = hash(token);
        token.starts_with(PREFIX) && self.lock().people.iter().any(|p| same_token(&h, &p.hash))
    }

    /// The sign-in link was opened, or its token pasted: the cookie for that browser.
    pub fn sign_in(&self, token: &str) -> Option<String> {
        if !token.starts_with(PREFIX) {
            return None;
        }
        let h = hash(token);
        let p = self.lock().people.iter().find(|p| same_token(&h, &p.hash))?.clone();
        let cookie = cookie_of(token, &p.sign_out);
        let page = hash(&cookie);
        if p.page.as_deref() != Some(page.as_str()) {
            // the first sign-in since a Sign out: read under the lock, so a person removed meanwhile stays removed
            change(&self.root, |people| {
                let q = people.iter_mut().find(|q| q.who.id == p.who.id && q.sign_out == p.sign_out).ok_or_else(|| Fail::Refused("signed out again".into()))?;
                q.page = Some(page);
                Ok(())
            })
            .ok()?;
        }
        Some(cookie)
    }

    /// Sign out: every browser of this person's, a copy of their cookie too, and nobody else's. The
    /// link signs them in again.
    pub fn sign_out(&self, id: &str) -> Result<(), String> {
        change(&self.root, |people| {
            let next = random(9).ok_or_else(|| Fail::Io("the operating system gave no random bytes".into()))?;
            if let Some(p) = people.iter_mut().find(|p| p.who.id == id) {
                p.sign_out = next;
                p.page = None;
            }
            Ok(())
        })
        .map_err(|f| f.to_string())
    }

    /// Settings › Team. `whole`: the owner's list, with when each was added and last here.
    pub fn json(&self, whole: bool) -> Json {
        let st = self.lock();
        let mut seen = read_seen(&self.root);
        seen.extend(st.seen.iter().map(|(id, at)| (id.clone(), stamp(*at))));
        // which spaces each opens is the owner's to see (Part 3): everybody else sees names only
        let people: Vec<Json> = st.people.iter().map(|p| if whole { json!({ "name": p.who.name, "created": p.created, "last_seen": seen.get(&p.who.id), "access": p.access() }) } else { json!({ "name": p.who.name }) }).collect();
        let mut j = json!({ "people": people });
        if let Some(why) = st.broken.as_ref().filter(|_| whole) {
            j["error"] = json!(unread(&self.root, why));
        }
        j
    }
}

/// Tests only: a change to every person, with a moment between reading the file and writing it.
#[cfg(all(test, feature = "bucket"))]
pub(crate) fn slowly(root: &Path, moment: impl FnOnce()) {
    change(root, |people| {
        moment();
        people.iter_mut().for_each(|p| p.page = Some(hash(&p.created)));
        Ok(())
    })
    .map_err(|e| e.to_string())
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-team-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_file_keeps_hashes_only_and_a_person_is_their_cookie() {
        let d = folder("file");
        let (sam, token) = add(&d, " Sam ").unwrap();
        let (priya, hers) = add(&d, "Priya K").unwrap();
        assert!(token.starts_with(PREFIX) && token.len() == 47 && token != hers && sam.name == "Sam");
        let team = Live::open(&d);
        let (a, b) = (team.sign_in(&token).unwrap(), team.sign_in(&hers).unwrap());
        assert_eq!((team.by_cookie(&a), team.by_cookie(&b)), (Some(sam.clone()), Some(priya.clone())));
        let text = std::fs::read_to_string(d.join(".lorefile/team.json")).unwrap();
        for secret in [&token[4..], &hers[4..], a.as_str(), b.as_str()] {
            assert!(!text.contains(secret), "{}", text);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join(".lorefile/team.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // nothing else signs in: the token as a cookie, the cookie as a token, what the file holds
        for bad in [token.as_str(), &hash(&token), &hash(&a), "", PREFIX] {
            assert_eq!(team.by_cookie(bad), None, "{}", bad);
        }
        for bad in [a.as_str(), &hash(&token), &token[..46], "", PREFIX] {
            assert_eq!(team.sign_in(bad), None, "{}", bad);
        }
        assert!(list(&d).unwrap().iter().all(|p| p.last_seen.is_some()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_is_one_persons_and_no_ai_apps() {
        let d = folder("names");
        add(&d, "Sam K").unwrap();
        let no = |n: &str| matches!(add(&d, n), Err(Fail::Refused(_)));
        // the same person, or the same draft (drafts/sam-k)
        for n in ["Sam K", "sam k", "Sam-K", "SamK", "Sam K."] {
            assert!(no(n), "{}", n);
        }
        for n in ["", "  ", "Claude", "the user", "agent smith", "Sam via page", "a\"b", "admin", &"x".repeat(61)] {
            assert!(no(n), "{:?}", n);
        }
        add(&d, "Sam").unwrap();
        add(&d, "Zoë O'Neil").unwrap();
        assert_eq!(list(&d).unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Sam K", "Sam", "Zoë O'Neil"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sign_out_ends_one_persons_browsers_and_the_link_works_again() {
        let d = folder("out");
        let ((sam, token), (_, hers)) = (add(&d, "Sam").unwrap(), add(&d, "Priya").unwrap());
        let team = Live::open(&d);
        let (old, b) = (team.sign_in(&token).unwrap(), team.sign_in(&hers).unwrap());
        assert_eq!(team.sign_in(&token).unwrap(), old, "another browser of Sam's");
        team.sign_out(&sam.id).unwrap();
        assert!(team.by_cookie(&old).is_none() && team.by_cookie(&b).is_some());
        let new = team.sign_in(&token).unwrap();
        assert!(new != old && team.by_cookie(&new) == Some(sam) && team.by_cookie(&old).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Removed by another process (`lorefile team remove`): refused at the next request. The same name
    /// added again is another person.
    #[test]
    fn a_removed_person_is_gone_at_once_and_a_broken_file_signs_nobody_in() {
        let d = folder("gone");
        let (sam, token) = add(&d, "Sam").unwrap();
        let team = Live::open(&d);
        let cookie = team.sign_in(&token).unwrap();
        assert!(team.has(&sam.id) && team.any() && team.named("sam").is_some());
        assert_eq!(remove(&d, "sam").unwrap(), sam);
        assert!(team.by_cookie(&cookie).is_none() && team.sign_in(&token).is_none() && !team.has(&sam.id) && !team.any());
        assert!(matches!(remove(&d, "Sam"), Err(Fail::Refused(_))));
        let (again, t2) = add(&d, "Sam").unwrap();
        assert!(again.id != sam.id && team.by_cookie(&cookie).is_none());
        let c2 = team.sign_in(&t2).unwrap();
        let file = d.join(".lorefile/team.json");
        let good = std::fs::read_to_string(&file).unwrap();
        for bad in ["", "{", "{\"version\": 3, \"people\": []}", &good.replace("\"Sam\"", "\"Claude\""), &good.replace("sha256:", "")] {
            std::fs::write(&file, bad).unwrap();
            assert!(team.by_cookie(&c2).is_none() && !team.has(&again.id) && team.json(true)["error"].is_string(), "{}", bad);
            assert!(matches!(add(&d, "Priya"), Err(Fail::Io(_))), "nothing writes over it");
        }
        std::fs::write(&file, &good).unwrap();
        assert_eq!(team.by_cookie(&c2), Some(again));
        let _ = std::fs::remove_dir_all(&d);
    }
}
