//! Where the workspace-level records of a branch's structure live (specs/2026-12-18-changing-spaces-on-your-branch.md,
//! Part 9, decision 15): one interface, [`Records`], that every read and write of them goes through. This file
//! fills it for a plain folder: each record is a workspace file beside `team.json`, `.lorefile/workspace-<name>`
//! (`workspace-branch-priya.json`, `workspace-publishing.json`, `workspace-suggested-<id>.json`), the names a workspace
//! kept in a bucket saves with its lists (slice B). Nothing else in `crate::structure` reads a path of them.
//!
//! A record is read and written whole, "only if it is still the version I read", so two servers in front of one
//! workspace never both change it: the version a write is given must be the one there now (`None`: no record yet).

use std::path::{Path, PathBuf};

/// Why a write or a remove did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swap {
    /// The record changed since it was read (or is there when it should not be): read it again.
    Moved,
    /// It could not be done, in words.
    Failed(String),
}

impl std::fmt::Display for Swap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Swap::Moved => f.write_str("the record changed while this was saved; look again and try once more"),
            Swap::Failed(e) => f.write_str(e),
        }
    }
}

/// The workspace's records of branches' structure: read whole, written whole if unchanged.
pub trait Records: Send + Sync {
    /// The record's text and its version; `None` when there is none.
    fn read(&self, name: &str) -> Result<Option<(String, String)>, String>;
    /// Write `text` if the record is still at `was` (`None`: there must be none yet). The new version.
    fn write(&self, name: &str, text: &str, was: Option<&str>) -> Result<String, Swap>;
    /// Remove the record if it is still at `was`.
    fn remove(&self, name: &str, was: &str) -> Result<(), Swap>;
    /// The names of the records that start with `prefix`, sorted.
    fn list(&self, prefix: &str) -> Result<Vec<String>, String>;
}

/// The records of a workspace on a plain folder: `workspace-<name>` beside `team.json`, one lock for their writes.
pub struct Folder {
    root: PathBuf,
}

/// What every record's file name starts with: a workspace's own file (slice B saves these with the lists).
pub const PREFIX: &str = "workspace-";

impl Folder {
    pub fn new(root: &Path) -> Folder {
        Folder { root: root.to_path_buf() }
    }

    /// The folder of the records: where `team.json` is (`.lorefile/`, or its successor in the git folder); made
    /// only by a write.
    fn dir(&self) -> Result<PathBuf, String> {
        let d = crate::team::file_of(&self.root).parent().map(Path::to_path_buf).ok_or("the workspace has no folder for its own files")?;
        crate::spaces::no_link(&d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    fn path(&self, name: &str) -> Result<PathBuf, String> {
        if !ok_name(name) {
            return Err(format!("`{}` can't be the name of a record", name));
        }
        Ok(self.dir()?.join(format!("{}{}", PREFIX, name)))
    }
}

/// A record's name: `<what>.json`, `<what>` lower-case letters, digits and `-`, at most 60 of them: exactly the
/// workspace files a bucket saves with its lists (slice B's `bucket::current::workspace_file`); never a path.
pub fn ok_name(name: &str) -> bool {
    let what = name.strip_suffix(".json").unwrap_or("");
    !what.is_empty() && what.len() <= 60 && what.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A text's version: the first 16 hex digits of its SHA-256.
pub fn version_of(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

impl Folder {
    /// On a bucket's working copy the records change only inside a request's save, which takes them into the bucket
    /// (engineering review, B2), as the list of spaces does (`space_list::change`): a write outside one would be put
    /// back by the next refused swap, or leave this server stuck on a file "changed outside Lorefile".
    fn in_a_save(&self) -> Result<(), String> {
        if crate::space_list::in_bucket(&self.root) && !crate::bucket::writing() {
            return Err("the records of a workspace kept in a bucket change only inside a request that saves: send the change to its server".into());
        }
        Ok(())
    }
}

impl Records for Folder {
    fn read(&self, name: &str) -> Result<Option<(String, String)>, String> {
        let p = self.path(name)?;
        match crate::spaces::read_plain(&p) {
            Ok(t) => {
                let v = version_of(&t);
                Ok(Some((t, v)))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{} could not be read: {}", name, e)),
        }
    }

    fn write(&self, name: &str, text: &str, was: Option<&str>) -> Result<String, Swap> {
        self.in_a_save().map_err(Swap::Failed)?;
        let p = self.path(name).map_err(Swap::Failed)?;
        let _one = crate::edit::SpaceLock::take(&self.root, "structure.lock").map_err(Swap::Failed)?;
        let now = self.read(name).map_err(Swap::Failed)?.map(|(_, v)| v);
        if now.as_deref() != was {
            return Err(Swap::Moved);
        }
        let dir = self.dir().map_err(Swap::Failed)?;
        if dir == self.root.join(".lorefile") {
            crate::spaces::lorefile_dir(&self.root).map_err(|e| Swap::Failed(format!("the workspace's .lorefile folder can't be used: {}", e)))?;
        }
        std::fs::create_dir_all(&dir).map_err(|e| Swap::Failed(format!("could not save {}: {}", name, e)))?;
        let tmp = dir.join(format!(".{}{}.{}.tmp", PREFIX, name, std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| Swap::Failed(format!("could not save {}: {}", name, e)))?;
        std::fs::rename(&tmp, &p).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            Swap::Failed(format!("could not save {}: {}", name, e))
        })?;
        Ok(version_of(text))
    }

    fn remove(&self, name: &str, was: &str) -> Result<(), Swap> {
        self.in_a_save().map_err(Swap::Failed)?;
        let p = self.path(name).map_err(Swap::Failed)?;
        let _one = crate::edit::SpaceLock::take(&self.root, "structure.lock").map_err(Swap::Failed)?;
        match self.read(name).map_err(Swap::Failed)? {
            Some((_, v)) if v == was => std::fs::remove_file(&p).map_err(|e| Swap::Failed(format!("could not remove {}: {}", name, e))),
            Some(_) => Err(Swap::Moved),
            None => Ok(()),
        }
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        let dir = self.dir()?;
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("the structure records could not be listed: {}", e)),
        };
        let mut out: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter_map(|n| n.strip_prefix(PREFIX).map(str::to_string)).filter(|n| ok_name(n) && n.starts_with(prefix)).collect();
        out.sort();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_written_only_over_the_version_read() {
        let root = std::env::temp_dir().join(format!("lorefile-structure-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let f = Folder::new(&root);
        assert_eq!(f.read("branch-priya.json").unwrap(), None);
        let v1 = f.write("branch-priya.json", "{\"a\":1}", None).unwrap();
        assert_eq!(f.write("branch-priya.json", "{\"a\":2}", None), Err(Swap::Moved), "there is one already");
        let v2 = f.write("branch-priya.json", "{\"a\":2}", Some(&v1)).unwrap();
        assert_eq!(f.write("branch-priya.json", "{\"a\":3}", Some(&v1)), Err(Swap::Moved), "another server wrote meanwhile");
        assert_eq!(f.read("branch-priya.json").unwrap().unwrap(), ("{\"a\":2}".to_string(), v2.clone()));
        assert_eq!(f.list("branch-").unwrap(), vec!["branch-priya.json".to_string()]);
        assert!(f.write("../team.json", "{}", None).is_err() && f.write("Branch.json", "{}", None).is_err() && f.write("a_b.json", "{}", None).is_err(), "never a path, never an odd name");
        assert!(ok_name(&format!("{}.json", "a".repeat(60))) && !ok_name(&format!("{}.json", "a".repeat(61))), "a bucket's rule: 60 at most");
        assert_eq!(f.remove("branch-priya.json", &v1), Err(Swap::Moved));
        f.remove("branch-priya.json", &v2).unwrap();
        assert!(f.list("").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
