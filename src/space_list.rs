//! The workspace's list of spaces, `.lorefile/spaces.json`: one list, one meaning, on a plain folder and on a workspace
//! kept in a bucket alike. It says how each space stands (live, made on somebody's branch, archived), who set that and
//! when; on a bucket (slice B, `specs/2026-12-18-workspace-in-a-bucket.md`) it also names the first space, each space's
//! folder in the bucket and the folders never used again, and it is the bucket's word on which spaces there are.
//!
//! ```json
//! { "first": "acme",
//!   "spaces": { "acme": {}, "client-globex": { "folder": "spaces/5d2f0a1b2c3d4e5f", "name": "Client Globex" },
//!               "launch": { "folder": "spaces/…", "state": "branch", "by": "Sam" },
//!               "old-client": { "folder": "spaces/…", "state": "archived", "by": "Dana", "at": "2026-12-18T09:00:00Z" } },
//!   "retired": ["spaces/0011223344556677"] }
//! ```
//!
//! On a plain folder there is no `first`, no folder and nothing retired: a space the list doesn't name is live. Archive,
//! restore and delete for good (`crate::workspace`), the structure lane's merge, and the bucket's own bookkeeping all read
//! and write this one file. The access lane's first shape of it, `{"version": 1, "archived": [{id, at, by}]}`, is read
//! into it; the next change writes it as this. A key or a state this Lorefile doesn't know makes it unreadable, and
//! whatever asks is told why: who sees a space hangs on it, so nothing it says is passed over.

#![cfg_attr(not(feature = "serve"), allow(dead_code))] // the list itself is plain; reading a folder's is the server's

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(feature = "serve")]
use std::path::{Path, PathBuf};

/// The file, in `.lorefile/` (on a plain folder beside `team.json`, wherever that is kept).
#[cfg(feature = "serve")]
pub(crate) const FILE: &str = "spaces.json";
/// Held while a plain folder's list is changed.
#[cfg(feature = "serve")]
const LOCK: &str = "spaces.lock";
/// What a change outside a save says on a workspace kept in a bucket.
#[cfg(feature = "serve")]
const ONLY_IN_A_SAVE: &str = "the list of spaces of a workspace kept in a bucket changes only inside a request that saves: send the change to its server";

/// How a space stands on the list.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    #[default]
    Live,
    /// Made on somebody's branch, not published yet: its maker, the owner and reviewers see it.
    Branch,
    /// Hidden from everybody but the owner, and read-only; nothing of it is deleted.
    Archived,
}

impl State {
    pub(crate) fn is_live(&self) -> bool {
        *self == State::Live
    }
}

/// The list.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct List {
    /// The first space of a workspace kept in a bucket, which keeps its people, tokens and connections. None on a plain
    /// folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    #[serde(default)]
    pub spaces: BTreeMap<String, Entry>,
    /// The bucket's folders of spaces deleted for good: never used again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired: Vec<String>,
}

/// One space on the list.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    /// Where it is in the bucket: `spaces/<number>`. None for the first space, for a space the request that makes it
    /// lists before its folder is made, and on a plain folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The name it is shown by, when it isn't its id: a rename changes this, never the id or the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "State::is_live")]
    pub state: State,
    /// Whose branch it is on (`branch`), or who archived it (`archived`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When it was archived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Marked internal by the workspace's owner (customer keys, specs/2026-12-19-client-data-with-context.md, Part 4.1):
    /// no customer key is made for it, or for a space that builds on it, and one whose space comes to build on it is
    /// paused. It only makes things stricter: a Lorefile before it can't read the list, and refuses everybody but the
    /// owner every space until it is fixed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
}

/// The access lane's first shape of the file (Part 14): read into the list, never written again.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct First {
    version: u32,
    #[serde(default)]
    archived: Vec<FirstArchived>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FirstArchived {
    id: String,
    at: String,
    by: String,
}

/// Whether a space's id can be one in a bucket: as a folder of spaces names its spaces.
pub(crate) fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 60 && crate::spaces::slug(id) == id && id.starts_with(|c: char| c.is_ascii_alphabetic())
}

/// Whether an id can be a plain folder's space: a folder's name in it, no more.
fn plain_id_ok(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 255 && id != "." && id != ".." && !id.contains(['/', '\\']) && !id.chars().any(char::is_control)
}

/// Whether a folder of the bucket can be a space's: `spaces/` and 16 small hex digits.
pub(crate) fn folder_ok(f: &str) -> bool {
    f.strip_prefix("spaces/").is_some_and(|n| n.len() == 16 && n.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// Whether a name a space is shown by, or a person's name, can be one: a line of at most 60 characters.
fn words_ok(w: &str) -> bool {
    !w.trim().is_empty() && w.chars().count() <= 60 && !w.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// A person's name as the list keeps it: one line, at most 60 characters.
pub(crate) fn person(by: &str) -> Option<String> {
    let one = by.split_whitespace().collect::<Vec<_>>().join(" ");
    let one: String = one.chars().filter(|c| !matches!(c, '\u{2028}' | '\u{2029}')).take(60).collect();
    Some(one.trim().to_string()).filter(|o| !o.is_empty())
}

impl List {
    /// A bucket's list with its first space alone.
    pub(crate) fn of(first: &str) -> List {
        List { first: Some(first.to_string()), spaces: BTreeMap::from([(first.to_string(), Entry::default())]), retired: Vec::new() }
    }

    /// The first space's id; `""` on a plain folder.
    #[cfg_attr(not(feature = "bucket"), allow(dead_code))] // a workspace in a bucket
    pub(crate) fn first(&self) -> &str {
        self.first.as_deref().unwrap_or("")
    }

    /// The list from its file, either shape, once each id, folder, name and person can be one: it comes from outside.
    pub(crate) fn read(bytes: &[u8]) -> Result<List, String> {
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("its list of spaces can't be read ({})", e))?;
        let mut s = if raw.get("version").is_some() {
            let f: First = serde_json::from_value(raw).map_err(|e| format!("its list of spaces can't be read: a newer Lorefile may have written it ({})", e))?;
            if f.version != 1 {
                return Err(format!("its list of spaces is version {}, and this Lorefile reads the list as version 1 wrote it or as it writes it now", f.version));
            }
            let spaces = f.archived.into_iter().map(|a| (a.id, Entry { state: State::Archived, by: person(&a.by), at: Some(a.at).filter(|t| !t.is_empty()), ..Entry::default() })).collect();
            List { first: None, spaces, retired: Vec::new() }
        } else {
            serde_json::from_value::<List>(raw).map_err(|e| format!("its list of spaces can't be read: a newer Lorefile may have written it ({})", e))?
        };
        if let Some(first) = s.first.clone() {
            s.spaces.entry(first).or_default();
        }
        s.check()?;
        Ok(s)
    }

    fn check(&self) -> Result<(), String> {
        let bucket = self.first.is_some();
        let bad = self.spaces.keys().chain(&self.first).find(|id| if bucket { !id_ok(id) } else { !plain_id_ok(id) }).map(|id| format!("the id {}", id.escape_debug()));
        let folders: Vec<&String> = self.spaces.values().filter_map(|e| e.folder.as_ref()).chain(&self.retired).collect();
        let bad = bad.or_else(|| folders.iter().find(|f| !folder_ok(f)).map(|f| format!("the folder {}", f.escape_debug())));
        let wrong = |e: &Entry| {
            e.name.as_ref().is_some_and(|n| !words_ok(n))
                || e.by.as_ref().is_some_and(|b| !words_ok(b))
                || e.at.as_ref().is_some_and(|t| t.chars().count() > 40 || !words_ok(t))
                || (e.state == State::Branch && e.by.is_none())
                || (e.state == State::Live && (e.by.is_some() || e.at.is_some()))
                || (e.state == State::Branch && e.at.is_some())
        };
        let bad = bad.or_else(|| self.spaces.iter().find(|(_, e)| wrong(e)).map(|(id, _)| format!("{} with a name, a state or a person it can't have", id)));
        let first_moved = self.first.as_ref().is_some_and(|f| self.spaces.get(f).is_some_and(|e| e.folder.is_some()));
        let twice = {
            let mut f = folders.clone();
            f.sort();
            f.windows(2).any(|w| w[0] == w[1])
        };
        match bad {
            Some(what) => Err(format!("its list of spaces names {}, which can't be one of Lorefile's", what)),
            None if first_moved => Err("its list of spaces gives the first space a folder, and the first space is at the address's own".into()),
            None if twice => Err("its list of spaces names one folder twice".into()),
            None if !bucket && (!folders.is_empty()) => Err("its list of spaces names folders of a bucket and no first space".into()),
            None => Ok(()),
        }
    }

    /// The spaces in folders of their own in the bucket, by id.
    #[cfg_attr(not(feature = "bucket"), allow(dead_code))] // a workspace in a bucket
    pub(crate) fn others(&self) -> BTreeMap<&String, &String> {
        self.spaces.iter().filter_map(|(id, e)| Some((id, e.folder.as_ref()?))).collect()
    }

    /// The spaces marked internal, by id (Part 4.1).
    pub(crate) fn internal(&self) -> impl Iterator<Item = &String> {
        self.spaces.iter().filter(|(_, e)| e.internal).map(|(id, _)| id)
    }

    /// The archived spaces, by id.
    pub(crate) fn archived(&self) -> impl Iterator<Item = (&String, &Entry)> {
        self.spaces.iter().filter(|(_, e)| e.state == State::Archived)
    }

    /// The file's text: an entry with nothing to say left out (a plain folder's live space), and what goes out passes
    /// what comes in.
    pub(crate) fn text(&self) -> Result<Vec<u8>, String> {
        let mut out = self.clone();
        out.spaces.retain(|id, e| *e != Entry::default() || Some(id) == self.first.as_ref());
        let text = serde_json::to_vec_pretty(&out).map_err(|e| e.to_string())?;
        List::read(&text)?;
        Ok([text, b"\n".to_vec()].concat())
    }
}

/// Where the list of the workspace at `root` is: on a bucket's working copy (`Some(first)`) in its own `.lorefile/`,
/// which its server saves with the first space; on a plain folder beside `team.json`.
#[cfg(feature = "serve")]
fn place(root: &Path) -> (PathBuf, Option<String>) {
    match crate::bucket::workspace_first(root) {
        Some(first) => (root.join(".lorefile").join(FILE), Some(first)),
        None => (crate::team::file_of(root).with_file_name(FILE), None),
    }
}

/// Whether `root` is the working copy of a workspace kept in a bucket, whose list is the bucket's word on its spaces.
#[cfg(feature = "serve")]
pub(crate) fn in_bucket(root: &Path) -> bool {
    crate::bucket::workspace_first(root).is_some()
}

/// What a file was when it was last read: read again only when it changed (`Seen::same`).
#[cfg(feature = "serve")]
#[derive(Clone, PartialEq)]
struct Seen {
    len: u64,
    modified: Option<std::time::SystemTime>,
    /// A file written whole and renamed into place (as every writer of these does) is a new file each time.
    file: u64,
}

#[cfg(feature = "serve")]
impl Seen {
    fn of(m: &std::fs::Metadata) -> Seen {
        #[cfg(unix)]
        let file = std::os::unix::fs::MetadataExt::ino(m);
        #[cfg(not(unix))]
        let file = 0;
        Seen { len: m.len(), modified: m.modified().ok(), file }
    }

    /// The same file as `other`, unchanged, and not changed so lately that a second change could look the same.
    fn same(&self, other: &Seen) -> bool {
        let settled = self.modified.and_then(|t| t.elapsed().ok()).is_some_and(|d| d > std::time::Duration::from_secs(1));
        self == other && settled
    }
}

/// Each list as last read, by its file (the release's review, S5: every page request asks for it, twice on a bucket).
#[cfg(feature = "serve")]
static LISTS: std::sync::Mutex<BTreeMap<PathBuf, (Seen, List)>> = std::sync::Mutex::new(BTreeMap::new());

/// The list of the workspace at `root`; with no file, none archived (and on a bucket the first space alone). `Err` with
/// why, the file named, when it can't be read: never taken as "nothing archived". The file is read again only when it
/// changed.
#[cfg(feature = "serve")]
pub(crate) fn read(root: &Path) -> Result<List, String> {
    let (path, first) = place(root);
    let seen = match std::fs::metadata(&path) {
        Ok(m) => Seen::of(&m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(first.map(|f| List::of(&f)).unwrap_or_default()),
        Err(e) => return Err(format!("{} could not be read: {}", path.display(), e)),
    };
    let kept = LISTS.lock().unwrap_or_else(|e| e.into_inner()).get(&path).filter(|(s, _)| s.same(&seen)).map(|(_, l)| l.clone());
    let list = match kept {
        Some(l) => l,
        None => {
            let read = match crate::spaces::read_plain(&path) {
                Ok(t) => List::read(t.as_bytes()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(first.map(|f| List::of(&f)).unwrap_or_default()),
                Err(e) => Err(e.to_string()),
            };
            let list = read.map_err(|e| format!("{} could not be read: {}", path.display(), e))?;
            LISTS.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone(), (seen, list.clone()));
            list
        }
    };
    match (first, &list.first) {
        (Some(f), Some(g)) if f != *g => Err(format!("{} names {} as the first space, and this folder has {} there", path.display(), g, f)),
        (Some(_), None) => Err(format!("{} could not be read: it names no first space, as a workspace kept in a bucket's list does", path.display())),
        _ => Ok(list),
    }
}

/// Change the list of the workspace at `root` with `f`, and write it if `f` says yes: on a plain folder under its own
/// lock; on a bucket's working copy only inside a request that saves, whose save takes it into the bucket with one swap
/// of the first space's `current.json` (and a clash with another server answers the request again). What `f` said.
#[cfg(feature = "serve")]
pub(crate) fn change<T>(root: &Path, f: impl FnOnce(&mut List) -> Result<T, String>) -> Result<T, String> {
    let (path, first) = place(root);
    let _lock = match first {
        Some(_) if !crate::bucket::writing() => return Err(ONLY_IN_A_SAVE.into()),
        Some(_) => None,
        None => Some(crate::bucket::list_lock(root, LOCK)?),
    };
    let mut list = read(root)?;
    let before = list.clone();
    let out = f(&mut list)?;
    if list != before {
        write(root, &path, first.is_some(), &list.text()?)?;
    }
    Ok(out)
}

#[cfg(feature = "serve")]
fn write(root: &Path, path: &Path, bucket: bool, bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    // a working copy's own file, every folder on the way a plain one
    let at = if bucket { crate::spaces::own_path(root, FILE).map_err(|e| format!("could not save {}: {}", path.display(), e))? } else { path.to_path_buf() };
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not save {}: {}", at.display(), e))?;
    }
    crate::oauth::write_private(&at, text).map_err(|e| format!("could not save {}: {}", at.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value as Json};

    #[test]
    fn a_list_of_spaces_from_outside_names_only_spaces_and_folders_of_lorefiles() {
        let good = json!({ "first": "acme", "spaces": { "acme": { "name": "Acme Co" }, "client-globex": { "folder": "spaces/5d2f0a1b2c3d4e5f", "name": "Client Globex" }, "acme-dev": { "folder": "spaces/a8137c0011223344", "state": "archived", "by": "Dana", "at": "2026-12-18T09:00:00Z" }, "launch": { "folder": "spaces/0123456789abcdef", "state": "branch", "by": "Sam" } }, "retired": ["spaces/ffeeddccbbaa9988"] });
        let read = List::read(good.to_string().as_bytes()).unwrap();
        assert_eq!(read.others().len(), 3);
        assert_eq!(serde_json::to_value(&read).unwrap(), good, "written back as it was read");
        let entry = |k: &str, v: Json| {
            let mut bad = good.clone();
            bad["spaces"][k] = v;
            bad
        };
        let folder = |f: &str| json!({ "folder": f });
        let bads = [
            entry("../x", folder("spaces/1111111111111111")),
            entry("Globex", folder("spaces/1111111111111111")),
            entry("x", folder("spaces/../../etc")),
            entry("x", folder("spaces/5D2F0A1B2C3D4E5F")),
            entry("x", folder("main/5d2f0a1b2c3d4e5f")),
            entry("x", folder("spaces/5d2f")),
            entry("acme", folder("spaces/0011223344556677")),
            entry("y", folder("spaces/a8137c0011223344")),
            entry("y", folder("spaces/ffeeddccbbaa9988")),
            entry("y", json!({ "folder": "spaces/1111111111111111", "state": "deleted" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "state": "branch" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "by": "Sam" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "at": "2026-12-18T09:00:00Z" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "state": "branch", "by": "Sam", "at": "2026-12-18T09:00:00Z" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "name": "a\nb" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "areas": {} })),
        ];
        for bad in bads {
            assert!(List::read(bad.to_string().as_bytes()).is_err(), "{}", bad);
        }
        let mut later = good.clone();
        later["deleting"] = json!(["x"]);
        assert!(List::read(later.to_string().as_bytes()).unwrap_err().contains("newer Lorefile"));
        assert!(List::read(br#"{ "first": "../x", "spaces": {} }"#).is_err());
        // a plain folder's: no first space, no folders
        assert!(List::read(br#"{ "spaces": { "Client Old": { "state": "archived" } } }"#).is_ok(), "a plain folder's space is its folder's name");
        assert!(List::read(br#"{ "spaces": { "x": { "folder": "spaces/1111111111111111" } } }"#).is_err());
        assert!(List::read(br#"{ "spaces": { "../x": { "state": "archived" } } }"#).is_err());
    }

    #[test]
    fn the_access_lanes_first_list_is_read_into_this_one() {
        let first = br#"{ "version": 1, "archived": [{ "id": "client-old", "at": "2026-12-17T10:00:00Z", "by": "Dana" }] }"#;
        let l = List::read(first).unwrap();
        assert_eq!(l.first, None);
        assert_eq!(l.spaces["client-old"], Entry { state: State::Archived, by: Some("Dana".into()), at: Some("2026-12-17T10:00:00Z".into()), ..Entry::default() });
        let back: Json = serde_json::from_slice(&l.text().unwrap()).unwrap();
        assert_eq!(back, json!({ "spaces": { "client-old": { "state": "archived", "by": "Dana", "at": "2026-12-17T10:00:00Z" } } }), "written as this list");
        // a key or a version it doesn't know: unreadable, said so
        assert!(List::read(br#"{ "version": 1, "archived": [], "deleted": [] }"#).unwrap_err().contains("newer Lorefile"));
        assert!(List::read(br#"{ "version": 2, "archived": [] }"#).unwrap_err().contains("version 2"));
    }

    #[test]
    fn a_plain_folders_list_keeps_only_what_it_has_to_say() {
        let mut l = List::default();
        l.spaces.insert("client-old".into(), Entry { state: State::Archived, by: Some("Dana".into()), ..Entry::default() });
        l.spaces.insert("acme-dev".into(), Entry::default());
        let text: Json = serde_json::from_slice(&l.text().unwrap()).unwrap();
        assert_eq!(text, json!({ "spaces": { "client-old": { "state": "archived", "by": "Dana" } } }));
        // a bucket's first space stays listed with nothing to say
        let b = List::of("acme");
        assert_eq!(serde_json::from_slice::<Json>(&b.text().unwrap()).unwrap(), json!({ "first": "acme", "spaces": { "acme": {} } }));
        assert_eq!(person("  Dana \n Smith "), Some("Dana Smith".into()));
        assert_eq!(person(&"x".repeat(80)).map(|p| p.len()), Some(60));
        assert_eq!(person(" \n "), None);
    }
}
