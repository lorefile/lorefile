//! Where `lorefile serve --team-tools` keeps the entries and the log: `.lorefile/team-tools.json` and, beside it, the
//! folder `team-tools-log` with a file for each day (`2027-01-02.jsonl`), by the same rules as `tokens.json` (`signin`).
//! Neither ever holds a key in the clear. A day's file is only ever added to, and deleted whole once it is over.
//!
//! A server with a bucket keeps the entries with the lists of who may come in, and the log as one small file for each call,
//! put there without a save of `current.json`: an outside call never runs inside such a save, and no call waits for one.

use super::{lock, now_ms, LOG_DAYS};
use crate::api::{TeamToolsLists, TeamToolsLog, TeamToolsRecord};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The entries.
pub const NAME: &str = "team-tools.json";
/// The log's folder, beside them.
pub const LOG: &str = "team-tools-log";
const LOCK: &str = "team-tools.lock";
const LOG_LOCK: &str = "team-tools-log.lock";
const VERSION: u32 = 1;
/// The folder of the bucket with a small file for each call.
const CALLS: &str = "team-tools-log/";
/// How a day's file starts once its lines are on their way to the bucket.
const ASIDE: &str = "to-the-bucket-";
/// A page that is opened takes the folder's lines in itself up to so many bytes; more is for the hourly look.
const FEW: u64 = 64 * 1024;
/// Old files taken out of the bucket in one go.
const AT_A_TIME: usize = 500;
const DAY: i64 = 86_400_000;
/// The most lines of a page, over which a log's end is looked through (a call takes 45 seconds at most, and its second line
/// stands after those of calls that began later).
const APART: i64 = 120_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct File {
    version: u32,
    /// What the locked keys are tied to, for as long as the file lasts: never the folder's path, which another computer or
    /// a container changes.
    id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stopped: bool,
    #[serde(default)]
    entries: Vec<Value>,
}

/// The folder's lists, as a bucket keeps them too.
pub trait Shared: Sync {
    /// Read with the bucket's news in the folder, and nobody saving meanwhile.
    fn read(&self, f: &mut dyn FnMut());
    /// Change the folder's lists, and save that in the bucket. Run again when somebody else saved first.
    fn save(&self, f: &mut dyn FnMut()) -> Result<(), String>;
    /// One small file of its own, outside any save: written when it is still `was` (none: when there is none yet).
    fn put(&self, name: &str, bytes: &[u8], was: Option<u64>) -> Result<u64, String>;
    /// The names in a folder of these files, from `after` on, in order.
    fn names(&self, folder: &str, after: &str, most: usize) -> Result<Vec<String>, String>;
    /// What these files hold, without those that are gone.
    fn get(&self, names: &[String]) -> Result<Vec<Vec<u8>>, String>;
    /// Take them out, as far as that works.
    fn drop(&self, names: &[String]);
}

/// A workspace's lists and log in its folder.
pub struct Files<'a> {
    root: &'a Path,
    shared: Option<&'a dyn Shared>,
}

/// Why the file can't be used, in words without the folder.
fn read(root: &Path) -> Result<Option<File>, String> {
    let text = match crate::signin::place(root, NAME, false).read() {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} can't be read ({})", NAME, e.kind())),
    };
    let f: File = serde_json::from_str(&text).map_err(|_| format!("{} isn't what Lorefile wrote", NAME))?;
    if f.version != VERSION {
        return Err(format!("{} is version {}, and this Lorefile reads version {}", NAME, f.version, VERSION));
    }
    if f.id.len() < 16 || !f.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!("{} has no id Lorefile would write", NAME));
    }
    Ok(Some(f))
}

fn write(root: &Path, f: &File) -> Result<(), String> {
    let path = crate::signin::place(root, NAME, true).to_write().map_err(|e| format!("{} can't be saved ({})", NAME, e.kind()))?;
    let text = serde_json::to_string_pretty(f).map_err(|e| e.to_string())? + "\n";
    crate::oauth::write_private(&path, &text).map_err(|e| format!("{} can't be saved ({})", NAME, e.kind()))
}

fn new_file() -> Result<File, String> {
    let id = crate::oauth::random(24).ok_or("the operating system gave no random bytes")?;
    Ok(File { version: VERSION, id: id.chars().filter(char::is_ascii_alphanumeric).collect(), stopped: false, entries: Vec::new() })
}

fn name_of(e: &Value) -> &str {
    e["name"].as_str().unwrap_or_default()
}

/// An entry as the rest of the code reads it. Its version is what it says: a save goes in only over what was read.
fn record(e: &Value) -> TeamToolsRecord {
    let text = e.to_string();
    let print: String = Sha256::digest(text.as_bytes()).iter().take(16).map(|b| format!("{:02x}", b)).collect();
    TeamToolsRecord::new(name_of(e), &text, &print)
}

impl<'a> Files<'a> {
    pub fn new(root: &'a Path, shared: Option<&'a dyn Shared>) -> Files<'a> {
        Files { root, shared }
    }

    fn now(&self) -> Result<Option<File>, String> {
        match self.shared {
            None => read(self.root),
            Some(s) => {
                let mut out = Err("the bucket gave no answer".to_string());
                s.read(&mut || out = read(self.root));
                out
            }
        }
    }

    /// Read the file, change it and save it, with nobody else doing so. `Ok(false)` from `f`: it is left as it is.
    fn change(&self, f: &dyn Fn(&mut File) -> Result<bool, String>) -> Result<bool, String> {
        let once = || -> Result<bool, String> {
            let _held = crate::bucket::list_lock(self.root, LOCK)?;
            let mut file = match read(self.root)? {
                Some(f) => f,
                None => new_file()?,
            };
            let changed = f(&mut file)?;
            if changed {
                write(self.root, &file)?;
            }
            Ok(changed)
        };
        match self.shared {
            None => once(),
            Some(s) => {
                let mut out = Ok(false);
                s.save(&mut || out = once())?;
                out
            }
        }
    }

    /// The log's own folder, beside the entries.
    fn log_folder(&self, making: bool) -> Result<PathBuf, String> {
        let at = crate::signin::place(self.root, NAME, making);
        let path = if making { at.to_write().map_err(|e| format!("{} can't be written ({})", LOG, e.kind()))? } else { at.path };
        Ok(path.with_file_name(LOG))
    }

    /// Add a line about something that began at `at` to that day's file. `lasts`: it is on the disk when this returns.
    fn append(&self, at: i64, line: &str, lasts: bool) -> Result<(), String> {
        let say = |e: std::io::Error| format!("{} can't be written ({})", LOG, e.kind());
        let _held = crate::bucket::list_lock(self.root, LOG_LOCK)?;
        let folder = self.log_folder(true)?;
        let path = folder.join(day_file(at));
        if folder.is_symlink() || path.is_symlink() {
            return Err(format!("{} is a link, and Lorefile writes nothing through one", LOG));
        }
        if !folder.is_dir() {
            let mut how = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut how, 0o700);
            how.create(&folder).map_err(say)?;
        }
        if first_today(&folder) {
            old_days_go(&folder);
        }
        let mut how = std::fs::OpenOptions::new();
        how.create(true).read(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        let mut f = how.open(&path).map_err(say)?;
        // a line that was cut off (a full disk, a computer that went off) stays one of its own: this one never joins it
        let mut last = [b'\n'];
        if f.seek(std::io::SeekFrom::End(0)).map_err(say)? > 0 {
            f.seek(std::io::SeekFrom::End(-1)).and_then(|_| f.read_exact(&mut last)).map_err(say)?;
        }
        let whole = format!("{}{}\n", if last == [b'\n'] { "" } else { "\n" }, line);
        f.write_all(whole.as_bytes()).map_err(say)?;
        if lasts {
            f.sync_data().map_err(say)?;
        }
        Ok(())
    }

    /// What is over goes, and on a server with a bucket what was written in its folder goes in there: as the server starts,
    /// and every hour (`serve_team_tools::log_timer`), on no caller's time. True: there is more of it, so come back soon.
    pub fn sweep(&self) -> bool {
        let Some(s) = self.shared else {
            if let Ok(folder) = self.log_folder(false) {
                old_days_go(&folder);
            }
            return false;
        };
        let _ = self.take_in(s, u64::MAX);
        let after = format!("{}{}", CALLS, upside_down(oldest() - 1));
        let old = s.names(CALLS, &after, AT_A_TIME).unwrap_or_default();
        if old.is_empty() {
            return false;
        }
        s.drop(&old);
        // (a bucket that lets none go is asked again in an hour, not at once)
        old.len() == AT_A_TIME && s.names(CALLS, &after, 1).is_ok_and(|now| now.first().is_some_and(|n| *n != old[0]))
    }

    /// `lorefile token` and `lorefile team`, run on the folder of a server with a bucket, write their lines in the folder:
    /// each becomes a small file of the bucket, where the page reads the log. `most`: nothing is done when there are more
    /// bytes than that. A line already there (the server was stopped halfway) counts as taken in. Of a file with one that
    /// isn't taken, every line stays for the next time.
    fn take_in(&self, s: &dyn Shared, most: u64) -> Result<(), String> {
        let folder = self.log_folder(false)?;
        let files = || -> Vec<(String, PathBuf, u64)> {
            let all = std::fs::read_dir(&folder).into_iter().flatten().filter_map(|e| e.ok()).filter(|e| e.file_type().is_ok_and(|t| t.is_file()));
            all.map(|e| (e.file_name().to_string_lossy().to_string(), e.path(), e.metadata().map(|m| m.len()).unwrap_or(0))).filter(|(n, _, _)| n.ends_with(".jsonl")).collect()
        };
        if folder.is_symlink() || files().iter().map(|(_, _, n)| n).sum::<u64>() > most {
            return Ok(());
        }
        if files().iter().any(|(n, _, _)| day_of(n).is_some()) {
            // put aside first, so that nobody who adds a line waits for the bucket
            let _held = crate::bucket::list_lock(self.root, LOG_LOCK)?;
            for (_, path, _) in files().iter().filter(|(n, _, _)| day_of(n).is_some()) {
                std::fs::rename(path, folder.join(format!("{}{}.jsonl", ASIDE, new_id()?))).map_err(|e| e.to_string())?;
            }
        }
        for (_, path, _) in files().iter().filter(|(n, _, _)| n.starts_with(ASIDE)) {
            let mut seen = HashSet::new();
            let mut lines = FromEnd::open(path).map_err(|e| e.to_string())?;
            for line in lines.by_ref() {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let (Some(at), Some(call)) = (v["at"].as_i64().filter(|at| *at >= oldest()), v["call"].as_str()) else { continue };
                if call.is_empty() || !call.bytes().all(|b| b.is_ascii_alphanumeric()) || !seen.insert(call.to_string()) {
                    continue;
                }
                let name = name_of_call(at, call);
                if let Err(why) = s.put(&name, line.as_bytes(), None) {
                    // one that is seen there, and no other, counts: the file goes only once every line of it is in the bucket
                    if !s.get(&[name]).is_ok_and(|there| !there.is_empty()) {
                        return Err(why);
                    }
                }
            }
            if let Some(why) = lines.broke {
                return Err(why);
            }
            let _ = std::fs::remove_file(path);
        }
        Ok(())
    }
}

/// The days each log was last looked through for files that are over.
static TIDIED: Mutex<Option<HashMap<PathBuf, i64>>> = Mutex::new(None);

/// Whether this is the first time today for `what`.
fn first_today(what: &Path) -> bool {
    let day = now_ms() / DAY;
    lock(&TIDIED).get_or_insert_with(HashMap::new).insert(what.to_path_buf(), day) != Some(day)
}

/// The oldest moment whose lines are kept.
fn oldest() -> i64 {
    now_ms() - LOG_DAYS * DAY
}

/// The file of the day `at` is in, in UTC: `2027-01-02.jsonl`.
fn day_file(at: i64) -> String {
    format!("{}.jsonl", chrono::DateTime::from_timestamp_millis(at).unwrap_or_default().format("%Y-%m-%d"))
}

/// The day a file of the log is for.
fn day_of(name: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(name.strip_suffix(".jsonl")?, "%Y-%m-%d").ok()
}

/// Delete the files of days that are over. One that can't be stays: the page shows nothing that old, and it is tried again.
fn old_days_go(folder: &Path) {
    let first = chrono::DateTime::from_timestamp_millis(oldest()).unwrap_or_default().date_naive();
    for (day, path) in days(folder) {
        if day < first {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The log's files with their days, the newest first.
fn days(folder: &Path) -> Vec<(chrono::NaiveDate, PathBuf)> {
    let mut all: Vec<(chrono::NaiveDate, PathBuf)> = std::fs::read_dir(folder).into_iter().flatten().filter_map(|e| e.ok()).filter_map(|e| Some((day_of(&e.file_name().to_string_lossy())?, e.path()))).collect();
    all.sort_by(|a, b| b.cmp(a));
    all
}

/// The file's whole lines, from its end.
struct FromEnd {
    file: std::fs::File,
    at: u64,
    /// The start of a line whose rest is further up.
    part: Vec<u8>,
    lines: Vec<String>,
    /// Why what is further up couldn't be read.
    broke: Option<String>,
}

impl FromEnd {
    fn open(path: &Path) -> std::io::Result<FromEnd> {
        let mut file = std::fs::File::open(path)?;
        let at = file.seek(std::io::SeekFrom::End(0))?;
        Ok(FromEnd { file, at, part: Vec::new(), lines: Vec::new(), broke: None })
    }
}

impl Iterator for FromEnd {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        while self.lines.is_empty() {
            if self.at == 0 {
                let last = std::mem::take(&mut self.part);
                return (!last.is_empty()).then(|| String::from_utf8_lossy(&last).into_owned());
            }
            let n = self.at.min(64 * 1024);
            self.at -= n;
            let mut block = vec![0u8; n as usize];
            if let Err(e) = self.file.seek(std::io::SeekFrom::Start(self.at)).and_then(|_| self.file.read_exact(&mut block)) {
                (self.broke, self.at) = (Some(e.to_string()), 0);
                self.part.clear();
                return None;
            }
            block.append(&mut self.part);
            let first = match block.iter().position(|b| *b == b'\n') {
                Some(i) => i,
                None => {
                    self.part = block;
                    continue;
                }
            };
            self.lines = String::from_utf8_lossy(&block[first + 1..]).lines().map(str::to_string).filter(|l| !l.is_empty()).collect();
            block.truncate(first);
            self.part = block;
        }
        self.lines.pop()
    }
}

/// What a line's second writing is joined to its first by.
fn with_call(line: &str, id: &str) -> Result<String, String> {
    let mut v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    v["call"] = json!(id);
    Ok(v.to_string())
}

fn new_id() -> Result<String, String> {
    let r = crate::oauth::random(12).ok_or("the operating system gave no random bytes")?;
    Ok(r.chars().filter(char::is_ascii_alphanumeric).take(12).collect())
}

/// The small file of a call in the bucket.
fn name_of_call(at: i64, call: &str) -> String {
    format!("{}{}-{}.json", CALLS, upside_down(at), call)
}

/// The newest first in a list by name.
fn upside_down(at: i64) -> String {
    format!("{:015}", 999_999_999_999_999i64 - at.clamp(0, 999_999_999_999_999))
}

impl TeamToolsLists for Files<'_> {
    fn all(&self, _workspace: &str) -> Result<Vec<TeamToolsRecord>, String> {
        Ok(self.now()?.map(|f| f.entries.iter().map(record).collect()).unwrap_or_default())
    }

    fn one(&self, _workspace: &str, name: &str) -> Result<Option<TeamToolsRecord>, String> {
        Ok(self.now()?.and_then(|f| f.entries.iter().find(|e| name_of(e) == name).map(record)))
    }

    fn save(&self, _workspace: &str, name: &str, text: Option<&str>, version: Option<&str>) -> Result<bool, String> {
        let new: Option<Value> = text.map(serde_json::from_str).transpose().map_err(|e| e.to_string())?;
        self.change(&|f| {
            let at = f.entries.iter().position(|e| name_of(e) == name);
            if at.map(|i| record(&f.entries[i]).version).as_deref() != version {
                return Ok(false);
            }
            match (&new, at) {
                (Some(e), Some(i)) => f.entries[i] = e.clone(),
                (Some(e), None) => f.entries.push(e.clone()),
                (None, Some(i)) => drop(f.entries.remove(i)),
                (None, None) => return Ok(false),
            }
            Ok(true)
        })
    }

    fn stopped(&self, _workspace: &str) -> Result<bool, String> {
        Ok(self.now()?.is_some_and(|f| f.stopped))
    }

    fn stop(&self, _workspace: &str, stopped: bool) -> Result<(), String> {
        self.change(&|f| {
            let was = std::mem::replace(&mut f.stopped, stopped);
            Ok(was != stopped)
        })
        .map(|_| ())
    }

    /// Made with the file, and never changed.
    fn id(&self, _workspace: &str) -> Result<String, String> {
        if let Some(f) = self.now()? {
            return Ok(f.id);
        }
        self.change(&|f| Ok(f.entries.is_empty()))?;
        self.now()?.map(|f| f.id).ok_or_else(|| format!("{} can't be made", NAME))
    }
}

impl TeamToolsLog for Files<'_> {
    fn start(&self, _workspace: &str, at: i64, line: &str) -> Result<String, String> {
        let id = new_id()?;
        let line = with_call(line, &id)?;
        match self.shared {
            None => self.append(at, &line, true).map(|_| id),
            Some(s) => {
                let name = name_of_call(at, &id);
                let now = s.put(&name, line.as_bytes(), None)?;
                Ok(format!("{} {}", now, name))
            }
        }
    }

    fn end(&self, _workspace: &str, id: &str, at: i64, line: &str) -> Result<(), String> {
        match self.shared {
            // (in the file of the day it began, beside its first line)
            None => self.append(at, &with_call(line, id)?, false),
            Some(s) => {
                let (now, name) = id.split_once(' ').and_then(|(g, n)| Some((g.parse().ok()?, n))).ok_or("no such line")?;
                let call = name.rsplit_once('-').map(|(_, c)| c.trim_end_matches(".json")).unwrap_or_default();
                s.put(name, with_call(line, call)?.as_bytes(), Some(now)).map(|_| ())
            }
        }
    }

    fn latest(&self, _workspace: &str, below: Option<i64>, most: usize) -> Result<Vec<String>, String> {
        let mut out: Vec<(i64, String)> = Vec::new();
        let mut take = |line: String, seen: &mut HashSet<String>| -> Option<i64> {
            let v: Value = serde_json::from_str(&line).ok()?;
            let at = v["at"].as_i64()?;
            let call = v["call"].as_str().unwrap_or_default().to_string();
            // (the second writing of a line comes first, from the end)
            if (call.is_empty() || seen.insert(call)) && below.is_none_or(|b| at < b) {
                out.push((at, line));
            }
            Some(at)
        };
        let mut seen = HashSet::new();
        match self.shared {
            Some(s) => {
                if below.is_none() {
                    let _ = self.take_in(s, FEW);
                }
                let after = below.map(|b| upside_down(b - 1)).unwrap_or_default();
                let names = s.names(CALLS, &format!("{}{}", CALLS, after), most)?;
                for bytes in s.get(&names)? {
                    take(String::from_utf8_lossy(&bytes).into_owned(), &mut seen);
                }
            }
            None => {
                let (mut had, mut newest_enough) = (0usize, i64::MIN);
                let last = below.map(|b| chrono::DateTime::from_timestamp_millis(b - 1).unwrap_or_default().date_naive());
                for (_, path) in days(&self.log_folder(false)?).into_iter().filter(|(day, _)| last.is_none_or(|l| *day <= l)) {
                    // (a day before this one has only what began earlier)
                    if had >= most {
                        break;
                    }
                    let lines = match FromEnd::open(&path) {
                        Ok(l) => l,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(e) => return Err(format!("{} can't be read ({})", LOG, e.kind())),
                    };
                    for line in lines {
                        let Some(at) = take(line, &mut seen) else { continue };
                        if below.is_none_or(|b| at < b) {
                            had += 1;
                            if had == most {
                                newest_enough = at;
                            }
                        }
                        // enough, and nothing further up can have begun later than what is there
                        if had >= most && at < newest_enough.saturating_sub(APART) {
                            break;
                        }
                    }
                }
            }
        }
        out.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        out.truncate(most);
        Ok(out.into_iter().map(|(_, l)| l).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-team-tools-files-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_save_goes_in_only_over_what_was_read() {
        let d = folder("save");
        let f = Files::new(&d, None);
        assert_eq!((f.all("").unwrap().len(), f.stopped("").unwrap()), (0, false));
        assert!(!d.join(".lorefile").exists(), "reading makes nothing");
        let id = f.id("").unwrap();
        assert!(id.len() >= 16 && f.id("").unwrap() == id, "{}", id);
        assert!(f.save("", "qa", Some(r#"{"name":"qa","n":1}"#), None).unwrap());
        assert!(!f.save("", "qa", Some(r#"{"name":"qa","n":2}"#), None).unwrap(), "there is one");
        let one = f.one("", "qa").unwrap().unwrap();
        assert!(!f.save("", "qa", Some(r#"{"name":"qa","n":3}"#), Some("0")).unwrap());
        assert!(f.save("", "qa", Some(r#"{"name":"qa","n":4}"#), Some(&one.version)).unwrap());
        assert!(!f.save("", "qa", None, Some(&one.version)).unwrap(), "it was read before");
        f.stop("", true).unwrap();
        assert!(f.stopped("").unwrap() && f.id("").unwrap() == id);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join(".lorefile").join(NAME)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let now = f.one("", "qa").unwrap().unwrap();
        assert!(f.save("", "qa", None, Some(&now.version)).unwrap() && f.one("", "qa").unwrap().is_none());
        // one of a later version, or that isn't Lorefile's, gives nobody anything and is never written over
        for odd in [r#"{"version":2,"id":"aaaaaaaaaaaaaaaaaaaa","entries":[]}"#, "{", "", r#"{"version":1,"id":"x","entries":[]}"#] {
            std::fs::write(d.join(".lorefile").join(NAME), odd).unwrap();
            assert!(f.all("").is_err() && f.stopped("").is_err() && f.save("", "qa", Some(r#"{"name":"qa"}"#), None).is_err() && f.stop("", true).is_err(), "{}", odd);
            assert_eq!(std::fs::read_to_string(d.join(".lorefile").join(NAME)).unwrap(), odd);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn saves_at_once_are_all_kept() {
        let d = folder("once");
        std::thread::scope(|s| {
            for n in 0..8 {
                let d = &d;
                s.spawn(move || {
                    let name = format!("mcp-{}", n);
                    assert!(Files::new(d, None).save("", &name, Some(&json!({ "name": name }).to_string()), None).unwrap());
                });
            }
        });
        assert_eq!(Files::new(&d, None).all("").unwrap().len(), 8);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_log_gives_each_call_once_and_the_newest_first() {
        let d = folder("log");
        let f = Files::new(&d, None);
        assert!(f.latest("", None, 10).unwrap().is_empty());
        let t = now_ms();
        let line = |at: i64, ended: &str| json!({ "at": at, "ended": ended }).to_string();
        // the first is still going on when the others are over
        let slow = f.start("", t - 50_000, &line(t - 50_000, "started")).unwrap();
        for n in 0..300 {
            let at = t - 40_000 + n;
            let id = f.start("", at, &line(at, "started")).unwrap();
            f.end("", &id, at, &line(at, "went through")).unwrap();
        }
        f.end("", &slow, t - 50_000, &line(t - 50_000, "timed out")).unwrap();
        let read = |below, most| f.latest("", below, most).unwrap().iter().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>();
        let first = read(None, 100);
        assert_eq!((first.len(), first[0]["at"].as_i64(), first[99]["at"].as_i64()), (100, Some(t - 40_000 + 299), Some(t - 40_000 + 200)));
        assert!(first.iter().all(|l| l["ended"] == "went through"));
        let rest = read(Some(t - 40_000 + 200), 1000);
        assert_eq!((rest.len(), rest[200]["at"].as_i64(), &rest[200]["ended"]), (201, Some(t - 50_000), &json!("timed out")));
        // a call nobody ended stays as it was started
        f.start("", t, &line(t, "started")).unwrap();
        assert_eq!(read(None, 1)[0]["ended"], "started");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (log, mode) = (d.join(".lorefile").join(LOG), |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777);
            assert_eq!((mode(&log), mode(&log.join(day_file(t)))), (0o700, 0o600));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A file for each day, the whole file gone once it is over, and nothing in the others read or written for it.
    #[test]
    fn each_day_has_its_file_and_a_day_over_ninety_goes_whole() {
        let d = folder("days");
        let log = d.join(".lorefile").join(LOG);
        std::fs::create_dir_all(&log).unwrap();
        let now = now_ms();
        let line = |at: i64, who: &str| json!({ "at": at, "who": who }).to_string();
        let (old, kept) = (log.join(day_file(now - 92 * DAY)), log.join(day_file(now - 89 * DAY)));
        std::fs::write(&old, line(now - 92 * DAY, "Priya") + "\n").unwrap();
        std::fs::write(&kept, line(now - 89 * DAY, "Sam") + "\nnot a line\n").unwrap();
        std::fs::write(log.join("notes.txt"), "mine").unwrap();
        let f = Files::new(&d, None);
        // one that began just before midnight ends in the file of the day it began
        let late = now - now % DAY - 1;
        let id = f.start("", late, &line(late, "Lena")).unwrap();
        f.end("", &id, late, &json!({ "at": late, "who": "Lena", "ended": "went through" }).to_string()).unwrap();
        f.start("", now, &line(now, "Omar")).unwrap();
        assert!(!old.exists() && log.join("notes.txt").exists());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), line(now - 89 * DAY, "Sam") + "\nnot a line\n", "a day's file is never written again");
        assert_eq!(std::fs::read_to_string(log.join(day_file(late))).unwrap().lines().count(), 2);
        let who = |below| f.latest("", below, 10).unwrap().iter().map(|l| serde_json::from_str::<Value>(l).unwrap()["who"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!((who(None), who(Some(now)), who(Some(late))), (vec!["Omar".into(), "Lena".into(), "Sam".into()], vec!["Lena".into(), "Sam".into()], vec!["Sam".to_string()]));
        // what nobody adds to is swept all the same
        std::fs::write(&old, "x\n").unwrap();
        assert!(!f.sweep() && !old.exists() && kept.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A line that was cut off swallows nothing: the next starts on a line of its own.
    #[test]
    fn a_line_that_was_cut_off_takes_no_other_with_it() {
        let d = folder("torn");
        let f = Files::new(&d, None);
        let now = now_ms();
        f.start("", now - 2, &json!({ "at": now - 2, "who": "Priya" }).to_string()).unwrap();
        let path = d.join(".lorefile").join(LOG).join(day_file(now));
        let whole = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::write(&path, whole + "{\"at\":17672").unwrap();
        f.start("", now, &json!({ "at": now, "who": "Sam" }).to_string()).unwrap();
        let lines = f.latest("", None, 10).unwrap();
        assert!(lines.len() == 2 && lines[0].contains("Sam") && lines[1].contains("Priya"), "{:?}", lines);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A stand-in for the bucket's small files: their bytes by name, and whether it says 503 to everything.
    #[derive(Default)]
    struct Small(Mutex<std::collections::BTreeMap<String, Vec<u8>>>, std::sync::atomic::AtomicBool);

    impl Small {
        fn down(&self, now: bool) {
            self.1.store(now, std::sync::atomic::Ordering::SeqCst);
        }
        fn up(&self) -> Result<(), String> {
            if self.1.load(std::sync::atomic::Ordering::SeqCst) { Err("503".into()) } else { Ok(()) }
        }
    }

    impl Shared for Small {
        fn read(&self, f: &mut dyn FnMut()) {
            f()
        }
        fn save(&self, f: &mut dyn FnMut()) -> Result<(), String> {
            f();
            Ok(())
        }
        fn put(&self, name: &str, bytes: &[u8], was: Option<u64>) -> Result<u64, String> {
            self.up()?;
            let mut all = lock(&self.0);
            if was.is_none() && all.contains_key(name) {
                return Err("somebody else's".into());
            }
            all.insert(name.to_string(), bytes.to_vec());
            Ok(1)
        }
        fn names(&self, folder: &str, after: &str, most: usize) -> Result<Vec<String>, String> {
            Ok(lock(&self.0).keys().filter(|n| n.starts_with(folder) && n.as_str() >= after).take(most).cloned().collect())
        }
        fn get(&self, names: &[String]) -> Result<Vec<Vec<u8>>, String> {
            self.up()?;
            Ok(names.iter().filter_map(|n| lock(&self.0).get(n).cloned()).collect())
        }
        fn drop(&self, names: &[String]) {
            lock(&self.0).retain(|n, _| !names.contains(n));
        }
    }

    /// More than one go's worth of old calls: each go takes some, and says there is more until none is left.
    #[test]
    fn old_calls_leave_the_bucket_until_none_is_left() {
        let (d, s) = (folder("bucket-old"), Small::default());
        let now = now_ms();
        for n in 0..1_203 {
            s.put(&name_of_call(now - 91 * DAY - n, "a"), b"{}", None).unwrap();
        }
        s.put(&name_of_call(now - 89 * DAY, "b"), b"{}", None).unwrap();
        let f = Files::new(&d, Some(&s));
        let more = [f.sweep(), f.sweep(), f.sweep(), f.sweep()];
        assert_eq!((more, lock(&s.0).len()), ([true, true, false, false], 1));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The command line on the folder of a server with a bucket: its lines are in the log everybody reads.
    #[test]
    fn what_the_command_line_wrote_in_the_folder_goes_to_the_bucket() {
        let (d, s) = (folder("bucket-cli"), Small::default());
        let now = now_ms();
        let here = Files::new(&d, None);
        let id = here.start("", now - 5, &json!({ "at": now - 5, "who": "the owner via CLI", "did": "made a key" }).to_string()).unwrap();
        let call = here.start("", now - 4, &json!({ "at": now - 4, "who": "Priya", "ended": "started" }).to_string()).unwrap();
        here.end("", &call, now - 4, &json!({ "at": now - 4, "who": "Priya", "ended": "went through" }).to_string()).unwrap();
        // one of them is there already: the server was stopped halfway
        s.put(&name_of_call(now - 5, &id), b"{\"at\":1,\"who\":\"the owner via CLI\"}", None).unwrap();
        let both = Files::new(&d, Some(&s));
        both.start("", now, &json!({ "at": now, "who": "Sam" }).to_string()).unwrap();
        let lines = both.latest("", None, 10).unwrap();
        assert!(lines.len() == 3 && lines[0].contains("Sam") && lines.iter().filter(|l| l.contains("Priya")).all(|l| l.contains("went through")), "{:?}", lines);
        assert_eq!(std::fs::read_dir(d.join(".lorefile").join(LOG)).unwrap().count(), 0, "they are in one place");
        assert_eq!(both.latest("", None, 10).unwrap().len(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A bucket that answers nothing for a while: what the command line wrote waits in the folder, all of it, and is there once.
    #[test]
    fn what_the_bucket_doesnt_take_stays_in_the_folder() {
        let (d, s) = (folder("bucket-down"), Small::default());
        let now = now_ms();
        let here = Files::new(&d, None);
        for n in 0..3 {
            here.start("", now - n, &json!({ "at": now - n, "who": "the owner via CLI", "did": format!("made key {}", n) }).to_string()).unwrap();
        }
        let left = || std::fs::read_dir(d.join(".lorefile").join(LOG)).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap().lines().count()).sum::<usize>();
        let both = Files::new(&d, Some(&s));
        s.down(true);
        for _ in 0..2 {
            both.sweep();
            assert_eq!(left(), 3, "nothing is taken for saved");
        }
        s.down(false);
        both.sweep();
        assert_eq!((left(), both.latest("", None, 10).unwrap().len()), (0, 3));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The newest first, as a bucket lists names.
    #[test]
    fn a_later_call_has_an_earlier_name() {
        assert!(upside_down(2_000) < upside_down(1_999) && upside_down(now_ms()).len() == 15);
    }
}
