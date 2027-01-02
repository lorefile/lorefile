//! Where the sign-in's files are kept: `auth.toml`, `tokens.json`, `team.json`, `oauth.json` and `oauth.key`, and those of
//! the team's other tools: `team-tools.json` (with its log beside it) and `lock.key`.
//!
//! They are in the served folder's `.lorefile/`, which hides itself from git. One that git holds all the
//! same (it came with a clone, or a team committed it) other people may have, and one that git could
//! commit (the `.gitignore` beside it is not Lorefile's own) they may have next: neither is used (0.4.8).
//! Nor is one in a repository that can't be asked, as it may have come with it: some repositories Lorefile
//! can't open are made by whoever one clones from. Its successor is kept in the repository's own git folder, under `lorefile/` and the served folder's
//! path from the top: git never commits, pushes or clones what is there, and it lasts as long as the
//! clone does. A worktree or a submodule has a git folder of its own, so each served folder has files of
//! its own. The server, `lorefile token` and the library all ask here.

use crate::history::Unasked;
use std::io;
use std::path::{Path, PathBuf};

/// The files.
const NAMES: [&str; 7] = ["auth.toml", "tokens.json", "team.json", "oauth.json", "oauth.key", "team-tools.json", "lock.key"];

/// Where one of the files is, for this served folder.
pub(crate) struct Place {
    pub path: PathBuf,
    root: PathBuf,
    name: String,
    /// The git folder and the path in it, when the file is kept there.
    in_git: Option<(PathBuf, String)>,
    /// There is no file to use yet.
    pub new: bool,
    /// What there is to say of the file in `.lorefile/`.
    pub told: Option<Told>,
}

/// What whoever starts the server is told of one file in `.lorefile/`: that it is not used. Never what is
/// in it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Told {
    name: String,
    /// Why; `None` for one that is not used since an earlier start.
    why: Option<Why>,
}

impl Told {
    /// Whether that is only because git could not be asked.
    pub fn unchecked(&self) -> bool {
        matches!(self.why, Some(Why::Unchecked(_)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Why {
    /// Git holds it.
    Held,
    /// `.lorefile` is a link, and Lorefile keeps nothing behind one.
    Linked,
    /// Git could commit it: the `.gitignore` beside it is not Lorefile's own.
    Shown,
    /// Git could not be asked, with the reason.
    Unchecked(&'static str),
}

impl From<Unasked> for Why {
    fn from(e: Unasked) -> Why {
        Why::Unchecked(match e {
            Unasked::Failed(e) if crate::edit::is_silent(&e) => "git did not answer",
            Unasked::Failed(_) => "a read of the repository failed",
            Unasked::Closed if crate::history::available() == Some(false) => "git was not found on this computer",
            Unasked::Closed => "it can't open the repository",
        })
    }
}

fn is_there(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// The git folder of the repository `root` is in, and the path of the file `name` in it:
/// `lorefile/<root from the top>/<name>`. No git is asked. One that can't be looked into counts: writing
/// there then says why it can't. With no repository around `root` there may still be one at `.lorefile`
/// itself: then its git folder.
fn in_git(root: &Path, name: &str) -> Option<(PathBuf, String)> {
    let root = crate::edit::canon(root);
    root.ancestors().find_map(|top| {
        let from_top = root.strip_prefix(top).ok()?.join(name).to_string_lossy().replace('\\', "/");
        let dir = crate::history::git_dir(top).or_else(|| crate::history::may_be_one(top).then(|| top.join(".git")))?;
        Some((dir, format!("lorefile/{}", from_top)))
    })
    .or_else(|| Some((crate::history::git_dir(&root.join(".lorefile"))?, format!("lorefile/{}", name))))
}

/// The file's successor in the git folder, when there is one.
fn successor(root: &Path, name: &str) -> Option<PathBuf> {
    in_git(root, name).map(|(dir, inner)| dir.join(inner)).filter(|p| is_there(p))
}

/// Where the file is, without asking git: what a running server looks at on each request.
pub(crate) fn now(root: &Path, name: &str) -> PathBuf {
    successor(root, name).unwrap_or_else(|| root.join(".lorefile").join(name))
}

/// Whether an earlier start kept one of the files in the git folder.
pub(crate) fn begun(root: &Path) -> bool {
    NAMES.iter().any(|n| successor(root, n).is_some())
}

/// Why the file in `.lorefile/` is not to be used, or not to be made there; `None` when it may be.
/// `patient`: a git program that did not answer in time is asked once more and given far longer, so one
/// that is only slow costs nobody their login.
fn why_not(root: &Path, name: &str, there: bool, patient: bool) -> Option<Why> {
    let ask = || -> Result<Option<Why>, Unasked> {
        let rel = format!(".lorefile/{}", name);
        // not there, but git may still have the name: what is written to it would be git's to commit
        if if there { crate::history::held(root, &rel)? } else { crate::history::is_tracked(root, &rel)? } {
            return Ok(Some(Why::Held));
        }
        if crate::spaces::no_link(&root.join(".lorefile")).is_err() {
            return Ok(Some(Why::Linked));
        }
        // the `.gitignore` that hides the folder: one a clone brought hides it or not, as its sender likes
        let own = match crate::spaces::read_own(root, ".gitignore") {
            Ok(t) => crate::spaces::hides_all(&t),
            Err(e) => e.kind() == io::ErrorKind::NotFound, // made with the first file Lorefile writes there
        };
        Ok((!own || crate::history::is_tracked(root, ".lorefile/.gitignore")?).then_some(Why::Shown))
    };
    let silent = |r: &Result<Option<Why>, Unasked>| matches!(r, Err(Unasked::Failed(e)) if crate::edit::is_silent(e));
    let mut said = ask();
    if patient && silent(&said) {
        said = crate::history::shell::patiently(root, ask).unwrap_or(said);
    }
    said.unwrap_or_else(|e| Some(e.into()))
}

/// Where the file is, or goes when it is about to be made (`making`). Git is asked only about a file that
/// is in `.lorefile/` with no successor in the git folder, or that is about to be made there; with no
/// repository around the folder, nothing can have come with one.
pub(crate) fn place(root: &Path, name: &str, making: bool) -> Place {
    find(root, name, making, true)
}

/// `place` for a running server, which waits for no slow git: what it knows already stands meanwhile.
pub(crate) fn place_while_running(root: &Path, name: &str) -> Place {
    find(root, name, false, false)
}

fn find(root: &Path, name: &str, making: bool, patient: bool) -> Place {
    let own = root.join(".lorefile").join(name);
    let (there, kept, begun) = (is_there(&own), in_git(root, name), successor(root, name).is_some());
    let why = if begun || kept.is_none() || !(there || making) { None } else { why_not(root, name, there, patient) };
    let kept = kept.filter(|_| begun || why.is_some());
    if making && kept.is_none() {
        // the line that hides the folder, for a file that is there already
        let _ = crate::spaces::lorefile_dir(root);
    }
    let used = kept.is_none();
    Place {
        path: kept.as_ref().map(|(dir, inner)| dir.join(inner)).unwrap_or(own),
        root: root.to_path_buf(),
        name: name.to_string(),
        new: if used { !there } else { !begun },
        in_git: kept,
        told: (there && !used).then(|| Told { name: name.to_string(), why }),
    }
}

impl Place {
    /// The file's text; `NotFound` when there is none to use.
    pub fn read(&self) -> io::Result<String> {
        match &self.in_git {
            // none yet: whatever is in the way there is for the write to say
            _ if self.new => Err(io::ErrorKind::NotFound.into()),
            Some((dir, inner)) => std::fs::read_to_string(crate::spaces::way_in(dir.clone(), inner)?),
            None => crate::spaces::read_mounted(&self.root, &self.name),
        }
    }

    /// The path to write it to, its folder made: an error in words for a link on the way.
    pub fn to_write(&self) -> io::Result<PathBuf> {
        let Some((dir, inner)) = &self.in_git else { return crate::spaces::own_path(&self.root, &self.name) };
        let path = crate::spaces::way_in(dir.clone(), inner)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        Ok(path)
    }

    /// Why the file in `.lorefile/` is not used, until its successor is there: for `lorefile token`.
    pub fn why_new(&self) -> Option<String> {
        let t = self.told.as_ref().filter(|_| self.new)?;
        Some(reason(&self.root, t.why?, &[t.name.as_str()]))
    }
}

/// "auth.toml, tokens.json and oauth.key".
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {}", first.join(", "), last),
    }
}

/// Why these files in `.lorefile/` are not used.
fn reason(root: &Path, why: Why, names: &[&str]) -> String {
    let (own, list, many) = (root.join(".lorefile"), listed(names), names.len() > 1);
    let not_used = if many { "they are not used" } else { "it is not used" };
    let them = if many { "them" } else { "it" };
    match why {
        Why::Held => format!("This folder's git history holds {} in {}, so other people may have {}: {}.", list, own.display(), them, not_used),
        Why::Linked => format!("{} is a link, and Lorefile keeps none of its own files behind one, so {} there {} not used. Put the folder itself in its place.", own.display(), list, if many { "are" } else { "is" }),
        Why::Shown => format!("The .gitignore in {} is not Lorefile's own, so git could commit {}: {}.", own.display(), list, not_used),
        Why::Unchecked(e) => format!("Lorefile could not check whether {} in {} came with this folder's git history ({}): {}.", list, own.display(), e, not_used),
    }
}

/// The one line the server starts with about these files, all of them together. `first`: no earlier start
/// kept one in the git folder, so it says why and what to do; a later start only says which are not used.
/// `unsaved`: why this start's tokens could not be kept.
pub(crate) fn line(root: &Path, told: &[Told], first: bool, unsaved: Option<&str>) -> Option<String> {
    if told.is_empty() {
        return None;
    }
    let names = |pick: &dyn Fn(&Told) -> bool| -> Vec<&str> { told.iter().filter(|t| pick(t)).map(|t| t.name.as_str()).collect() };
    let all = names(&|_| true);
    let mut out: Vec<String> = Vec::new();
    let whole = first || unsaved.is_some();
    if whole {
        let mut whys: Vec<Why> = Vec::new();
        for w in told.iter().filter_map(|t| t.why) {
            if !whys.contains(&w) {
                whys.push(w);
            }
        }
        out.extend(whys.into_iter().map(|w| reason(root, w, &names(&|t| t.why == Some(w)))));
    } else {
        out.push(format!("Not used from {}: {}.", root.join(".lorefile").display(), listed(&all)));
    }
    let kept = in_git(root, "x").and_then(|(dir, inner)| dir.join(inner).parent().map(|p| p.display().to_string())).unwrap_or_default();
    out.push(match unsaved {
        None => format!("This server's own are kept in {}.", kept),
        Some(e) => format!("This server's own last until it stops, as {} can't be written ({}).", kept, e),
    });
    if whole {
        out.push("For tokens that stay the same, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN.".to_string());
        // neither can be kept where nothing can be written
        if unsaved.is_none() && all.contains(&"tokens.json") {
            out.push("Make each named token again with lorefile token add.".to_string());
        }
        if unsaved.is_none() && all.contains(&"team.json") {
            out.push("Add each person again in Settings › Team.".to_string());
        }
        if unsaved.is_none() && all.iter().any(|n| n.starts_with("oauth")) {
            out.push("ChatGPT and Claude connect again.".to_string());
        }
        if unsaved.is_none() && all.iter().any(|n| matches!(*n, "team-tools.json" | "lock.key")) {
            out.push("Add the team's other tools again on the Tools page.".to_string());
        }
    }
    Some(out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{shell, use_for_tests, Backend};

    /// A build without the built-in asks the git program, which may not be there, not answer, or refuse the
    /// folder. The file is not used, whoever starts the server is told why, and there is one new file.
    #[test]
    fn a_git_that_cant_be_asked_is_said_and_never_taken_for_a_no() {
        use_for_tests(Backend::Shell);
        let base = std::env::temp_dir().join(format!("lorefile-sign-in-unasked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (tag, why) in [("silent", "git did not answer"), ("refused", "it can't open the repository"), ("gone", "git was not found on this computer")] {
            let dir = base.join(tag);
            // a `.git` that looks like a repository and is none
            std::fs::create_dir_all(dir.join(".git")).unwrap();
            std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            let dir = dir.canonicalize().unwrap();
            match tag {
                "silent" => shell::mark_silent(&dir),
                "gone" => shell::FAKE_GIT.with(|g| *g.borrow_mut() = Some(base.join("no-such-dir/git").to_string_lossy().to_string())),
                _ if crate::history::available() != Some(true) => continue,
                _ => {}
            }
            std::fs::create_dir_all(dir.join(".lorefile")).unwrap();
            std::fs::write(dir.join(".lorefile/auth.toml"), "token = \"x\"\n").unwrap();
            // (a start asks a silent git again, and this one would answer: what a running server is told)
            let there = if tag == "silent" { place_while_running(&dir, "auth.toml") } else { place(&dir, "auth.toml", true) };
            // a busy machine, where git itself did not answer another test just now: that is what is said
            if tag != "silent" && shell::git_silent_about(&dir) {
                continue;
            }
            let told = Told { name: "auth.toml".into(), why: Some(Why::Unchecked(why)) };
            assert_eq!((there.told.as_ref(), there.read().is_err(), there.path.clone()), (Some(&told), true, dir.join(".git/lorefile/auth.toml")), "{}", tag);
            assert!(line(&dir, &[told], true, None).unwrap().contains(&format!("came with this folder's git history ({}): it is not used. This server's own are kept in {}.", why, dir.join(".git/lorefile").display())));
            // of a waiting proposal's approvals none counts there, and Accept is told why
            let kept = crate::proposals::Proposal { id: "p-1".into(), status: "pending".into(), approvals: vec![crate::proposals::PolicyApproval { by: "Priya".into(), at: "2026-12-01T09:00:00Z".into() }], ..Default::default() };
            crate::proposals::save(&dir, &kept).unwrap_or_else(|_| {
                std::fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
                crate::proposals::save(&dir, &kept).unwrap()
            });
            assert!(crate::proposals::get(&dir, "p-1").unwrap().approvals.is_empty(), "{}", tag);
            let said = crate::proposals::approval_would_not_count(&dir, &kept).unwrap();
            assert!(said.ends_with(if tag == "silent" { "try again in a moment." } else { "by hand and commit it with git." }), "{}: {}", tag, said);
            // the next start finds it there, and asks nobody
            std::fs::write(there.to_write().unwrap(), "token = \"new\"\n").unwrap();
            let next = place(&dir, "auth.toml", true);
            assert_eq!((next.read().unwrap().as_str(), next.told), ("token = \"new\"\n", Some(Told { name: "auth.toml".into(), why: None })), "{}", tag);
        }
        shell::FAKE_GIT.with(|g| *g.borrow_mut() = None);
        // a `.git` nobody may look into (a person who may look into everything skips this)
        #[cfg(unix)]
        if crate::history::available() == Some(true) {
            use std::os::unix::fs::PermissionsExt;
            let dir = base.join("refused");
            let mode = |m: u32| std::fs::set_permissions(dir.join(".git"), std::fs::Permissions::from_mode(m)).unwrap();
            mode(0o000);
            if std::fs::symlink_metadata(dir.join(".git/HEAD")).is_err() {
                assert!(place(&dir, "auth.toml", true).told.is_some());
            }
            mode(0o755);
        }
        // no repository around it: nothing to ask, nothing to say
        let plain = base.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::create_dir_all(plain.join(".lorefile")).unwrap();
        std::fs::write(plain.join(".lorefile/auth.toml"), "token = \"x\"\n").unwrap();
        let there = place(&plain, "auth.toml", true);
        assert!(there.told.is_none() && there.read().is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }
    /// A repository that opens and can't be read through is not a no either: the sign-in says so, and of a
    /// waiting proposal's approvals none counts and none is added until git answers.
    #[test]
    fn a_read_that_fails_is_said_and_never_taken_for_a_no() {
        for backend in [
            Backend::Shell,
            #[cfg(feature = "git-builtin")]
            Backend::Builtin,
        ] {
            use_for_tests(backend);
            if crate::history::available() != Some(true) {
                continue;
            }
            let tag = format!("{:?}", backend);
            let dir = std::env::temp_dir().join(format!("lorefile-sign-in-unread-{}-{}", tag, std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
            let dir = dir.canonicalize().unwrap();
            let own = |name: &str| dir.join(".lorefile").join(name);
            std::fs::write(own("auth.toml"), "token = \"x\"\n").unwrap();
            let who = crate::history::Ident::new("Sam", "sam@example.invalid");
            let h = crate::history::current();
            h.init(&dir, &who, "Start").unwrap();
            assert_eq!(crate::history::held(&dir, ".lorefile/auth.toml"), Ok(false), "{}: history starts without it", tag);
            // a commit somebody made with it
            let start = h.resolve(&dir, "HEAD", crate::history::How::Plumb).unwrap();
            let with = h.commit_tree(&dir, &start, &[&start], &[(".lorefile/auth.toml".into(), Some("token = \"x\"\n".into()))], &who, None, "With it").unwrap();
            h.update_ref(&dir, &h.symbolic_head(&dir).unwrap(), &with, Some(&start), "With it").unwrap();
            assert_eq!(crate::history::held(&dir, ".lorefile/auth.toml"), Ok(true), "{}", tag);
            // a proposal made here since, with one approval
            let kept = crate::proposals::Proposal { id: "p-1".into(), status: "pending".into(), approvals: vec![crate::proposals::PolicyApproval { by: "Priya".into(), at: "2026-12-01T09:00:00Z".into() }], ..Default::default() };
            crate::proposals::save(&dir, &kept).unwrap();
            let counted = || crate::proposals::get(&dir, "p-1").unwrap().approvals.len();
            assert_eq!((counted(), crate::proposals::approval_would_not_count(&dir, &kept)), (1, None), "{}", tag);
            // the index is gone, and so is every object but HEAD's commit
            let head = crate::history::current().resolve(&dir, "HEAD", crate::history::How::Plumb).unwrap();
            std::fs::remove_file(dir.join(".git/index")).unwrap();
            for d in std::fs::read_dir(dir.join(".git/objects")).unwrap().flatten().filter(|d| d.file_name().len() == 2) {
                for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                    if format!("{}{}", d.file_name().to_string_lossy(), f.file_name().to_string_lossy()) != head {
                        std::fs::remove_file(f.path()).unwrap();
                    }
                }
            }
            for asked in [crate::history::held(&dir, ".lorefile/auth.toml"), crate::history::is_tracked(&dir, ".lorefile/auth.toml")] {
                assert!(matches!(asked, Err(Unasked::Failed(_))), "{}: {:?}", tag, asked);
            }
            assert_eq!(place(&dir, "auth.toml", true).told.unwrap().why, Some(Why::Unchecked("a read of the repository failed")), "{}", tag);
            let text = std::fs::read_to_string(own("proposals/p-1.json")).unwrap();
            assert_eq!(counted(), 0, "{}", tag);
            assert!(crate::proposals::approval_would_not_count(&dir, &kept).unwrap().ends_with("Nothing was changed: try again in a moment."));
            assert_eq!(std::fs::read_to_string(own("proposals/p-1.json")).unwrap(), text, "{}: the file is as it was", tag);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    /// Git tracks some files in `.lorefile/` and not others: each is asked about by its own name, in the index
    /// and in HEAD alone, on both backends.
    #[test]
    fn a_file_beside_one_git_tracks_is_not_tracked_itself() {
        for backend in [
            Backend::Shell,
            #[cfg(feature = "git-builtin")]
            Backend::Builtin,
        ] {
            use_for_tests(backend);
            if crate::history::available() != Some(true) {
                continue;
            }
            let dir = std::env::temp_dir().join(format!("lorefile-sign-in-beside-{:?}-{}", backend, std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
            let dir = dir.canonicalize().unwrap();
            let (h, who) = (crate::history::current(), crate::history::Ident::new("Sam", "sam@example.invalid"));
            h.init(&dir, &who, "Start").unwrap();
            let start = h.resolve(&dir, "HEAD", crate::history::How::Plumb).unwrap();
            let theirs: Vec<(String, Option<String>)> = [".lorefile/auth.toml", ".lorefile/proposals/p-1.json"].map(|p| (p.to_string(), Some(format!("theirs: {}", p)))).to_vec();
            let with = h.commit_tree(&dir, &start, &[&start], &theirs, &who, None, "Two of them").unwrap();
            h.update_ref(&dir, &h.symbolic_head(&dir).unwrap(), &with, Some(&start), "Two of them").unwrap();
            for indexed in [false, true] {
                if indexed {
                    h.reset_paths(&dir, &theirs.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>());
                }
                for (rel, want) in [(".lorefile/auth.toml", true), (".lorefile/tokens.json", false), (".lorefile/auth.tom", false), (".lorefile/proposals/p-1.json", true), (".lorefile/proposals/p-2.json", false), (".lorefile/proposals/p-1.json.x", false)] {
                    assert_eq!(crate::history::is_tracked(&dir, rel), Ok(want), "{:?}, in the index: {}: {}", backend, indexed, rel);
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
