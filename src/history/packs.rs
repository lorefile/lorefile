//! What keeping a space in a bucket needs of its history (#110): its branches, their objects as packs,
//! and the folder as a commit has it. All of it in libgit2, as the built-in backend (`builtin`): no
//! process, hook or filter program runs, and nothing here writes a git setting.

use super::builtin::{changed_paths, first_filtered, open, work, words, Builtin, EMPTY_TREE};
use super::{CANT_RUN, FILTERED};
use git2::{build::CheckoutBuilder, ErrorCode, Oid, Repository, Status};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Write;
use std::path::Path;

/// A pack of at most this many objects is kept as single objects, as a save of Lorefile's own is: a
/// pack for each small save of another server would be thousands of files git looks through.
const SMALL: u32 = 2_000;

const HEADS: &str = "refs/heads/";

fn oid(id: &str) -> Result<Oid, String> {
    Oid::from_str(id).map_err(words)
}

/// Each branch with its tip: `main`, `drafts/sam`.
pub(crate) fn heads(repo: &Path) -> Result<BTreeMap<String, String>, String> {
    let r = open(repo)?;
    let mut out = BTreeMap::new();
    for found in r.references_glob("refs/heads/*").map_err(words)? {
        let found = found.map_err(words)?;
        if let (Ok(name), Ok(tip)) = (found.name(), found.peel_to_commit()) {
            out.insert(name[HEADS.len()..].to_string(), tip.id().to_string());
        }
    }
    Ok(out)
}

/// The longest name of a branch.
pub(crate) const LONGEST: usize = 200;

/// Whether `name` can be a branch's: `drafts/sam`.
pub(crate) fn branch_ok(name: &str) -> bool {
    name.len() <= LONGEST && !name.starts_with('-') && git2::Reference::is_valid_name(&format!("{}{}", HEADS, name))
}

/// Point the branch `name` at `tip`, or take it away.
pub(crate) fn point(repo: &Path, name: &str, tip: Option<&str>) -> Result<(), String> {
    let r = open(repo)?;
    let full = format!("{}{}", HEADS, name);
    if let Some(tip) = tip {
        let tip = r.find_commit(oid(tip)?).map_err(words)?.id();
        return r.reference(&full, tip, true, "lorefile: from the bucket").map(|_| ()).map_err(words);
    }
    let gone = r.find_reference(&full).and_then(|mut f| f.delete());
    gone.or_else(|e| if e.code() == ErrorCode::NotFound { Ok(()) } else { Err(words(e)) })
}

/// Whether the repository has this commit.
pub(crate) fn has(repo: &Path, id: &str) -> bool {
    open(repo).is_ok_and(|r| oid(id).is_ok_and(|o| r.find_commit(o).is_ok()))
}

/// Everything the commits `tips` need that none of `not` does, as one pack; `None` when that is nothing.
/// One of `not` that isn't here counts for nothing.
pub(crate) fn pack(repo: &Path, tips: &[&str], not: &[&str]) -> Result<Option<Vec<u8>>, String> {
    let r = open(repo)?;
    let mut walk = r.revwalk().map_err(words)?;
    for tip in tips {
        walk.push(oid(tip)?).map_err(words)?;
    }
    for id in not.iter().filter_map(|n| oid(n).ok()).filter(|o| r.find_commit(*o).is_ok()) {
        walk.hide(id).map_err(words)?;
    }
    let mut pb = r.packbuilder().map_err(words)?;
    pb.insert_walk(&mut walk).map_err(words)?;
    if pb.object_count() == 0 {
        return Ok(None);
    }
    let mut buf = git2::Buf::new();
    pb.write_buf(&mut buf).map_err(words)?;
    Ok(Some(buf.to_vec()))
}

/// Take a pack's objects into the repository. Each is named by what it holds, so nothing here is replaced.
pub(crate) fn take(repo: &Path, pack: &[u8]) -> Result<(), String> {
    let r = open(repo)?;
    let odb = r.odb().map_err(words)?;
    let count = match (pack.get(..4), pack.get(8..12)) {
        (Some(b"PACK"), Some(n)) => u32::from_be_bytes([n[0], n[1], n[2], n[3]]),
        _ => return Err("it is not a git pack".into()),
    };
    if count > SMALL {
        let mut w = odb.packwriter().map_err(words)?;
        w.write_all(pack).map_err(|e| e.to_string())?;
        return w.commit().map(|_| ()).map_err(words);
    }
    // opened in a folder of its own, in the git folder, and each object written as a save writes one
    let at = r.path().join(format!("lorefile-in-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&at);
    let done = (|| {
        std::fs::create_dir_all(at.join("pack")).map_err(|e| e.to_string())?;
        let mut ix = git2::Indexer::new(None, &at.join("pack"), 0o644, false).map_err(words)?;
        ix.write_all(pack).map_err(|e| e.to_string())?;
        ix.commit().map_err(words)?;
        let theirs = git2::Odb::new().map_err(words)?;
        theirs.add_disk_alternate(&at.to_string_lossy()).map_err(words)?;
        let mut ids = Vec::new();
        theirs.foreach(|id| {
            ids.push(*id);
            true
        })
        .map_err(words)?;
        ids.iter().try_for_each(|id| theirs.read(*id).and_then(|o| odb.write(o.kind(), o.data())).map(|_| ()).map_err(words))
    })();
    let _ = std::fs::remove_dir_all(&at);
    done
}

/// A new repository in `dir` on the branch `main`, with no commit, for a history about to be brought in.
/// Lorefile's identity is kept in it, as `History::init` does.
pub(crate) fn start(dir: &Path, main: &str) -> Result<(), String> {
    let mut o = git2::RepositoryInitOptions::new();
    o.initial_head(main).no_reinit(true);
    let r = Repository::init_opts(dir, &o).map_err(words)?;
    let mut cfg = r.config().and_then(|c| c.open_level(git2::ConfigLevel::Local)).map_err(words)?;
    cfg.set_str("user.name", crate::edit::LOREFILE_NAME).and_then(|_| cfg.set_str("user.email", crate::edit::LOREFILE_EMAIL)).map_err(words)
}

/// The files of the folder that are not as its last commit has them, from the top: the changed or removed
/// ones, and the new ones. Ignored files and Lorefile's own are neither.
pub(crate) fn uncommitted(repo: &Path) -> Result<(Vec<String>, BTreeSet<String>), String> {
    let r = open(repo)?;
    let index = |e: String| match e.contains("invalid data in index") {
        true => format!("git's index of {} has a file whose name this Lorefile refuses, such as git~1 ({}): rename it with a git program, commit that, and start again", repo.display(), e),
        false => e,
    };
    let (new, changed): (Vec<_>, Vec<_>) = changed_paths(&r, &[]).map_err(index)?.into_iter().partition(|(_, st)| *st == Status::WT_NEW);
    Ok((changed.into_iter().map(|(p, _)| p).collect(), new.into_iter().map(|(p, _)| p).collect()))
}

/// The repository has all of its history, so another one can be made from it: else an error in words.
pub(crate) fn whole(repo: &Path) -> Result<(), String> {
    let r = open(repo)?;
    let cut = |how: &str, then: &str| Err(format!("the history in {} is not whole (it is from a clone made with {}), and a new server could not work with it. {}, then start again", repo.display(), how, then));
    if r.is_shallow() {
        return cut("--depth", "Run git fetch --unshallow there");
    }
    let part = std::fs::read_dir(r.path().join("objects/pack")).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "promisor"));
    match part {
        true => cut("--filter", "Clone it again without that"),
        false => Ok(()),
    }
}

/// A `.git` that was being made when its maker was killed, with nothing in it yet, goes away.
pub(crate) fn bury(repo: &Path) {
    let git = repo.join(".git");
    let empty = |dir: &str| !walkdir::WalkDir::new(git.join(dir)).into_iter().flatten().any(|e| e.file_type().is_file());
    if std::fs::symlink_metadata(&git).is_ok_and(|m| m.is_dir()) && Repository::open(repo).is_err() && empty("objects") && empty("refs") && !git.join("packed-refs").exists() {
        let _ = std::fs::remove_dir_all(&git);
    }
}

/// Why git can't write in this repository, when one of its lock files is there and stays for this long.
pub(crate) fn locked(repo: &Path, wait: std::time::Duration) -> Option<String> {
    let until = std::time::Instant::now() + wait;
    loop {
        let lock = locks(repo).next()?;
        if std::time::Instant::now() >= until {
            return Some(format!("Git's lock file {} is there: another git is at work in this folder, or one was stopped in the middle of a step. If none is at work, delete that file, then start again.", lock.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn locks(repo: &Path) -> impl Iterator<Item = std::path::PathBuf> {
    let here = walkdir::WalkDir::new(repo.join(".git")).into_iter().filter_entry(|e| e.file_name() != "objects");
    here.flatten().filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "lock")).map(|e| e.into_path())
}

/// The first of these files of the folder (all of them definitions) that the last commit doesn't have
/// although git has nothing to say about it, with why; what is under `private/` aside.
pub(crate) fn left_out(repo: &Path, files: &[String]) -> Result<Option<String>, String> {
    let r = open(repo)?;
    let index = r.index().map_err(words)?;
    let out: Vec<&String> = files.iter().filter(|f| !f.starts_with("private/") && index.get_path(Path::new(f), 0).is_none()).collect();
    if out.is_empty() {
        return Ok(None);
    }
    // an accent may be written in another way in git than on the disk
    let known: HashSet<String> = index.iter().map(|e| crate::onename::fold(&String::from_utf8_lossy(&e.path))).collect();
    Ok(out.into_iter().find(|f| !known.contains(&crate::onename::fold(f))).map(|f| {
        let nested = Path::new(f).ancestors().skip(1).find(|d| !d.as_os_str().is_empty() && repo.join(d).join(".git").exists());
        match nested {
            Some(d) => format!("{} is in the folder {}, which has a git history of its own (take {}/.git away)", f, d.display(), d.display()),
            None if r.is_path_ignored(Path::new(f)).unwrap_or(false) => format!("{} is left out of the history by a .gitignore (change that, or move the file out of the space)", f),
            None => format!("{} has a name that git can't keep (rename it)", f),
        }
    }))
}

/// Whether a server can write into its folder what the commit `to` has and `from` hasn't (`None`: all of it,
/// as a server does that starts with an empty folder): no file in `.git` or `.lorefile`, no link, no
/// submodule, and no file a git filter is meant to change. Both sides ask here, whoever saves a commit and
/// whoever brings it in, so nothing is saved that can't be read back. Returns the commit's files; the error
/// names one that is in the way.
pub(crate) fn fits(repo: &Path, from: Option<&str>, to: &str) -> Result<HashSet<String>, String> {
    let r = open(repo)?;
    let changed = super::History::changed(&Builtin, repo, from.unwrap_or(EMPTY_TREE), to, ".", false, super::How::Plumb)?;
    let plain = super::plain_files(&Builtin, repo, to)?;
    // what git is told of its files changed, and that can be about files that didn't
    let all = changed.iter().any(|(_, p)| p.rsplit('/').next() == Some(".gitattributes"));
    let new: Vec<String> = changed.into_iter().filter(|(st, _)| *st != 'D').map(|(_, p)| p).collect();
    whole(repo)?;
    if let Some(p) = new.iter().find(|p| super::is_own_path(p)) {
        return Err(format!("{} is in a folder that is each computer's own. Take it out of the history (git rm --cached), and commit that", p));
    }
    if let Some(p) = plain.iter().find(|p| p.contains('\\')) {
        return Err(format!("{} has a backslash in its name, which is a folder and a file to a Windows computer", p));
    }
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    if let Some(p) = new.iter().find(|p| !nfc.is_normalized(p)) {
        return Err(format!("{} has an accent in its name that is written as a sign of its own (é as e and ´), which a Mac and git take for another name. Rename it: {}", p, nfc.normalize(p)));
    }
    if let Some(p) = new.iter().find(|p| !plain.contains(*p)) {
        return Err(format!("{} is a link or a submodule, which Lorefile doesn't write. Put a plain file in its place, or take it out, and commit that with git", p));
    }
    let tree = r.find_commit(oid(to)?).and_then(|c| c.tree()).map_err(words)?;
    match first_filtered(&r, Some(&tree), &if all { plain.iter().cloned().collect() } else { new })? {
        Some((p, filter)) => Err(format!("{} {} (`filter={}` in .gitattributes), which Lorefile {}. Take the filter out for it, and commit that with git", p, FILTERED, filter, CANT_RUN)),
        None => Ok(plain),
    }
}

/// The largest file the commit `at` has, with its bytes.
pub(crate) fn largest(repo: &Path, at: &str) -> Option<(String, usize)> {
    let r = open(repo).ok()?;
    let (odb, mut most) = (r.odb().ok()?, None::<(String, usize)>);
    let tree = r.find_commit(oid(at).ok()?).ok()?.tree().ok()?;
    let _ = tree.walk(git2::TreeWalkMode::PreOrder, |folder, e| {
        if let Some(n) = odb.read_header(e.id()).ok().filter(|_| e.kind() == Some(git2::ObjectType::Blob)).map(|(n, _)| n).filter(|n| most.as_ref().is_none_or(|(_, m)| n > m)) {
            most = Some((format!("{}{}", folder, e.name().unwrap_or_default()), n));
        }
        git2::TreeWalkResult::Ok
    });
    most
}

/// Bring the folder and the branch it has checked out to the commit `to`. The commit comes from outside:
/// it is refused, with nothing changed, when it doesn't fit (`fits`). A file changed here is never overwritten.
pub(crate) fn lay(repo: &Path, to: &str) -> Result<(), String> {
    let r = open(repo)?;
    let target = r.find_commit(oid(to)?).map_err(words)?;
    let head = match r.head() {
        Ok(h) => Some(h.peel_to_commit().map_err(words)?),
        Err(e) if e.code() == ErrorCode::UnbornBranch => None,
        Err(e) => return Err(words(e)),
    };
    if head.as_ref().is_some_and(|h| h.id() == target.id()) {
        return Ok(());
    }
    fits(repo, head.as_ref().map(|h| h.id().to_string()).as_deref(), to)?;
    let mut co = CheckoutBuilder::new();
    co.safe().overwrite_ignored(false).disable_filters(true);
    r.checkout_tree(target.as_object(), Some(&mut co)).map_err(words)?;
    let name = super::History::symbolic_head(&Builtin, repo)?;
    let log = "lorefile: from the bucket";
    match head {
        Some(h) => r.reference_matching(&name, target.id(), true, h.id(), log),
        None => r.reference(&name, target.id(), false, log),
    }
    .map(|_| ())
    .map_err(words)
}

/// Take out git's own lock files in this repository: whoever had them was killed in the middle of a write,
/// and git waits for them for good.
pub(crate) fn old_locks(repo: &Path) {
    locks(repo).for_each(|p| drop(std::fs::remove_file(p)));
}

/// Put the folder and the branch it has checked out back to the commit `to`, whatever was saved or written
/// since; `had` are the new files that were there before. A file whose text git has nowhere is kept in
/// `aside` first, when one is given. Returns what was kept.
pub(crate) fn go_back(repo: &Path, to: &str, had: &BTreeSet<String>, aside: Option<&Path>) -> Result<Vec<String>, String> {
    let r = open(repo)?;
    let top = work(&r)?;
    let (changed, new) = uncommitted(repo)?;
    let made: Vec<&String> = new.iter().filter(|p| !had.contains(*p)).collect();
    let mut kept = Vec::new();
    for p in changed.iter().chain(made.iter().copied()) {
        let Some(aside) = aside else { break };
        let Ok(bytes) = std::fs::read(top.join(p)) else { continue };
        if !super::History::has_text(&Builtin, repo, &bytes)? {
            let to = aside.join(p);
            std::fs::create_dir_all(to.parent().unwrap_or(aside)).and_then(|_| std::fs::write(&to, &bytes)).map_err(|e| format!("keeping a copy of {}: {}", p, e))?;
            kept.push(p.clone());
        }
    }
    let target = r.find_commit(oid(to)?).map_err(words)?;
    let mut co = CheckoutBuilder::new();
    co.force().disable_filters(true);
    // what was made is taken out before, so a file can have its place again, and after, for a file that
    // was committed meanwhile: going back leaves it as a new one
    let take_out = |made: &mut dyn Iterator<Item = &String>| made.for_each(|p| drop(std::fs::remove_file(top.join(p))));
    take_out(&mut made.into_iter());
    r.reset(target.as_object(), git2::ResetType::Hard, Some(&mut co)).map_err(words)?;
    let (_, new) = uncommitted(repo)?;
    take_out(&mut new.iter().filter(|p| !had.contains(*p)));
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{CommitAsk, History, Ident};

    fn space(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-packs-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::edit::canon(&d)
    }

    fn save(dir: &Path, file: &str, text: &str) -> String {
        std::fs::write(dir.join(file), text).unwrap();
        let sam = Ident::new("Sam", "sam@localhost");
        if !dir.join(".git").exists() {
            Builtin.init(dir, &sam, "Start").unwrap();
        } else {
            Builtin.commit(dir, &CommitAsk { paths: &[dir.join(file).to_string_lossy().to_string()], author: Some(sam), committer: None, message: "Save", skip_same: false }).unwrap();
        }
        heads(dir).unwrap()["main"].clone()
    }

    #[test]
    fn a_history_goes_over_in_packs_and_back_again() {
        let (a, b) = (space("a"), space("b"));
        let one = save(&a, "glossary.yaml", "one\n");
        let whole = pack(&a, &[&one], &[]).unwrap().unwrap();
        let two = save(&a, "glossary.yaml", "two\n");
        let more = pack(&a, &[&two], &[&one]).unwrap().unwrap();
        assert!(pack(&a, &[&one], &[&two]).unwrap().is_none(), "nothing to send for what the other has");

        start(&b, "main").unwrap();
        assert!(take(&b, b"not a pack").is_err());
        take(&b, &whole).unwrap();
        lay(&b, &one).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("glossary.yaml")).unwrap(), "one\n");
        take(&b, &more).unwrap();
        lay(&b, &two).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("glossary.yaml")).unwrap(), "two\n");
        assert_eq!(heads(&b).unwrap(), heads(&a).unwrap());
        assert!(uncommitted(&b).unwrap().0.is_empty() && uncommitted(&b).unwrap().1.is_empty());
        assert!(std::fs::read_dir(b.join(".git/objects/pack")).map(|d| d.count()).unwrap_or(0) == 0, "a small pack is kept as single objects");
        assert!(!std::fs::read_dir(b.join(".git")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with("lorefile-in-")));

        // back to one: what was committed, changed and made since goes; what was there before stays
        std::fs::write(b.join("note.txt"), "mine").unwrap();
        let had = uncommitted(&b).unwrap().1;
        save(&b, "new.yaml", "committed\n");
        std::fs::write(b.join("glossary.yaml"), "half a save\n").unwrap();
        std::fs::write(b.join("also.yaml"), "half a save too\n").unwrap();
        assert_eq!(go_back(&b, &one, &had, Some(&b.join(".lorefile/kept"))).unwrap(), ["glossary.yaml", "also.yaml"]);
        assert_eq!(std::fs::read_to_string(b.join("glossary.yaml")).unwrap(), "one\n");
        assert!(!b.join("new.yaml").exists() && !b.join("also.yaml").exists() && b.join("note.txt").exists());
        assert_eq!(std::fs::read_to_string(b.join(".lorefile/kept/glossary.yaml")).unwrap(), "half a save\n");
        assert_eq!(heads(&b).unwrap()["main"], one);
    }

    #[test]
    fn a_commit_from_outside_writes_no_git_folder_no_link_and_over_no_change() {
        let (a, b) = (space("fence-a"), space("fence-b"));
        let one = save(&a, "glossary.yaml", "one\n");
        start(&b, "main").unwrap();
        take(&b, &pack(&a, &[&one], &[]).unwrap().unwrap()).unwrap();
        lay(&b, &one).unwrap();
        // a tree no save of Lorefile's makes: a hook, a setting, the sign-in, a link
        let r = Repository::open(&a).unwrap();
        let c = r.find_commit(oid(&one).unwrap()).unwrap();
        let who = git2::Signature::now("x", "x@localhost").unwrap();
        let blob = r.blob(b"#!/bin/sh\n").unwrap();
        let under = |names: &[&str], mode: i32| {
            let mut id = blob;
            for (i, n) in names.iter().rev().enumerate() {
                let mut t = r.treebuilder(if i + 1 == names.len() { Some(c.tree().unwrap()) } else { None }.as_ref()).unwrap();
                t.insert(n, id, if i == 0 { mode } else { 0o040000 }).unwrap();
                id = t.write().unwrap();
            }
            r.commit(None, &who, &who, "x", &r.find_tree(id).unwrap(), &[&c]).unwrap().to_string()
        };
        git2::opts::strict_object_creation(false);
        for (at, mode) in [(&[".lorefile", "auth.toml"][..], 0o100644), (&["types", "x.yaml"][..], 0o120000)] {
            let bad = under(at, mode);
            take(&b, &pack(&a, &[&bad], &[&one]).unwrap().unwrap()).unwrap();
            let said = lay(&b, &bad).unwrap_err();
            assert!(said.contains(&at.join("/")), "{}", said);
            assert_eq!(fits(&a, Some(&one), &bad).unwrap_err(), said, "whoever saves it is told the same");
            assert_eq!(heads(&b).unwrap()["main"], one);
        }
        assert!(!b.join(".lorefile/auth.toml").exists() && !b.join("types").exists());
        // a file changed here by hand
        let two = save(&a, "glossary.yaml", "two\n");
        take(&b, &pack(&a, &[&two], &[&one]).unwrap().unwrap()).unwrap();
        std::fs::write(b.join("glossary.yaml"), "by hand\n").unwrap();
        assert!(lay(&b, &two).is_err());
        assert_eq!(std::fs::read_to_string(b.join("glossary.yaml")).unwrap(), "by hand\n");
        assert!(branch_ok("drafts/sam") && !branch_ok("../x") && !branch_ok("a..b") && !branch_ok("x.lock") && !branch_ok("-x") && !branch_ok(""));
    }
}
