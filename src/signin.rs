//! Where the sign-in's files are kept: `auth.toml`, `tokens.json`, `oauth.json` and `oauth.key`.
//!
//! They are in the served folder's `.lorefile/`, which hides itself from git. When git holds one all the
//! same (it came with a clone, or a team committed it), other people may have what is in it, so it is
//! not used (0.4.8). Its successor is kept in the repository's own git folder, under `lorefile/` and the
//! served folder's path from the top: git never commits, pushes or clones what is there, and it lasts
//! as long as the clone does. A worktree or a submodule has a git folder of its own, so each served
//! folder has files of its own. The server, `lorefile token` and the library all ask here.

use crate::history::Unasked;
use std::io;
use std::path::{Path, PathBuf};

/// Where one of the files is, for this served folder.
pub(crate) struct Place {
    pub path: PathBuf,
    root: PathBuf,
    name: String,
    /// The git folder and the path in it, when the file is kept there.
    in_git: Option<(PathBuf, String)>,
    /// The file in `.lorefile/` that is not used, as git holds it.
    pub not_used: Option<PathBuf>,
    /// There is no file to use yet.
    new: bool,
    /// Why git could not be asked about the file in `.lorefile/`, which is used.
    unchecked: Option<&'static str>,
}

fn is_there(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// The git folder of the repository `root` is in, and the path of the file `name` in it:
/// `lorefile/<root from the top>/<name>`. No git is asked.
fn in_git(root: &Path, name: &str) -> Option<(PathBuf, String)> {
    let root = crate::edit::canon(root);
    root.ancestors().find_map(|top| {
        let from_top = root.strip_prefix(top).ok()?.join(name).to_string_lossy().replace('\\', "/");
        crate::history::git_dir(top).map(|dir| (dir, format!("lorefile/{}", from_top)))
    })
}

/// Where the file is, without asking git: what a running server looks at on each request.
pub(crate) fn now(root: &Path, name: &str) -> PathBuf {
    in_git(root, name).map(|(dir, inner)| dir.join(inner)).filter(|p| is_there(p)).unwrap_or_else(|| root.join(".lorefile").join(name))
}

/// Where the file is, or goes when it is about to be made (`making`). Git is asked only about a file that
/// is in `.lorefile/` with no successor in the git folder, or that is about to be made there.
pub(crate) fn place(root: &Path, name: &str, making: bool) -> Place {
    let own = root.join(".lorefile").join(name);
    let (there, kept) = (is_there(&own), in_git(root, name));
    let has_successor = kept.as_ref().is_some_and(|(dir, inner)| is_there(&dir.join(inner)));
    let held = match (has_successor, there, making) {
        (true, _, _) => Ok(true),
        (_, true, _) => crate::history::held(&own),
        // not there, but git may still have the name: what is written to it would be git's to commit
        (_, _, true) => crate::history::is_tracked(&own),
        _ => Ok(false),
    };
    let unchecked = held.as_ref().err().map(|e| match e {
        Unasked::Failed(e) if crate::edit::is_silent(e) => "git did not answer",
        Unasked::Failed(_) => "a read of the repository failed",
        Unasked::Closed if crate::history::available() == Some(false) => "git was not found on this computer",
        Unasked::Closed => "it can't open the repository",
    });
    let held = held.unwrap_or(false);
    let kept = kept.filter(|_| held);
    Place {
        path: kept.as_ref().map(|(dir, inner)| dir.join(inner)).unwrap_or_else(|| own.clone()),
        root: root.to_path_buf(),
        name: name.to_string(),
        new: if kept.is_some() { !has_successor } else { held || !there },
        in_git: kept,
        not_used: (held && there).then_some(own),
        unchecked,
    }
}

impl Place {
    /// The file's text; `NotFound` when there is none to use.
    pub fn read(&self) -> io::Result<String> {
        match &self.in_git {
            // none yet: whatever is in the way there is for the write to say
            _ if self.new => Err(io::ErrorKind::NotFound.into()),
            Some((dir, inner)) => std::fs::read_to_string(crate::spaces::way_in(dir.clone(), inner)?),
            None => std::fs::read_to_string(&self.path),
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

    /// What whoever starts the server is told of this file, when there is something to tell: that the
    /// one in `.lorefile/` is not used (`first` says what follows, until its successor is there), or
    /// that git could not be asked. Never what is in it.
    pub fn said(&self, first: &str) -> Option<String> {
        if let Some(old) = &self.not_used {
            let why = format!("{} is not used: this folder's git history holds it", old.display());
            return Some(if self.new { format!("{}, so other people may have it. {}", why, first) } else { format!("{}. {} is used instead.", why, self.path.display()) });
        }
        let why = self.unchecked?;
        Some(if self.new {
            format!("{} is new, and Lorefile could not check whether git tracks a file of that name ({}): make sure it is never committed.", self.path.display(), why)
        } else {
            format!("{} is used, but Lorefile could not check whether it came with this folder's git history ({}). If you did not start this space yourself, delete that file and restart.", self.path.display(), why)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{shell, use_for_tests, Backend};

    /// A build without the built-in asks the git program, which may not be there, not answer, or refuse the
    /// folder. The file is used as before, and whoever starts the server is told it wasn't checked.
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
            let new = place(&dir, "auth.toml", true);
            // a busy machine, where git itself did not answer another test just now: that is what is said
            if tag != "silent" && shell::git_silent_about(&dir) {
                continue;
            }
            assert_eq!((new.unchecked, new.path.clone(), new.not_used.is_none()), (Some(why), dir.join(".lorefile/auth.toml"), true), "{}", tag);
            assert!(new.said("").unwrap().ends_with("make sure it is never committed."));
            std::fs::create_dir_all(dir.join(".lorefile")).unwrap();
            std::fs::write(dir.join(".lorefile/auth.toml"), "token = \"x\"\n").unwrap();
            let there = place(&dir, "auth.toml", true);
            if tag != "silent" && shell::git_silent_about(&dir) {
                continue;
            }
            assert_eq!((there.unchecked, there.read().unwrap().as_str()), (Some(why), "token = \"x\"\n"), "{}", tag);
            assert!(there.said("").unwrap().contains(&format!("is used, but Lorefile could not check whether it came with this folder's git history ({}).", why)));
        }
        shell::FAKE_GIT.with(|g| *g.borrow_mut() = None);
        // a `.git` nobody may look into (a person who may look into everything skips this)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = base.join("refused");
            let mode = |m: u32| std::fs::set_permissions(dir.join(".git"), std::fs::Permissions::from_mode(m)).unwrap();
            mode(0o000);
            if std::fs::symlink_metadata(dir.join(".git/HEAD")).is_err() {
                assert!(place(&dir, "auth.toml", true).unchecked.is_some());
            }
            mode(0o755);
        }
        // no repository around it: nothing to ask, nothing to say
        let plain = base.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert!(place(&plain, "auth.toml", true).said("").is_none());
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
            crate::history::current().init(&dir, &who, "Start").unwrap();
            assert_eq!(crate::history::held(&own("auth.toml")), Ok(true), "{}: committed with the rest", tag);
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
            for asked in [crate::history::held(&own("auth.toml")), crate::history::is_tracked(&own("auth.toml"))] {
                assert!(matches!(asked, Err(Unasked::Failed(_))), "{}: {:?}", tag, asked);
            }
            assert_eq!(place(&dir, "auth.toml", true).unchecked, Some("a read of the repository failed"), "{}", tag);
            let text = std::fs::read_to_string(own("proposals/p-1.json")).unwrap();
            assert_eq!(counted(), 0, "{}", tag);
            assert!(crate::proposals::approval_would_not_count(&dir, &kept).unwrap().ends_with("Nothing was changed: try again in a moment."));
            assert_eq!(std::fs::read_to_string(own("proposals/p-1.json")).unwrap(), text, "{}: the file is as it was", tag);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
