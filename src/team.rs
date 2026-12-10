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
const NAME: &str = "team.json";
const SEEN: &str = "team-seen.json";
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
    if f.version != VERSION {
        return Err(format!("it is version {}, and this Lorefile reads version {}", f.version, VERSION));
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
    let text = serde_json::to_string_pretty(&File { version: VERSION, people: people.to_vec() }).map_err(|e| e.to_string())? + "\n";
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
    let name = name_ok(name).map_err(Fail::Refused)?;
    change(root, |people| {
        if let Some(p) = people.iter().find(|p| same_person(&p.who.name, &name)) {
            return Err(Fail::Refused(if p.who.name == name { format!("{} is on the team already. Remove {} first to make a new link.", name, name) } else { format!("\"{}\" and {}, who is on the team, would read as one person. Add a family name or an initial.", name, p.who.name) }));
        }
        if people.len() >= MAX {
            return Err(Fail::Refused(format!("{} people is the most. Remove one first.", MAX)));
        }
        let none = || Fail::Io("the operating system gave no random bytes for the sign-in link".into());
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(none)?);
        let who = Person { id: format!("u{}", random(9).ok_or_else(none)?), name };
        people.push(Stored { who: who.clone(), hash: hash(&token), page: Some(hash(&cookie_of(&token, ""))), sign_out: String::new(), created: stamp(chrono::Utc::now().timestamp()) });
        Ok((who, token))
    })
}

/// Every person, in the order they were added. Reads only.
pub fn list(root: &Path) -> Result<Vec<Row>, String> {
    let people = read_at(&crate::signin::place(root, NAME, false)).map_err(|why| unread(root, &why))?;
    let seen = read_seen(root);
    Ok(people.iter().map(|p| Row { name: p.who.name.clone(), created: p.created.clone(), last_seen: seen.get(&p.who.id).cloned() }).collect())
}

/// Remove a person: their sign-in, and with it every token and connection that is theirs, is refused
/// from the server's next request. Their tokens leave `tokens.json` too; their draft stays.
pub fn remove(root: &Path, name: &str) -> Result<Person, Fail> {
    let gone = change(root, |people| {
        let i = people.iter().position(|p| p.who.name == name.trim()).or_else(|| people.iter().position(|p| same_person(&p.who.name, name)));
        let i = i.ok_or_else(|| Fail::Refused(format!("nobody named {} is on the team. lorefile team list shows who is.", name.trim())))?;
        Ok(people.remove(i).who)
    })?;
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
        let people: Vec<Json> = st.people.iter().map(|p| if whole { json!({ "name": p.who.name, "created": p.created, "last_seen": seen.get(&p.who.id) }) } else { json!({ "name": p.who.name }) }).collect();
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
        for bad in ["", "{", "{\"version\": 2, \"people\": []}", &good.replace("\"Sam\"", "\"Claude\""), &good.replace("sha256:", "")] {
            std::fs::write(&file, bad).unwrap();
            assert!(team.by_cookie(&c2).is_none() && !team.has(&again.id) && team.json(true)["error"].is_string(), "{}", bad);
            assert!(matches!(add(&d, "Priya"), Err(Fail::Io(_))), "nothing writes over it");
        }
        std::fs::write(&file, &good).unwrap();
        assert_eq!(team.by_cookie(&c2), Some(again));
        let _ = std::fs::remove_dir_all(&d);
    }
}
