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
