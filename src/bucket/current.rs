//! `current.json`, the one file that says what counts in a bucket: each branch's tip and its packs, the
//! suggestions' cards, the other files kept beside the history, and the activity log's pieces. Every other
//! file is named by what it holds and never changes. The bucket is outside: all of it is checked here
//! before a word of it is used, and a file's place in the folder comes from `place` alone.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The layout this Lorefile reads and writes.
const LAYOUT: u32 = 1;

/// Who may come in: the people, the named tokens, the apps that signed in (hashes), and what the last Sign
/// out changed the page's cookie to. Never the login token or the agent token (`auth.toml`).
pub(super) const ACCESS: [&str; 5] = ["team.json", "tokens.json", "oauth.json", "oauth.key", "sign-out"];

/// When each person and each AI app's token was last here, beside the file each is about. Two servers' notes
/// are lined up, and a save of them never stands in another one's way.
pub(super) const SEEN: [(&str, &str); 2] = [("team-seen.json", "team.json"), ("tokens-used.json", "tokens.json")];

fn is_seen(at: &str) -> Option<&'static str> {
    SEEN.iter().find(|(name, _)| *name == at).map(|(_, of)| *of)
}

/// What else of `.lorefile/` is the space's: the past changes a space loaded from one file came with (#99), and
/// two folders of small files, the suggestions' cards and the drafts somebody asked a review of (#108).
const EARLIER: &str = "earlier.jsonl";
const CARDS: [&str; 2] = ["proposals", "draft-reviews"];

/// The flags of "This answer is wrong" (0.4.22), a file each in `.lorefile/flags/`: kept in the bucket by a plain
/// name, `flag-<id>.json`, never as a third folder of `CARDS`. A Lorefile from before them reads a plain name it
/// doesn't know as a later one's (`place_ok`, `place`): it keeps it in the bucket and leaves it alone, where a
/// folder it doesn't know would stop it reading `current.json` at all.
const FLAG: &str = "flag-";

/// What AIs read (0.4.23), `.lorefile/usage.json`: kept by a plain name too, so a Lorefile from before it leaves it
/// alone. Two servers' copies are lined up before a save, as the files of `SEEN` are, but by adding
/// (`usage::add_up`): its numbers are counts, not times. Unlike them, a save of it does stand in another one's way
/// (`Mine::clashes`): the one that comes second lines the two up and saves again, so no count is lost.
pub(super) const USAGE: &str = "usage.json";

/// Another MCP's tool lists, as AIs saw them (0.4.37, `mcp_tools`), `.lorefile/tools.json`: kept by a plain name too, so
/// a Lorefile from before it leaves it alone. A save of it stands in another one's way, as any file of the space's own
/// does: the request that comes second is answered again on the other's lists, so none is lost.
pub(super) const TOOLS: &str = "tools.json";

/// The settled suggestions (0.4.24, `proposals::settled`): the index and each piece, kept by a plain name as a flag
/// is, so a Lorefile from before them keeps them in the bucket and leaves them alone. A piece never changes once it
/// is written, and a new server fetches one only when something asks for a card of it (`Home::bring_settled`): until
/// then it is in the bucket and not in the folder, and that is no deletion (`lazy`).
pub(super) const SETTLED: &str = "settled.jsonl";

/// The workspace's list of spaces (slice B, `specs/2026-12-18-workspace-in-a-bucket.md`): the first space's id, and each
/// other space's id with its folder in the bucket (`spaces/<number>`). Kept by a plain name in the first space's
/// `current.json`, beside the lists of who may come in, so a Lorefile from before workspaces keeps it in the bucket
/// and leaves it alone. In the folder it is `.lorefile/spaces.json`, where the lists are.
pub(super) const SPACES: &str = "spaces.json";

/// The team's log of changes to who may come in and to the workspace's spaces (`team::read_log`), beside `team.json`.
/// Saved with the lists, as the workspace's own files are, so it is the bucket's and not one server's; a save that
/// doesn't go in puts it back with the rest, so a line stays only for a change that was saved, once. Two servers'
/// saves of it clash, and the second request is answered again with the first one's lines in.
pub(super) const TEAM_LOG: &str = "team-log.jsonl";

/// The team's other tools (`team_tools::files`), `.lorefile/team-tools.json`: the entries, their locked keys and who may use
/// them. Kept by a plain name with the lists of who may come in, so a Lorefile from before it leaves it alone; a save of it
/// stands in another one's way, so the second request is answered again. The lock's own key (`lock.key`) is never kept here.
pub(super) const TEAM_TOOLS: &str = "team-tools.json";

/// The workspace's own files of any other kind: `.lorefile/workspace-<what>.json` in the workspace's folder, such as a
/// list of archived spaces or a publish across spaces that is under way. Saved once for the workspace, with the lists
/// of who may come in; a save of one stands in another server's way, so the second request is answered again.
pub(super) fn workspace_file(at: &str) -> bool {
    let what = at.strip_prefix("workspace-").and_then(|r| r.strip_suffix(".json"));
    what.is_some_and(|w| !w.is_empty() && w.len() <= 60 && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
}

/// Whether `at` is a file of the workspace, not of the first space itself: the lists of who may come in, when each
/// person and token was last here, the list of spaces, and the workspace's other files.
pub(super) fn of_workspace(at: &str) -> bool {
    ACCESS.contains(&at) || is_seen(at).is_some() || at == SPACES || at == TEAM_LOG || at == TEAM_TOOLS || workspace_file(at)
}
const PIECE: &str = "settled-";

/// The piece a plain name holds, `settled-20261217-101500-3fa9c2e01b7d.jsonl` → `20261217-101500-3fa9c2e01b7d`.
fn piece(at: &str) -> Option<&str> {
    at.strip_prefix(PIECE)?.strip_suffix(".jsonl").filter(|p| crate::proposals::settled::piece_ok(p))
}

/// The plain name a piece is kept by.
pub(super) fn piece_at(piece: &str) -> String {
    format!("{}{}.jsonl", PIECE, piece)
}

/// Whether `at` is fetched only when asked: a settled suggestions' piece.
pub(super) fn lazy(at: &str) -> bool {
    piece(at).is_some()
}

/// The flag's id a plain name holds, `flag-f-20261216-1.json` → `f-20261216-1`.
fn flag_id(at: &str) -> Option<&str> {
    at.strip_prefix(FLAG)?.strip_suffix(".json").filter(|id| crate::flags::plain_id(id))
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct Current {
    pub layout: u32,
    /// The space's own number, given with its first save: another space in the same place has another one.
    #[serde(default)]
    pub space: String,
    /// The branch a folder has checked out.
    pub main: String,
    pub branches: BTreeMap<String, Branch>,
    /// Each file kept beside the history, by its place (`proposals/p-1.json`, `private/pay.yaml`,
    /// `tokens.json`), with the bucket's file that holds it.
    pub files: BTreeMap<String, String>,
    /// The activity log, in pieces: one for each save.
    pub log: Vec<Piece>,
    pub saved: Saved,
    /// The last saves, each by a number nobody else has: how a server whose save was never answered
    /// learns whether it went in.
    pub saves: Vec<String>,
    /// Who was removed: a print of each person, token and connection that was on a list and was taken off.
    /// Each has a number of its own that is never given again, so whoever is here never goes on a list
    /// again; somebody added anew is somebody new.
    #[serde(default)]
    pub gone: Vec<String>,
}

/// Who may come in, as `current.json` says it: all that is read of one that can't be used otherwise.
pub(super) struct Who {
    pub space: String,
    pub files: BTreeMap<&'static str, String>,
    pub gone: Vec<String>,
}

impl Who {
    /// `None` when it doesn't say.
    pub fn read(bytes: &[u8]) -> Option<Who> {
        let c: Json = serde_json::from_slice(bytes).ok()?;
        let all = c["files"].as_object()?;
        let files = ACCESS.into_iter().chain(SEEN.map(|(at, _)| at)).chain([USAGE, TEAM_LOG]).filter_map(|at| all.get(at)?.as_str().filter(|f| file_ok(f)).map(|f| (at, f.to_string()))).collect();
        Some(Who { space: c["space"].as_str().unwrap_or_default().to_string(), files, gone: serde_json::from_value(c["gone"].clone()).unwrap_or_default() })
    }
}

/// The people, tokens or connections a file of `ACCESS` lists, each as `Current::gone` writes it.
fn listed(file: &mut Json) -> Option<&mut Vec<Json>> {
    let at = ["people", "tokens", "connections"].into_iter().find(|k| file[*k].is_array())?;
    file[at].as_array_mut()
}

fn number(entry: &Json) -> String {
    // a token's name can be given again; what it is made of can't (its first secret, when that was replaced)
    let own = entry.get("id").or(entry.get("first")).or(entry.get("hash")).and_then(Json::as_str).unwrap_or_default();
    print(own.as_bytes())[..16].to_string()
}

/// Who is on the list `was` and not on `now`; nobody when one of the two can't be read as a list.
pub(super) fn taken_off(was: &[u8], now: &[u8]) -> Vec<String> {
    let all = |b: &[u8]| serde_json::from_slice::<Json>(b).ok().and_then(|mut j| listed(&mut j).map(|l| l.iter().map(number).collect::<Vec<_>>()));
    let (Some(was), Some(now)) = (all(was), all(now)) else { return Vec::new() };
    was.into_iter().filter(|n| !now.contains(n)).collect()
}

/// The list without anybody in `gone`; as it is, byte for byte, when nobody is.
pub(super) fn without(file: Vec<u8>, gone: &[String]) -> Vec<u8> {
    let Ok(mut j) = serde_json::from_slice::<Json>(&file) else { return file };
    let Some(list) = listed(&mut j).filter(|l| l.iter().any(|e| gone.contains(&number(e)))) else { return file };
    list.retain(|e| !gone.contains(&number(e)));
    serde_json::to_vec_pretty(&j).map(|b| [b, b"\n".to_vec()].concat()).unwrap_or(file)
}

/// The list with nobody on it; `None` when it can't be read as one.
pub(super) fn emptied(file: &[u8]) -> Option<Vec<u8>> {
    let mut j = serde_json::from_slice::<Json>(file).ok()?;
    listed(&mut j)?.clear();
    serde_json::to_vec_pretty(&j).map(|b| [b, b"\n".to_vec()].concat()).ok()
}

/// Who is on the list `here`, not on `there` and not in `gone`, by name.
pub(super) fn only_here(here: &[u8], there: &[u8], gone: &[String]) -> Vec<String> {
    let all = |b: &[u8]| serde_json::from_slice::<Json>(b).ok().and_then(|mut j| listed(&mut j).cloned()).unwrap_or_default();
    let known: Vec<String> = all(there).iter().map(number).chain(gone.iter().cloned()).collect();
    // (a name has no control character in it; one that does could do no good in a message or a command)
    all(here).iter().filter(|e| !known.contains(&number(e))).map(|e| e["name"].as_str().unwrap_or("somebody").chars().filter(|c| !c.is_control()).collect()).collect()
}

/// The people on the list `now` who can sign in with something `was` doesn't have, by name.
pub(super) fn new_people(was: &[u8], now: &[u8]) -> Vec<String> {
    let all = |b: &[u8]| serde_json::from_slice::<Json>(b).ok().and_then(|j| j["people"].as_array().cloned()).unwrap_or_default();
    let was = all(was);
    let known = |p: &Json| was.iter().any(|w| w["id"] == p["id"] && w["hash"] == p["hash"]);
    all(now).iter().filter(|p| !known(p)).map(|p| p["name"].as_str().unwrap_or("somebody").escape_debug().to_string()).collect()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct Branch {
    pub tip: String,
    /// With `main`'s packs, everything the branch needs.
    pub packs: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct Piece {
    pub file: String,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct Saved {
    pub at: String,
    pub by: String,
}

impl Current {
    pub fn new(space: &str, main: &str) -> Current {
        Current { layout: LAYOUT, space: space.to_string(), main: main.to_string(), ..Default::default() }
    }

    pub fn read(bytes: &[u8]) -> Result<Current, String> {
        let layout = serde_json::from_slice::<Json>(bytes).map_err(|e| format!("its current.json can't be read ({})", e))?["layout"].as_u64().unwrap_or(0);
        if layout > LAYOUT as u64 {
            return Err("a newer Lorefile saved it: update this server".into());
        }
        let c: Current = serde_json::from_slice(bytes).map_err(|e| format!("its current.json can't be read ({})", e))?;
        let packs_ok = |b: &Branch| b.tip.len() == 40 && b.tip.bytes().all(|c| c.is_ascii_hexdigit()) && b.packs.iter().all(|p| file_ok(p));
        if let Some(n) = c.branches.keys().find(|n| n.len() > crate::history::packs::LONGEST) {
            return Err(format!("the branch {}… has a name of more than {} characters: give it a shorter one (git branch -m)", n.chars().take(60).flat_map(char::escape_debug).collect::<String>(), crate::history::packs::LONGEST));
        }
        let branch = c.branches.iter().find(|(n, b)| !crate::history::packs::branch_ok(n) || !packs_ok(b)).map(|(n, _)| format!("the branch {}", n));
        let file = || c.files.iter().find(|(at, f)| !place_ok(at) || !file_ok(f)).map(|(at, _)| at.clone()).or_else(|| c.log.iter().map(|p| &p.file).find(|f| !file_ok(f)).cloned());
        if let Some(what) = branch.or_else(file).or_else(|| (!c.branches.contains_key(&c.main)).then(|| format!("no branch {}", c.main))) {
            return Err(format!("its current.json names {}, which can't be one of Lorefile's", what.escape_debug()));
        }
        let one = |names: Vec<&String>| crate::history::taken_for_one(names.into_iter().map(String::as_str));
        match (one(c.branches.keys().collect()), one(c.files.keys().collect())) {
            (Some((a, b)), _) => Err(format!("the branches {} and {} are one to a Mac or a Windows computer. Rename one of them where they were made (git branch -m)", a, b)),
            (_, Some((a, b))) => Err(one_name(&a, &b)),
            _ => Ok(c),
        }
    }

    pub fn text(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    pub fn tip(&self, branch: &str) -> Option<&str> {
        self.branches.get(branch).map(|b| b.tip.as_str())
    }

    pub fn main_tip(&self) -> Option<&str> {
        self.tip(&self.main)
    }

    pub fn log_bytes(&self) -> u64 {
        self.log.iter().fold(0, |n, p| n.saturating_add(p.bytes))
    }
}

/// Why two names can't be in one space.
pub(super) fn one_name(a: &str, b: &str) -> String {
    format!("{} and {} are one file to a Mac or a Windows computer, so one would be written over the other. Rename one of them where they were made", a, b)
}

/// What one save changes in `current.json`.
#[derive(Default)]
pub(super) struct Mine {
    pub branches: BTreeMap<String, Option<Branch>>,
    pub files: BTreeMap<String, Option<String>>,
    pub piece: Option<Piece>,
    /// It puts many packs or pieces into one, so it counts on nothing else having moved.
    pub whole: bool,
    /// The piece is the whole log.
    pub whole_log: bool,
    /// Whom this save takes off a list.
    pub gone: Vec<String>,
    /// The save gate checked it against the definitions as they were.
    pub checked: bool,
    /// Its packs have all it needs, whatever `main`'s have.
    pub alone: bool,
}

/// The definitions a save is checked against: `main` and `private/`.
fn definitions(at: &str) -> bool {
    at.starts_with("private/")
}

impl Mine {
    /// Whether somebody changed something this save touches, or is checked against, between `was` (what it
    /// was made on) and `now`.
    pub fn clashes(&self, was: &Current, now: &Current) -> bool {
        let main = |c: &Current| c.branches.get(&c.main).cloned().unwrap_or_default();
        let defines = self.branches.contains_key(&was.main) || self.files.keys().any(|f| definitions(f));
        let private = |c: &Current| c.files.iter().filter(|(f, _)| definitions(f)).map(|(f, n)| (f.clone(), n.clone())).collect::<Vec<_>>();
        self.whole && was.branches != now.branches
            || self.whole_log && was.log != now.log
            || was.main != now.main
            || self.branches.keys().any(|b| was.branches.get(b) != now.branches.get(b))
            || self.files.keys().any(|f| is_seen(f).is_none() && was.files.get(f) != now.files.get(f))
            // whoever asked for this may have been removed on another server meanwhile: their right to it is
            // looked at again
            || self.checked && ACCESS.iter().any(|f| was.files.get(*f) != now.files.get(*f))
            // a branch's packs leave out what main's have: they must still have it
            || !self.alone && !self.branches.is_empty() && !main(now).packs.starts_with(&main(was).packs)
            || self.checked && defines && (main(was) != main(now) || private(was) != private(now))
    }

    /// `now` with this save on top.
    pub fn on(&self, now: &Current, saved: &Saved, id: Option<&str>) -> Current {
        let mut c = now.clone();
        fn set<T: Clone>(map: &mut BTreeMap<String, T>, mine: &BTreeMap<String, Option<T>>) {
            for (k, v) in mine {
                match v {
                    Some(v) => drop(map.insert(k.clone(), v.clone())),
                    None => drop(map.remove(k)),
                }
            }
        }
        set(&mut c.branches, &self.branches);
        set(&mut c.files, &self.files);
        if self.whole_log {
            c.log.clear();
        }
        c.log.extend(self.piece.clone());
        c.saved = saved.clone();
        c.saves.extend(id.map(str::to_string));
        let old = c.saves.len().saturating_sub(50);
        c.saves.drain(..old);
        c.gone.extend(self.gone.iter().filter(|g| !now.gone.contains(g)).cloned());
        let old = c.gone.len().saturating_sub(1000);
        c.gone.drain(..old);
        c
    }
}

/// What a file in the bucket is named by: 32 letters of what it holds.
pub(super) fn print(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(16).map(|b| format!("{:02x}", b)).collect()
}

/// The name in the bucket of a file kept beside the history: `proposals/p-1/<print>.json`, `state/<print>`.
/// A name under `state/` says nothing of what is private.
pub(super) fn file_for(at: &str, print: &str) -> String {
    match at.strip_prefix("proposals/").and_then(|f| f.strip_suffix(".json")) {
        Some(id) => format!("proposals/{}/{}.json", id, print),
        None => format!("state/{}", print),
    }
}

/// Whether a file of the bucket can be one of ours: folders, then its print, then maybe an ending.
pub(super) fn file_ok(name: &str) -> bool {
    let last = name.rsplit('/').next().unwrap_or("");
    let print = last.split('.').next().unwrap_or("");
    name.contains('/') && name.len() <= 400 && print.len() == 32 && print.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && matches!(&last[32..], "" | ".json" | ".pack" | ".jsonl") && !name.split('/').any(|p| p.is_empty() || p == "." || p == "..")
}

/// Whether what came for the bucket's file `name` is what its name says.
pub(super) fn is_whole(name: &str, bytes: &[u8]) -> bool {
    name.rsplit('/').next().is_some_and(|last| last.starts_with(&print(bytes)))
}

/// Whether `at` can be the place of a file kept beside the history. A plain name Lorefile doesn't know is a
/// later one's: left alone, and never written to the folder (`place`).
fn place_ok(at: &str) -> bool {
    let plain = |n: &str| !n.is_empty() && n.len() <= 120 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !n.starts_with(['.', '-']) && !n.contains("..");
    match at.split_once('/') {
        None => plain(at),
        Some((folder, f)) if CARDS.contains(&folder) => plain(f) && f.ends_with(".json"),
        Some(("private", _)) => at.len() <= 400 && !at.chars().any(char::is_control) && !crate::history::is_own_path(at),
        _ => false,
    }
}

/// Where the file kept at `at` is in the folder; `None` for one this Lorefile doesn't know. An error in
/// words when a link is on the way. The workspace's own files (`of_workspace`) are in `lists`, the folder that
/// holds the lists of who may come in: the space's own folder for a space alone, the workspace's for its first
/// space, and none at all for any other space of a workspace, which keeps none of them.
pub(super) fn place(dir: &Path, lists: Option<&Path>, at: &str) -> Result<Option<PathBuf>, String> {
    if !place_ok(at) {
        return Err(format!("`{}` is no place for a file of Lorefile's", at));
    }
    if of_workspace(at) {
        let Some(root) = lists else { return Ok(None) };
        let found = match at {
            _ if at == "sign-out" || at == SPACES || workspace_file(at) => crate::spaces::own_path(root, at),
            _ if ACCESS.contains(&at) || at == TEAM_TOOLS => crate::signin::place(root, at, true).to_write(),
            _ if at == TEAM_LOG => crate::signin::place(root, "team.json", true).to_write().map(|p| p.with_file_name(TEAM_LOG)),
            _ => crate::signin::place(root, is_seen(at).unwrap_or(at), true).to_write().map(|p| p.with_file_name(at)),
        };
        return found.map(Some).map_err(|e| e.to_string());
    }
    let found = match at {
        _ if at.split_once('/').is_some_and(|(folder, _)| CARDS.contains(&folder)) || at == EARLIER || at == USAGE || at == TOOLS => crate::spaces::own_path(dir, at),
        _ if flag_id(at).is_some() => crate::spaces::own_path(dir, &format!("{}/{}.json", crate::flags::FOLDER, flag_id(at).unwrap_or_default())),
        SETTLED => crate::spaces::own_path(dir, &format!("{}/{}", crate::proposals::settled::DIR, crate::proposals::settled::INDEX)),
        _ if piece(at).is_some() => crate::spaces::own_path(dir, &format!("{}/{}.jsonl", crate::proposals::settled::DIR, piece(at).unwrap_or_default())),
        _ if at.starts_with("private/") => crate::spaces::way_in(dir.to_path_buf(), at),
        _ => return Ok(None),
    };
    found.map(Some).map_err(|e| e.to_string())
}

/// What the folder has beside the history.
#[derive(Default)]
pub(super) struct Here {
    /// Every file that is kept, by its place.
    pub files: BTreeMap<String, PathBuf>,
    /// What can't be kept, under `private/` or of who may come in, with why.
    pub cant: Vec<(PathBuf, String)>,
}

pub(super) fn here(dir: &Path, lists: Option<&Path>) -> Result<Here, String> {
    let mut cant = Vec::new();
    let mut out = BTreeMap::new();
    let own = dir.join(".lorefile");
    let file = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    // the workspace's own files, where the lists are; a space of a workspace other than the first has none
    if let Some(root) = lists {
        let theirs = root.join(".lorefile");
        for name in ACCESS {
            let path = if name == "sign-out" { theirs.join(name) } else { crate::signin::now(root, name) };
            if path.is_symlink() {
                cant.push((path.clone(), format!("{} is a link, and only plain files are kept: put the file itself there", path.display())));
            }
            out.insert(name.to_string(), path);
        }
        out.extend(SEEN.iter().map(|(name, of)| (name.to_string(), crate::signin::now(root, of).with_file_name(name))));
        out.insert(SPACES.into(), theirs.join(SPACES));
        out.insert(TEAM_LOG.into(), crate::signin::now(root, "team.json").with_file_name(TEAM_LOG));
        out.insert(TEAM_TOOLS.into(), crate::signin::now(root, TEAM_TOOLS));
        let more = std::fs::read_dir(&theirs).into_iter().flatten().flatten();
        out.extend(more.filter_map(|e| e.file_name().to_str().filter(|n| workspace_file(n)).map(|n| (n.to_string(), e.path()))));
    }
    out.insert(EARLIER.into(), own.join(EARLIER));
    out.insert(USAGE.into(), own.join(USAGE));
    out.insert(TOOLS.into(), own.join(TOOLS));
    for folder in CARDS {
        crate::spaces::no_link(&own.join(folder)).map_err(|e| e.to_string())?;
        let entries = match std::fs::read_dir(own.join(folder)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            all => all.and_then(|all| all.collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("{} can't be read ({})", own.join(folder).display(), e))?,
        };
        out.extend(entries.into_iter().map(|e| (format!("{}/{}", folder, e.file_name().to_string_lossy()), e.path())));
    }
    let flags = own.join(crate::flags::FOLDER);
    crate::spaces::no_link(&flags).map_err(|e| e.to_string())?;
    match std::fs::read_dir(&flags) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        all => {
            let all = all.and_then(|all| all.collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("{} can't be read ({})", flags.display(), e))?;
            out.extend(all.into_iter().filter_map(|e| {
                let at = format!("{}{}", FLAG, e.file_name().to_str()?);
                flag_id(&at).is_some().then(|| (at, e.path()))
            }));
        }
    }
    // the settled suggestions (0.4.24): the index, and each piece this folder has
    let settled = own.join(crate::proposals::settled::DIR);
    crate::spaces::no_link(&settled).map_err(|e| e.to_string())?;
    match std::fs::read_dir(&settled) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        all => {
            let all = all.and_then(|all| all.collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("{} can't be read ({})", settled.display(), e))?;
            out.extend(all.into_iter().filter_map(|e| {
                let name = e.file_name().to_str()?.to_string();
                let at = match name.strip_suffix(".jsonl") {
                    _ if name == crate::proposals::settled::INDEX => SETTLED.to_string(),
                    Some(p) if crate::proposals::settled::piece_ok(p) => piece_at(p),
                    // a file on its way to its name, or one that isn't Lorefile's
                    _ => return None,
                };
                Some((at, e.path()))
            }));
        }
    }
    let private = dir.join("private");
    crate::spaces::no_link(&private).map_err(|e| e.to_string())?;
    // the rows in a data/ folder stay here, under private/ too
    let mine = |e: &walkdir::DirEntry| !(e.file_type().is_dir() && e.file_name() == "data" || crate::spaces::litter(e.file_name()) || e.file_name().to_string_lossy().starts_with(".lorefile-"));
    let missing = |e: &walkdir::Error| e.io_error().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    for e in walkdir::WalkDir::new(&private).into_iter().filter_entry(mine) {
        let e = match e {
            Ok(e) if e.file_type().is_dir() => continue,
            Ok(e) => e,
            // no private/, or a file that went away just now
            Err(e) if missing(&e) => continue,
            Err(e) => return Err(format!("{} can't be read ({})", e.path().unwrap_or(&private).display(), e.io_error().map(|e| e.to_string()).unwrap_or_default())),
        };
        let Ok(rel) = e.path().strip_prefix(dir) else { continue };
        // a name with a backslash in it would be a folder and a file on Windows
        let at = rel.to_str().filter(|r| cfg!(windows) || !r.contains('\\')).map(|r| r.replace('\\', "/"));
        let shown: String = rel.to_string_lossy().chars().take(120).flat_map(char::escape_debug).collect();
        let why = match &at {
            _ if !e.file_type().is_file() => format!("{} is a link, and only plain files are kept: put the file itself there", shown),
            Some(at) if place_ok(at) => {
                out.insert(at.clone(), e.into_path());
                continue;
            }
            _ => format!("{} has a name that can't be kept: rename it (at most 400 characters with its folders, no backslash or control character, and no part that a computer reads as .git or .lorefile)", shown),
        };
        cant.push((e.into_path(), why));
    }
    out.retain(|at, p| file(p) && place_ok(at));
    Ok(Here { files: out, cant })
}

/// The team's log changed here (a change made in a terminal) and in the bucket since `base`: the bucket's lines, then
/// each line only this folder has, in its order; the newest 2,000 kept, as `team::log` keeps them.
pub(super) fn log_line_up(base: &[u8], ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    let lines = |b: &[u8]| String::from_utf8_lossy(b).lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (base, ours, mut all) = (lines(base), lines(ours), lines(theirs));
    let more: Vec<String> = ours.into_iter().filter(|l| !base.contains(l) && !all.contains(l)).collect();
    all.extend(more);
    let keep = all.len().saturating_sub(2000);
    let text = all[keep..].join("\n");
    if text.is_empty() { Vec::new() } else { format!("{}\n", text).into_bytes() }
}

/// A file of `ACCESS` or `SEEN` changed here and in the bucket since `base`: both changes. An entry (by its `id` or
/// `name`) one side took out is out, whatever the other did to it, so nobody who was removed comes back;
/// of two new values the later one counts, as these files' only words that two servers change are times.
pub(super) fn line_up(base: &[u8], ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    let read = |b: &[u8]| serde_json::from_slice::<Json>(b).ok();
    let (Some(o), Some(t)) = (read(ours), read(theirs)) else { return theirs.to_vec() };
    let mut all = both(read(base).as_ref(), &o, &t);
    // two people can't have one name, so the one the bucket has stays
    if let Some(people) = all.get_mut("people").and_then(Json::as_array_mut) {
        let mut names: Vec<String> = Vec::new();
        people.retain(|p| {
            let name = p["name"].as_str().unwrap_or("").to_string();
            let new = !names.iter().any(|n| crate::team::same_person(n, &name));
            names.push(name);
            new
        });
    }
    serde_json::to_vec_pretty(&all).map(|b| [b, b"\n".to_vec()].concat()).unwrap_or_else(|_| theirs.to_vec())
}

fn both(base: Option<&Json>, ours: &Json, theirs: &Json) -> Json {
    if base == Some(ours) || ours == theirs {
        return theirs.clone();
    }
    if base == Some(theirs) {
        return ours.clone();
    }
    let named = |j: &Json| j.get("id").or(j.get("name")).or(j.get("hash")).and_then(Json::as_str).map(str::to_string);
    match (ours, theirs) {
        (Json::Object(o), Json::Object(t)) => {
            let was = |k: &str| base.and_then(|b| b.get(k));
            let keys = t.keys().chain(o.keys().filter(|k| !t.contains_key(*k)));
            Json::Object(keys.filter_map(|k| match (o.get(k), t.get(k)) {
                (Some(a), Some(b)) => Some((k.clone(), both(was(k), a, b))),
                (one, other) => one.or(other).filter(|_| was(k).is_none()).map(|v| (k.clone(), v.clone())),
            }).collect())
        }
        (Json::Array(o), Json::Array(t)) if o.iter().chain(t).all(|e| named(e).is_some()) => {
            let find = |l: &[Json], n: &Json| l.iter().find(|e| named(e) == named(n)).cloned();
            let was = |n: &Json| base.and_then(Json::as_array).and_then(|l| find(l, n));
            let mut out: Vec<Json> = t.iter().filter_map(|b| match find(o, b) {
                Some(a) => Some(both(was(b).as_ref(), &a, b)),
                None => was(b).is_none().then(|| b.clone()),
            }).collect();
            out.extend(o.iter().filter(|a| find(t, a).is_none() && was(a).is_none()).cloned());
            Json::Array(out)
        }
        (Json::String(o), Json::String(t)) if o > t => ours.clone(),
        (Json::Number(o), Json::Number(t)) if o.as_f64() > t.as_f64() => ours.clone(),
        _ => theirs.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_team_log_from_a_terminal_and_from_the_bucket_keeps_both_sides_lines() {
        let base = b"{\"said\":\"added Sam\"}\n";
        let ours = b"{\"said\":\"added Sam\"}\n{\"said\":\"removed Zoe\"}\n";
        let theirs = b"{\"said\":\"added Sam\"}\n{\"said\":\"added Priya\"}\n";
        assert_eq!(log_line_up(base, ours, theirs), b"{\"said\":\"added Sam\"}\n{\"said\":\"added Priya\"}\n{\"said\":\"removed Zoe\"}\n".to_vec());
        assert_eq!(log_line_up(base, base, theirs), theirs.to_vec(), "nothing new here: the bucket's");
        let long: String = (0..2100).map(|i| format!("{{\"n\":{}}}\n", i)).collect();
        let lined = log_line_up(b"", b"{\"n\":\"mine\"}\n", long.as_bytes());
        let lines: Vec<&str> = std::str::from_utf8(&lined).unwrap().lines().collect();
        assert_eq!((lines.len(), lines[0], *lines.last().unwrap()), (2000, "{\"n\":101}", "{\"n\":\"mine\"}"), "the newest 2,000");
        assert!(of_workspace(TEAM_LOG) && place_ok(TEAM_LOG));
    }

    #[test]
    fn a_current_json_from_outside_names_no_place_but_lorefiles_own() {
        let tip = "a".repeat(40);
        let pack = format!("main/{}.pack", "b".repeat(32));
        let good = json!({ "layout": 1, "main": "main", "branches": { "main": { "tip": tip, "packs": [pack] } }, "files": { "proposals/p-1.json": format!("proposals/p-1/{}.json", "c".repeat(32)), "private/pay/rates.yaml": format!("state/{}", "c".repeat(32)), "later.json": format!("state/{}", "c".repeat(32)) }, "log": [], "saved": { "at": "", "by": "" }, "saves": [] });
        Current::read(good.to_string().as_bytes()).unwrap();
        for at in ["../x.yaml", "private/../../x.yaml", "private/../types/x.yaml", "private/.git/config", "private/.GIT/hooks/x", "private\\..\\x", "private/a\\..\\..\\x", "/etc/passwd", "proposals/../auth.toml", "draft-reviews/../tokens.json", "proposals/a/b.json", "types/shift.yaml", ".git/config", "data/rows.csv", "private/", "private//x", ".lorefile/auth.toml"] {
            let mut bad = good.clone();
            bad["files"][at] = json!(format!("state/{}", "c".repeat(32)));
            assert!(Current::read(bad.to_string().as_bytes()).is_err(), "{}", at);
            assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), at).is_err(), "{}", at);
        }
        for branch in ["../hooks", "a..b", "x.lock", "@{", "a b"] {
            let mut bad = good.clone();
            bad["branches"][branch] = json!({ "tip": tip, "packs": [] });
            assert!(Current::read(bad.to_string().as_bytes()).is_err(), "{}", branch);
        }
        for file in ["main/x.pack".to_string(), format!("../{}", "c".repeat(32)), "c".repeat(32), format!("state/{}.sh", "c".repeat(32)), format!("state/{}", "C".repeat(32))] {
            let mut bad = good.clone();
            bad["branches"]["main"]["packs"] = json!([file]);
            assert!(Current::read(bad.to_string().as_bytes()).is_err(), "{}", file);
        }
        // two names for one file on a Mac
        for (at, other) in [("private/Pay/rates.yaml", "private/pay"), ("private/pay/Rates.yaml", "private/pay/rates.yaml"), ("proposals/P-1.json", "proposals/p-1.json"), ("private/pay/re\u{301}gion.yaml", "private/pay/r\u{e9}gion.yaml")] {
            let good = { let mut g = good.clone(); g["files"]["private/pay/r\u{e9}gion.yaml"] = json!(format!("state/{}", "c".repeat(32))); g };
            let mut bad = good.clone();
            bad["files"][at] = json!(format!("state/{}", "c".repeat(32)));
            let said = Current::read(bad.to_string().as_bytes()).unwrap_err();
            assert!(said.contains(other) && said.contains("are one file to a Mac"), "{}", said);
        }
        let mut newer = good.clone();
        newer["layout"] = json!(2);
        assert!(Current::read(newer.to_string().as_bytes()).unwrap_err().contains("newer Lorefile"));
        // a plain name this Lorefile doesn't know is kept in the bucket and never written here
        assert_eq!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), "later.json").unwrap(), None);
        assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), "auth.toml").unwrap().is_none() && place(Path::new("/nowhere"), Some(Path::new("/nowhere")), "bucket").unwrap().is_none());
    }

    /// A flag (0.4.22) is kept by a plain name: the arm of `place_ok` an older Lorefile (0.4.10 to 0.4.21, the same
    /// code) reads it by, so it keeps the flag in the bucket and leaves it alone (`place` is `None`, and a save
    /// takes out only a file whose place it knows). A third folder of cards would have stopped it reading
    /// `current.json` at all.
    #[test]
    fn a_flag_is_kept_by_a_plain_name_an_older_lorefile_leaves_alone() {
        let tip = "a".repeat(40);
        let good = json!({ "layout": 1, "main": "main", "branches": { "main": { "tip": tip, "packs": [] } }, "files": { "flag-f-20261216-1.json": format!("state/{}", "c".repeat(32)) }, "log": [], "saved": { "at": "", "by": "" }, "saves": [] });
        Current::read(good.to_string().as_bytes()).unwrap();
        // the arm that lets it through is the plain one, which an older Lorefile has too
        assert!(!"flag-f-20261216-1.json".contains('/') && place_ok("flag-f-20261216-1.json"));
        let here = place(Path::new("/nowhere"), Some(Path::new("/nowhere")), "flag-f-20261216-1.json").unwrap().unwrap();
        assert!(here.ends_with(".lorefile/flags/f-20261216-1.json"), "{}", here.display());
        // a plain name that is no flag's is a later one's, as before
        assert_eq!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), "flag-notes.json").unwrap(), None);
        // the folder an older Lorefile can't read stays refused here too
        let mut folder = good.clone();
        folder["files"] = json!({ "flags/f-20261216-1.json": format!("state/{}", "c".repeat(32)) });
        assert!(Current::read(folder.to_string().as_bytes()).is_err());
        assert_eq!(file_for("flag-f-20261216-1.json", &"c".repeat(32)), format!("state/{}", "c".repeat(32)));
    }

    /// What AIs read (0.4.23) is kept by a plain name, as a flag is: the arm of `place_ok` a Lorefile from before it reads
    /// it by, so that one keeps it in the bucket and leaves it alone. It is lined up with the files of who may come
    /// in, before a save, and a save of it waits for another server's (it is no file of `SEEN`).
    #[test]
    fn usage_is_kept_by_a_plain_name_an_older_lorefile_leaves_alone() {
        let tip = "a".repeat(40);
        let good = json!({ "layout": 1, "main": "main", "branches": { "main": { "tip": tip, "packs": [] } }, "files": { "usage.json": format!("state/{}", "c".repeat(32)) }, "log": [], "saved": { "at": "", "by": "" }, "saves": [] });
        Current::read(good.to_string().as_bytes()).unwrap();
        assert!(!USAGE.contains('/') && place_ok(USAGE));
        assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), USAGE).unwrap().unwrap().ends_with(".lorefile/usage.json"));
        assert!(Who::read(good.to_string().as_bytes()).unwrap().files.contains_key(USAGE), "lined up before a save");
        assert!(is_seen(USAGE).is_none(), "a save of it waits for another one's");
        let mine = Mine { files: BTreeMap::from([(USAGE.to_string(), Some(format!("state/{}", "d".repeat(32))))]), ..Default::default() };
        let was = Current::read(good.to_string().as_bytes()).unwrap();
        let mut now = was.clone();
        now.files.insert(USAGE.into(), format!("state/{}", "e".repeat(32)));
        assert!(mine.clashes(&was, &now));
    }

    /// Another MCP's tool lists (0.4.37) are kept by a plain name, which an older Lorefile keeps in the bucket and leaves
    /// alone; a save of them waits for another server's, so two AIs' lists are both kept.
    #[test]
    fn tool_lists_are_kept_by_a_plain_name_and_a_save_of_them_waits() {
        let tip = "a".repeat(40);
        let good = json!({ "layout": 1, "main": "main", "branches": { "main": { "tip": tip, "packs": [] } }, "files": { "tools.json": format!("state/{}", "c".repeat(32)) }, "log": [], "saved": { "at": "", "by": "" }, "saves": [] });
        Current::read(good.to_string().as_bytes()).unwrap();
        assert!(!TOOLS.contains('/') && place_ok(TOOLS) && !of_workspace(TOOLS));
        assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), TOOLS).unwrap().unwrap().ends_with(".lorefile/tools.json"));
        let mine = Mine { files: BTreeMap::from([(TOOLS.to_string(), Some(format!("state/{}", "d".repeat(32))))]), ..Default::default() };
        let was = Current::read(good.to_string().as_bytes()).unwrap();
        let mut now = was.clone();
        now.files.insert(TOOLS.into(), format!("state/{}", "e".repeat(32)));
        assert!(mine.clashes(&was, &now));
    }

    /// The settled suggestions (0.4.24) are kept by plain names, as a flag is: the index, and each piece, which an older
    /// Lorefile keeps in the bucket and leaves alone. Nothing else is read as a piece.
    #[test]
    fn settled_suggestions_are_kept_by_plain_names_an_older_lorefile_leaves_alone() {
        let tip = "a".repeat(40);
        let piece = "settled-20261217-101500-3fa9c2e01b7d.jsonl";
        let good = json!({ "layout": 1, "main": "main", "branches": { "main": { "tip": tip, "packs": [] } }, "files": { SETTLED: format!("state/{}", "c".repeat(32)), piece: format!("state/{}", "d".repeat(32)) }, "log": [], "saved": { "at": "", "by": "" }, "saves": [] });
        Current::read(good.to_string().as_bytes()).unwrap();
        for at in [SETTLED, piece] {
            assert!(!at.contains('/') && place_ok(at), "{}", at);
            assert_eq!(file_for(at, &"c".repeat(32)), format!("state/{}", "c".repeat(32)));
        }
        assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), SETTLED).unwrap().unwrap().ends_with(".lorefile/settled/index.jsonl"));
        assert!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), piece).unwrap().unwrap().ends_with(".lorefile/settled/20261217-101500-3fa9c2e01b7d.jsonl"));
        assert!(lazy(piece) && !lazy(SETTLED) && !lazy("proposals/p-1.json"));
        for other in ["settled-notes.jsonl", "settled-20261217-101500-3FA9C2E01B7D.jsonl", "settled-20261217-101500-3fa9c2e01b7.jsonl"] {
            assert_eq!(place(Path::new("/nowhere"), Some(Path::new("/nowhere")), other).unwrap(), None, "{}", other);
            assert!(!lazy(other));
        }
        let d = std::env::temp_dir().join(format!("lorefile-kept-settled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".lorefile/settled")).unwrap();
        for f in ["index.jsonl", "20261217-101500-3fa9c2e01b7d.jsonl", ".lorefile-0123456789abcdef.tmp", "notes.jsonl"] {
            std::fs::write(d.join(".lorefile/settled").join(f), "{}\n").unwrap();
        }
        let kept: Vec<String> = here(&d, Some(&d)).unwrap().files.into_keys().filter(|k| k.starts_with("settled")).collect();
        assert_eq!(kept, vec![piece.to_string(), SETTLED.to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every file of the space's own that git doesn't hold, and none of the server's.
    #[test]
    fn what_is_kept_beside_the_history() {
        let d = std::env::temp_dir().join(format!("lorefile-kept-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let kept = [".lorefile/team.json", ".lorefile/tokens.json", ".lorefile/oauth.json", ".lorefile/oauth.key", ".lorefile/sign-out", ".lorefile/earlier.jsonl", ".lorefile/draft-reviews/sam.json", ".lorefile/team-seen.json", ".lorefile/tokens-used.json", ".lorefile/usage.json", ".lorefile/tools.json", ".lorefile/proposals/p-1.json", ".lorefile/flags/f-20261216-1.json", "private/pay.yaml", "private/types/a b.yaml"];
        let not = [".lorefile/flags/notes.txt", ".lorefile/flags/x.json", ".lorefile/auth.toml", ".lorefile/events.jsonl", ".lorefile/bucket/known.json", ".lorefile/examples/x/ontology.yaml", "data/rows.csv", "private/data/rows.csv", "private/.DS_Store", "types/shift.yaml", "key.json"];
        for f in kept.iter().chain(&not) {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "{}").unwrap();
        }
        let found = here(&d, Some(&d)).unwrap();
        assert!(found.cant.is_empty());
        let found = found.files;
        let want: BTreeMap<String, PathBuf> = kept.iter().map(|f| (f.trim_start_matches(".lorefile/").replace("flags/", "flag-"), d.join(f))).collect();
        assert_eq!(found, want);
        for (at, p) in &found {
            assert_eq!(place(&d, Some(&d), at).unwrap().map(|x| crate::edit::canon(&x)), Some(crate::edit::canon(p)), "{} goes back where it was", at);
        }
        #[cfg(unix)]
        {
            std::fs::remove_dir_all(d.join("private")).unwrap();
            std::os::unix::fs::symlink(std::env::temp_dir(), d.join("private")).unwrap();
            assert!(here(&d, Some(&d)).is_err() && place(&d, Some(&d), "private/pay.yaml").is_err(), "through no link, either way");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_changes_to_who_may_come_in_both_count_and_nobody_removed_comes_back() {
        let of = |j: Json| j.to_string().into_bytes();
        let base = of(json!({ "version": 1, "tokens": [{ "name": "nightly", "hash": "h1" }, { "name": "old", "hash": "h2", "last": "2026-12-01" }] }));
        let ours = of(json!({ "version": 2, "tokens": [{ "name": "nightly", "hash": "h1" }, { "name": "old", "hash": "h2", "last": "2026-12-09" }, { "name": "sam", "hash": "h3" }] }));
        let theirs = of(json!({ "version": 1, "tokens": [{ "name": "nightly", "hash": "h1", "last": "2026-12-08" }, { "name": "priya", "hash": "h4" }] }));
        let all: Json = serde_json::from_slice(&line_up(&base, &ours, &theirs)).unwrap();
        assert_eq!(all, json!({ "version": 2, "tokens": [{ "name": "nightly", "hash": "h1", "last": "2026-12-08" }, { "name": "priya", "hash": "h4" }, { "name": "sam", "hash": "h3" }] }));
        assert_eq!(line_up(b"a", b"b", b"c"), b"c", "a file that is no JSON: the bucket's");
        // the same for people; a Sign out stays one, and one name stays one person's
        let base = of(json!({ "version": 1, "people": [{ "id": "1", "name": "Sam", "page": "p", "sign_out": "" }, { "id": "2", "name": "Priya", "page": "q" }] }));
        let ours = of(json!({ "version": 1, "people": [{ "id": "1", "name": "Sam", "sign_out": "x" }, { "id": "2", "name": "Priya", "page": "r" }, { "id": "3", "name": "Lee" }, { "id": "4", "name": "Kim" }] }));
        let theirs = of(json!({ "version": 1, "people": [{ "id": "1", "name": "Sam", "page": "p", "sign_out": "" }, { "id": "5", "name": "lee" }] }));
        let all: Json = serde_json::from_slice(&line_up(&base, &ours, &theirs)).unwrap();
        assert_eq!(all["people"], json!([{ "id": "1", "name": "Sam", "sign_out": "x" }, { "id": "5", "name": "lee" }, { "id": "4", "name": "Kim" }]));
        // last here: the later time of each
        let all: Json = serde_json::from_slice(&line_up(b"{}", &of(json!({ "1": "2026-12-10T10:00:00Z", "2": "2026-12-10T09:00:00Z" })), &of(json!({ "1": "2026-12-10T09:30:00Z", "3": "2026-12-10T11:00:00Z" })))).unwrap();
        assert_eq!(all, json!({ "1": "2026-12-10T10:00:00Z", "2": "2026-12-10T09:00:00Z", "3": "2026-12-10T11:00:00Z" }));
    }
}
