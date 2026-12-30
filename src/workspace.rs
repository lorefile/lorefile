//! A workspace (specs/2026-12-18-access-per-space-in-workspace.md, Part 1 and 11): the folder a server starts
//! on is one company's workspace, and its spaces are its sub-folders, which share one login, one team, one set
//! of tokens and connections. A folder that is one space is a workspace of one space, and can't hold a second.
//! `make` moves it, once, into a workspace folder of its own as that folder's first space, with every sign-in
//! file it holds: done by hand, the login, the team, the tokens and the connections would stay behind, as they
//! belong to the served folder.
//!
//! It copies and checks, and deletes nothing: the old folder stays as it was. The space keeps its id, so
//! `/s/<id>/…`, every token's list of spaces and every connection still match.

use std::path::{Path, PathBuf};

/// The sign-in files `signin` keeps: read and written through it, never by path.
const SIGN_IN: [&str; 5] = ["auth.toml", "tokens.json", "team.json", "oauth.json", "oauth.key"];
/// What goes beside them: when each person and token was last here, the team's log, and the page's Sign out.
const BESIDE: [(&str, &str); 3] = [("team.json", "team-seen.json"), ("team.json", "team-log.jsonl"), ("tokens.json", "tokens-used.json")];

/// What `make` did.
#[derive(Debug, Clone)]
pub struct Made {
    /// The space's id, the same as before.
    pub id: String,
    /// How many files were copied.
    pub copied: usize,
}

/// Move the one space in `from` into the new workspace folder `to`, as `to/<id>/`, with the sign-in files in
/// `to/.lorefile/`. `to` must not be there yet, or be empty. Nothing in `from` is changed.
pub fn make(to: &Path, from: &Path) -> Result<Made, String> {
    if !crate::spaces::has_manifest(from) {
        return Err(format!("{} is not one space (it has no ontology.yaml). A folder of spaces is a workspace already: serve it as it is.", from.display()));
    }
    if std::fs::symlink_metadata(from.join(".git")).is_ok_and(|m| m.is_file()) {
        return Err(format!("{} is a git worktree or a submodule (its .git is a file): copied, its history would be shared with the original. Make the workspace with git, or from a clone of its own.", from.display()));
    }
    if to.exists() && std::fs::read_dir(to).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(format!("{} is there already and not empty: name a new folder for the workspace.", to.display()));
    }
    let real_from = from.canonicalize().map_err(|e| format!("{}: {}", from.display(), e))?;
    let name = real_from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // the id a server on the one folder gives its space (`Registry::scan_user_spaces`)
    let id = match crate::spaces::slug(&name) {
        s if s.is_empty() => "ontology".to_string(),
        s => s,
    };
    std::fs::create_dir_all(to).map_err(|e| format!("could not make {}: {}", to.display(), e))?;
    if to.canonicalize().is_ok_and(|t| t.starts_with(&real_from)) {
        return Err(format!("{} is inside {}: put the workspace beside it.", to.display(), from.display()));
    }
    let space = to.join(&id);
    let mut copied = 0;
    copy(&real_from, &space, &mut copied, true)?;
    // the sign-in files, read where `signin` keeps them for the old folder, written where it keeps them for the new
    for name in SIGN_IN {
        let at = crate::signin::place(from, name, false);
        let text = match at.read() {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("could not read {}: {}", at.path.display(), e)),
        };
        let place = crate::signin::place(to, name, true);
        let path = place.to_write().map_err(|e| format!("could not save {}: {}", place.path.display(), e))?;
        crate::oauth::write_private(&path, &text).map_err(|e| format!("could not save {}: {}", path.display(), e))?;
        copied += 1;
    }
    for (by, name) in BESIDE {
        let old = crate::signin::now(from, by).with_file_name(name);
        if let Ok(text) = crate::spaces::read_plain(&old) {
            let new = crate::signin::now(to, by).with_file_name(name);
            crate::oauth::write_private(&new, &text).map_err(|e| format!("could not save {}: {}", new.display(), e))?;
            copied += 1;
        }
    }
    // the page's Sign out, so every browser that is signed in stays so
    if let Ok(text) = crate::spaces::read_plain(&from.join(".lorefile").join("sign-out")) {
        let new = to.join(".lorefile").join("sign-out");
        crate::oauth::write_private(&new, &text).map_err(|e| format!("could not save {}: {}", new.display(), e))?;
    }
    check(to, from, &id)?;
    Ok(Made { id, copied })
}

/// Copy `src` into `dst`, files and folders, never through a link. At the space's top, its `.lorefile/` loses
/// the sign-in files and what goes beside them: they belong to the workspace now, and a stray copy of a token
/// file would be a second one nobody revokes.
fn copy(src: &Path, dst: &Path, n: &mut usize, top: bool) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("could not make {}: {}", dst.display(), e))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("could not read {}: {}", src.display(), e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (from, to) = (entry.path(), dst.join(entry.file_name()));
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!("{} is a link: Lorefile copies no link. Put what it points at in its place, or take it out, then try again.", from.display()));
        }
        if kind.is_dir() {
            let lorefile = top && entry.file_name() == ".lorefile";
            copy_inner(&from, &to, n, lorefile)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| format!("could not copy {}: {}", from.display(), e))?;
            *n += 1;
        }
    }
    Ok(())
}

fn copy_inner(from: &Path, to: &Path, n: &mut usize, lorefile: bool) -> Result<(), String> {
    if !lorefile {
        return copy(from, to, n, false);
    }
    std::fs::create_dir_all(to).map_err(|e| format!("could not make {}: {}", to.display(), e))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("could not read {}: {}", from.display(), e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        let sign_in = SIGN_IN.contains(&name.as_str()) || BESIDE.iter().any(|(_, b)| *b == name) || name == "sign-out" || name.ends_with(".lock");
        if sign_in {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!("{} is a link: Lorefile copies no link.", entry.path().display()));
        }
        let target: PathBuf = to.join(entry.file_name());
        if kind.is_dir() {
            copy(&entry.path(), &target, n, false)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| format!("could not copy {}: {}", entry.path().display(), e))?;
            *n += 1;
        }
    }
    Ok(())
}

/// The new workspace holds the space by the same id, and the same people and tokens as the old folder.
fn check(to: &Path, from: &Path, id: &str) -> Result<(), String> {
    let reg = crate::spaces::Registry::discover(to, false, false).map_err(|e| format!("{:#}", e))?;
    if reg.single || reg.info(id).is_none() {
        return Err(format!("{} doesn't show the space {} as its own: nothing in {} was changed; delete {} and try again.", to.display(), id, from.display(), to.display()));
    }
    crate::load_ontology(&to.join(id)).map_err(|e| format!("the copy of {} doesn't load ({:#}); nothing in {} was changed", id, e, from.display()))?;
    let (a, b) = (crate::team::list(from).map(|l| l.len()), crate::team::list(to).map(|l| l.len()));
    if a.is_ok() && a != b {
        return Err(format!("the team in {} doesn't read as the one in {}: nothing in {} was changed; delete {} and try again.", to.display(), from.display(), from.display(), to.display()));
    }
    let (a, b) = (crate::tokens::list(from).map(|l| l.len()), crate::tokens::list(to).map(|l| l.len()));
    if a.is_ok() && a != b {
        return Err(format!("the named tokens in {} don't read as the ones in {}: nothing in {} was changed; delete {} and try again.", to.display(), from.display(), from.display(), to.display()));
    }
    Ok(())
}

// ---- Part 14: a space's name, and which spaces are archived ----------------------------------------------
//
// The name is the manifest's `name:`; which spaces are archived is the workspace's list of spaces
// (`crate::space_list`, `.lorefile/spaces.json`), beside the sign-in files, never in a space's YAML: one list, on a
// plain folder and on a workspace kept in a bucket alike. `space_name`, `is_archived` and `archived` are the ones to
// call.

use crate::space_list::State;
use serde::{Deserialize, Serialize};

/// One archived space: its id, when and by whom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archived {
    pub id: String,
    pub at: String,
    pub by: String,
}

/// The archived spaces of the workspace at `root`, oldest first. `Err` with why when its list of spaces can't be read:
/// whoever asks is told so, and nothing is taken as archived or not.
pub fn archived(root: &Path) -> Result<Vec<Archived>, String> {
    let list = crate::space_list::read(root)?;
    let mut out: Vec<Archived> = list.archived().map(|(id, e)| Archived { id: id.clone(), at: e.at.clone().unwrap_or_default(), by: e.by.clone().unwrap_or_default() }).collect();
    out.sort_by(|a, b| (&a.at, &a.id).cmp(&(&b.at, &b.id)));
    Ok(out)
}

/// Whether the space `id` is archived; a list that can't be read says yes (fail closed).
pub fn is_archived(root: &Path, id: &str) -> bool {
    archived(root).map(|l| l.iter().any(|a| a.id == id)).unwrap_or(true)
}

/// A space's name: its manifest's `name:`, else its folder's (its id in a workspace). The one rule every list
/// shows a space by (`crate::spaces::manifest_name`).
pub fn space_name(dir: &Path) -> String {
    crate::spaces::manifest_name(dir).unwrap_or_else(|| crate::events::folder_name(dir))
}

fn manifest_path(dir: &Path) -> PathBuf {
    if dir.join("ontology.yaml").exists() { dir.join("ontology.yaml") } else { dir.join("ontology.yml") }
}

fn manifest(dir: &Path) -> Result<serde_yaml::Value, String> {
    let text = crate::spaces::read_plain(&manifest_path(dir)).map_err(|e| e.to_string())?;
    serde_yaml::from_str(&text).map_err(|e| e.to_string())
}

/// The spaces a manifest's `uses:` names (`{ space: … }`).
fn uses_spaces(dir: &Path) -> Vec<String> {
    let Ok(y) = manifest(dir) else { return Vec::new() };
    y.get("uses").and_then(|u| u.as_sequence()).into_iter().flatten().filter_map(|u| u.get("space").and_then(|s| s.as_str()).map(|s| s.trim().to_string())).collect()
}

/// The workspace's own spaces, by id, with their folders; `one`: a folder that is one space too.
fn spaces_of(root: &Path, one: bool) -> Result<Vec<(String, PathBuf)>, String> {
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    if reg.single && !one {
        return Err(format!("{} is one space, not a workspace: make it one first (lorefile workspace make)", root.display()));
    }
    Ok(reg.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect())
}

/// The spaces that build on `id`, archived ones left out: their saved files name it, by its folder or its `name:`, in
/// `uses: [{ space: … }]` or in a reference (`defined("…")`, `accepted("…")`), whose guardrail reads it.
pub fn built_on(root: &Path, id: &str) -> Vec<String> {
    let Ok(all) = spaces_of(root, false) else { return Vec::new() };
    let Some((_, dir)) = all.iter().find(|(k, _)| k == id) else { return Vec::new() };
    let name = space_name(dir);
    let gone = archived(root).unwrap_or_default();
    all.iter().filter(|(k, _)| k != id && !gone.iter().any(|a| &a.id == k)).filter(|(_, d)| names_saved(d).iter().any(|u| u.eq_ignore_ascii_case(id) || u.eq_ignore_ascii_case(&name))).map(|(k, _)| k.clone()).collect()
}

/// The spaces a space's saved files name beside it, in `uses:` and in references (`rules::saved_names`, kept).
fn names_saved(dir: &Path) -> Vec<String> {
    crate::rules::saved_names(dir).spaces()
}

/// What builds on each space of the workspace at `root` (`built_on` for every one), worked out in one pass: each
/// space's manifest read once, so a list of all of them grows with the number of spaces, not with its square.
/// Archived spaces build on nothing; each id in the order of the folder.
pub fn built_on_all(root: &Path) -> std::collections::HashMap<String, Vec<String>> {
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    let Ok(all) = spaces_of(root, false) else { return out };
    let gone = archived(root).unwrap_or_default();
    let read: Vec<(String, String, Vec<String>)> = all.iter().map(|(k, d)| (k.clone(), space_name(d), names_saved(d))).collect();
    // a `uses:` entry or a reference names a space by its folder or by its `name:`, in any case
    let mut named: std::collections::HashMap<String, Vec<&str>> = std::collections::HashMap::new();
    for (k, name, _) in &read {
        out.entry(k.clone()).or_default();
        named.entry(k.to_ascii_lowercase()).or_default().push(k);
        if !name.eq_ignore_ascii_case(k) {
            named.entry(name.to_ascii_lowercase()).or_default().push(k);
        }
    }
    for (k, _, uses) in read.iter().filter(|(k, _, _)| !gone.iter().any(|a| &a.id == k)) {
        for u in uses {
            for t in named.get(&u.to_ascii_lowercase()).into_iter().flatten().filter(|t| **t != k.as_str()) {
                let on = out.entry(t.to_string()).or_default();
                if !on.contains(k) {
                    on.push(k.clone());
                }
            }
        }
    }
    out
}

/// Archive the space `id`, by `by`: hidden from everybody but the workspace's owner, read-only, nothing deleted.
/// Refused for a space another space builds on (naming them), one that is archived already, or one the folder
/// doesn't hold. A line in the team's log; `team.json` is written again, as version 2, so a Lorefile before this
/// release signs nobody in but the owner. What happened, in words.
pub fn archive(root: &Path, id: &str, by: &str) -> Result<String, String> {
    let all = spaces_of(root, false)?;
    let id = all.iter().find(|(k, _)| k == id.trim()).map(|(k, _)| k.clone()).ok_or_else(|| format!("no space named '{}'", id.trim()))?;
    let on = built_on(root, &id);
    if !on.is_empty() {
        return Err(format!("{} can't be archived: {} build{} on it. Archive {} first, or take `uses:` and references to {} out of {}.", id, words(&on), if on.len() == 1 { "s" } else { "" }, if on.len() == 1 { "it" } else { "them" }, id, if on.len() == 1 { "it" } else { "them" }));
    }
    // on a bucket, inside the request that saves: the list goes in with it
    crate::space_list::change(root, |list| {
        let e = list.spaces.entry(id.clone()).or_default();
        if e.state == State::Archived {
            return Err(format!("{} is archived already", id));
        }
        (e.state, e.by, e.at) = (State::Archived, crate::space_list::person(by), Some(crate::oauth::stamp(chrono::Utc::now().timestamp())));
        Ok(())
    })?;
    let said = format!("archived {}", id);
    crate::team::log_line(root, by, "", std::slice::from_ref(&id), &said);
    crate::team::write_again(root);
    Ok(said)
}

/// Restore an archived space, by `by`: everybody who opens it sees it again, as before.
pub fn restore(root: &Path, id: &str, by: &str) -> Result<String, String> {
    let id = id.trim().to_string();
    crate::space_list::change(root, |list| match list.spaces.get_mut(&id) {
        Some(e) if e.state == State::Archived => {
            (e.state, e.by, e.at) = (State::Live, None, None);
            Ok(())
        }
        _ => Err(format!("{} is not archived", id)),
    })?;
    let said = format!("restored {}", id);
    crate::team::log_line(root, by, "", std::slice::from_ref(&id), &said);
    crate::team::write_again(root);
    Ok(said)
}

// ---- customer keys, Part 4.1: a space marked internal is never given to a key ----------------------------------------
//
// The mark lives in the workspace's list of spaces, beside archived, never in a space's YAML (access decision 15): it
// only makes things stricter, and only the workspace's owner sets it.

/// The spaces of the workspace at `root` marked internal, by id. `Err` with why when its list of spaces can't be read: a
/// customer key is then refused everything (fail closed).
pub fn internal(root: &Path) -> Result<Vec<String>, String> {
    Ok(crate::space_list::read(root)?.internal().cloned().collect())
}

/// Mark the space `id` internal, or not (`on`), by `by`: a line in the team's log. What happened, in words. Refused for a
/// space the folder doesn't hold, or one that is so already.
pub fn set_internal(root: &Path, id: &str, on: bool, by: &str) -> Result<String, String> {
    let all = spaces_of(root, true)?;
    let id = all.iter().find(|(k, _)| k == id.trim()).map(|(k, _)| k.clone()).ok_or_else(|| format!("no space named '{}'", id.trim()))?;
    crate::space_list::change(root, |list| {
        let e = list.spaces.entry(id.clone()).or_default();
        if e.internal == on {
            return Err(format!("{} is {} already", id, if on { "internal" } else { "not internal" }));
        }
        e.internal = on;
        Ok(())
    })?;
    let said = if on { format!("marked {} internal: no customer key reads it, or a space built on it", id) } else { format!("took the internal mark off {}", id) };
    crate::team::log_line(root, by, "", std::slice::from_ref(&id), &said);
    Ok(said)
}

/// Mark a space that is being made internal, before anything can list it (0.4.38 reviews: one was made without its mark
/// when something listed the spaces meanwhile). `id`: its folder is taken and nobody else's.
pub(crate) fn internal_from_the_start(root: &Path, id: &str) -> Result<(), String> {
    crate::space_list::change(root, |list| {
        list.spaces.entry(id.to_string()).or_default().internal = true;
        Ok(())
    })
}

/// It was not made after all: its mark goes too.
pub(crate) fn not_made(root: &Path, id: &str) {
    let _ = crate::space_list::change(root, |list| {
        if let Some(e) = list.spaces.get_mut(id) {
            e.internal = false;
        }
        Ok(())
    });
}

/// The workspace's spaces as the internal mark's checks read them (customer keys, Part 4.1): each space's folder, the
/// ids its `name:` and its id are known by, and, worked out once each and only when asked, the spaces its saved files
/// name (`uses:` and references, as `built_on` reads them). One look at the folder for every question of a request, so
/// a list of every space grows with their number, not with its square (the 0.4.29 engineering review, 5).
struct Graph {
    all: Vec<(String, PathBuf)>,
    /// A folder's name, in lower case → the spaces of that folder, by index.
    folders: std::collections::HashMap<String, Vec<usize>>,
    /// A `name:`, in lower case → the spaces that say it, read only when a name is no folder's.
    names: std::cell::OnceCell<std::collections::HashMap<String, Vec<usize>>>,
    direct: std::cell::RefCell<std::collections::HashMap<usize, Vec<String>>>,
}

impl Graph {
    fn of(root: &Path) -> Graph {
        let all = spaces_of(root, true).unwrap_or_default();
        let mut folders: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, (k, _)) in all.iter().enumerate() {
            folders.entry(k.to_ascii_lowercase()).or_default().push(i);
        }
        Graph { all, folders, names: Default::default(), direct: Default::default() }
    }

    /// The spaces a `uses:` entry or a reference names, as what is read finds them: by its folder in any case (ASCII),
    /// else by its `name:` (`rules::find_beside`). Wider than the loader, which reads a base by its exact folder name
    /// only (`compose::beside`), so nothing read is missed here.
    fn named(&self, u: &str) -> Vec<usize> {
        let u = u.trim().to_ascii_lowercase();
        if let Some(l) = self.folders.get(&u) {
            return l.clone();
        }
        let names = self.names.get_or_init(|| {
            let mut m: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
            for (i, (_, d)) in self.all.iter().enumerate() {
                m.entry(space_name(d).to_ascii_lowercase()).or_default().push(i);
            }
            m
        });
        names.get(&u).cloned().unwrap_or_default()
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.all.iter().position(|(k, _)| k == id)
    }

    /// The spaces the space `id`'s own saved files name, by id, itself left out.
    fn direct(&self, id: &str) -> Vec<String> {
        let Some(i) = self.at(id) else { return Vec::new() };
        if let Some(d) = self.direct.borrow().get(&i) {
            return d.clone();
        }
        let mut out: Vec<String> = Vec::new();
        for u in names_saved(&self.all[i].1) {
            for j in self.named(&u) {
                let k = &self.all[j].0;
                if k != id && !out.contains(k) {
                    out.push(k.clone());
                }
            }
        }
        self.direct.borrow_mut().insert(i, out.clone());
        out
    }

    /// `bases_of`, on this look at the folder.
    fn bases_of(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut next: std::collections::VecDeque<String> = std::collections::VecDeque::from([id.to_string()]);
        while let Some(at) = next.pop_front() {
            for k in self.direct(&at) {
                if k != id && !out.contains(&k) {
                    out.push(k.clone());
                    next.push_back(k);
                }
            }
        }
        out
    }

    /// `reads_internal`, on this look at the folder, for the spaces marked internal.
    fn reads_internal(&self, marked: &[String], id: &str) -> Option<(String, Option<String>)> {
        if marked.iter().any(|m| m == id) {
            return Some((id.to_string(), None));
        }
        if marked.is_empty() {
            return None;
        }
        let b = self.bases_of(id).into_iter().find(|b| marked.contains(b))?;
        let direct = self.direct(id);
        if direct.contains(&b) {
            return Some((b, None));
        }
        let through = direct.into_iter().find(|d| self.bases_of(d).contains(&b));
        Some((b, through))
    }
}

/// The spaces `id` builds on, as its saved files name them (`uses:` and references, as `built_on` reads them), and the
/// ones those build on, each once, nearest first; archived ones too (they are still read). A name that is no space
/// here (a pack, a typo) is passed over.
pub fn bases_of(root: &Path, id: &str) -> Vec<String> {
    Graph::of(root).bases_of(id)
}

/// The internal space a key for `id` would read (Part 4.1): `id` itself when it is marked, else the nearest space it
/// builds on, directly or through another base, that is; with the base of `id`'s own that brings it in, when that is
/// another. `Err` when the list can't be read.
pub fn reads_internal(root: &Path, id: &str) -> Result<Option<(String, Option<String>)>, String> {
    let marked = internal(root)?;
    if marked.is_empty() {
        return Ok(None);
    }
    Ok(Graph::of(root).reads_internal(&marked, id))
}

/// `reads_internal` for every space of the workspace at once, in one look at the folder (Settings › Workspace › Spaces):
/// only the spaces that read one are in it. `Err` when the list can't be read.
pub fn reads_internal_all(root: &Path) -> Result<std::collections::HashMap<String, (String, Option<String>)>, String> {
    let marked = internal(root)?;
    if marked.is_empty() {
        return Ok(Default::default());
    }
    let g = Graph::of(root);
    Ok(g.all.iter().filter_map(|(id, _)| g.reads_internal(&marked, id).map(|r| (id.clone(), r))).collect())
}

/// The space of the workspace at `root` that `name` names, by its id or its `name:`, in any case: its id.
pub fn space_named(root: &Path, name: &str) -> Option<String> {
    let g = Graph::of(root);
    g.named(name).first().map(|&i| g.all[i].0.clone())
}

/// A name as YAML writes it: plain when it reads back as itself, else quoted.
fn yaml_text(name: &str) -> String {
    let plain = serde_yaml::from_str::<serde_yaml::Value>(name).is_ok_and(|v| v.as_str() == Some(name)) && !name.contains(": ") && !name.starts_with(['"', '\'', '#', '&', '*', '!', '|', '>', '%', '@', '`']);
    if plain { name.to_string() } else { serde_json::to_string(name).unwrap_or_else(|_| format!("\"{}\"", name)) }
}

/// The manifest with `name:` set to `name`, and, when it declares no `namespace:`, the namespace its old name gave
/// it: its IRIs stay as they were.
fn renamed_text(text: &str, old: &str, name: &str) -> String {
    let declares = text.lines().any(|l| l.starts_with("namespace:"));
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        if !done && line.starts_with("name:") {
            out.push_str(&format!("name: {}\n", yaml_text(name)));
            if !declares {
                out.push_str(&format!("namespace: {}\n", yaml_text(&crate::iri::default_namespace(old))));
            }
            done = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !done {
        let ns = if declares { String::new() } else { format!("namespace: {}\n", yaml_text(&crate::iri::default_namespace(old))) };
        out = format!("name: {}\n{}{}", yaml_text(name), ns, out);
    }
    crate::edit::keep_line_ends(Some(text), &out)
}

/// The manifest a rename of the space `id` to `name` writes (Part 14): its file and its new text, `name:` changed
/// and, for a space that declares no `namespace:`, the one its old name gave it, so its IRIs stay. `None` when it is
/// called that already. Refused for a name that is not one line of 1 to 60 characters, an archived space, and when
/// another space names this one in `uses:` by its old name. Nothing is written: a rename is an edit like any other,
/// saved where the person's edits go (their branch, then Publish, and a review where one is required), or queued
/// as a suggestion (`rename`).
pub fn renamed_manifest(root: &Path, id: &str, name: &str) -> Result<Option<(String, String)>, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(|c| c.is_control()) {
        return Err("a space's name is one line of 1 to 60 characters".into());
    }
    let all = spaces_of(root, true)?;
    let (id, dir) = all.iter().find(|(k, _)| k == id.trim()).cloned().ok_or_else(|| format!("no space named '{}'", id.trim()))?;
    // an archived space is read-only: restore it to rename it
    if is_archived(root, &id) {
        return Err(format!("{} is archived, so it is read-only: restore it to rename it", id));
    }
    let old = space_name(&dir);
    if old == name {
        return Ok(None);
    }
    if old != id {
        let by_name: Vec<String> = all.iter().filter(|(k, d)| *k != id && uses_spaces(d).contains(&old)).map(|(k, _)| k.clone()).collect();
        if !by_name.is_empty() {
            return Err(format!("{} build{} on {} by its name, {}: a new name would break that. Write `uses: [{{ space: {} }}]` there first.", words(&by_name), if by_name.len() == 1 { "s" } else { "" }, id, old, id));
        }
    }
    let path = manifest_path(&dir);
    let text = crate::spaces::read_plain(&path).map_err(|e| format!("could not read {}: {}", path.display(), e))?;
    let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "ontology.yaml".into());
    Ok(Some((file, renamed_text(&text, &old, &name))))
}

/// Rename the space `id` to `name` from the command line or an app (Part 14): queued as one suggestion, by `via`
/// (`Dana via CLI`), that a person accepts on the page, so it goes past no review. Its id and address stay. The
/// suggestion's id; `None` when it is called that already.
pub fn rename(root: &Path, id: &str, name: &str, via: &str) -> Result<Option<String>, String> {
    let Some((file, text)) = renamed_manifest(root, id, name)? else { return Ok(None) };
    let dir = spaces_of(root, true)?.into_iter().find(|(k, _)| k == id.trim()).map(|(_, d)| d).ok_or_else(|| format!("no space named '{}'", id.trim()))?;
    let l = crate::spaces::Loaded::open(&dir, false).map_err(|e| format!("{:#}", e))?;
    let edit = crate::edit::EditConfig { allow: false, commit: false, reviewed: true, ..Default::default() };
    let reason = format!("Rename the space to {}: its id and address stay.", name.split_whitespace().collect::<Vec<_>>().join(" "));
    let reply = crate::mcp::Server::with_data(&l.ont, l.data()).with_edit(edit).with_via(via).with_private(&l).call_tool("propose_change", &serde_json::json!({ "file": file, "content": text, "reason": reason }));
    let said = reply["content"][0]["text"].as_str().unwrap_or("").to_string();
    let j: serde_json::Value = serde_json::from_str(&said).unwrap_or(serde_json::Value::Null);
    match j.get("queued").and_then(|q| q.as_str()).filter(|q| !q.is_empty()) {
        Some(q) if reply["isError"].as_bool() != Some(true) => Ok(Some(q.to_string())),
        _ => Err(if said.is_empty() { "the rename was not queued".into() } else { said }),
    }
}

/// Delete an archived space for good, by `by` (Part 14): its folder, and the history in it, leave the workspace,
/// and its id may be used again. The workspace's owner only, from Archived only, and `confirm` must be its id or its
/// name, typed. Refused for a space another space builds on, archived ones too. A line in the team's log. A token's
/// or a grant's list that named it shows it as gone from then on (#78, decision 3). A workspace kept in a bucket
/// takes the entry off its list, and never uses its folder in the bucket again. What happened, in words.
pub fn delete(root: &Path, id: &str, confirm: &str, by: &str) -> Result<String, String> {
    let all = spaces_of(root, false)?;
    let (id, dir) = all.iter().find(|(k, _)| k == id.trim()).cloned().ok_or_else(|| format!("no space named '{}'", id.trim()))?;
    if !archived(root)?.iter().any(|a| a.id == id) {
        return Err(format!("{} is not archived: archive it first, then delete it from Archived", id));
    }
    let name = space_name(&dir);
    if confirm.trim() != id && confirm.trim() != name {
        return Err(format!("type {}'s name to delete it for good", id));
    }
    // a space that builds on it, archived or not, would break
    let on: Vec<String> = all.iter().filter(|(k, _)| *k != id).filter(|(_, d)| names_saved(d).iter().any(|u| u.eq_ignore_ascii_case(&id) || u.eq_ignore_ascii_case(&name))).map(|(k, _)| k.clone()).collect();
    if !on.is_empty() {
        return Err(format!("{} can't be deleted: {} build{} on it.", id, words(&on), if on.len() == 1 { "s" } else { "" }));
    }
    if crate::space_list::in_bucket(root) {
        // the entry leaves the list, its folder in the bucket is never used again, and every server moves its folder
        // here aside with its next look: this request saves the list alone, one space
        crate::bucket::unlist(root, &id)?;
    } else {
        // the list first, so it never says "archived" of a folder that is gone; a folder that can't be removed puts the
        // entry back
        let was = crate::space_list::change(root, |list| Ok(list.spaces.remove(&id)))?;
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            let _ = crate::space_list::change(root, |list| {
                if let Some(entry) = was {
                    list.spaces.insert(id.clone(), entry);
                }
                Ok(())
            });
            return Err(format!("could not delete {}: {}", dir.display(), e));
        }
    }
    let said = crate::team::deleted_said(&id);
    crate::team::log_line(root, by, "", std::slice::from_ref(&id), &said);
    crate::team::write_again(root);
    Ok(said)
}

/// "acme-dev and client-globex".
fn words(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {}", first.join(", "), last),
    }
}
