//! What AIs read (specs/2026-12-16-usage-and-flags.md, Part 1, experimental): a server counts which definitions a
//! connected AI asks for by name, so a person sees "AIs read this 14 times this week" on a definition, and Needs you
//! asks "still needed?" once about the ones no AI has read in 30 days.
//!
//! The counts are one small file beside the history, `.lorefile/usage.json`: a definition's kind and name, a count
//! per day for 35 days, the last day and a running total. Never a row, never what an AI sent (a search's words come
//! from the user's question), never who asked (no person, no AI app, no token, no address), never the time of day.
//! Not in git, not in the YAML (format 5 stays as it is), not pushed by Share, not in the one-file export. A bucket
//! carries it by a plain name, and two servers' copies are lined up by adding (`add_up`), never "the later wins".
//!
//! Counting is done by the server, from its own answers after the private guard (`mcp::Server::count_use`): only a
//! connected AI's calls over `/mcp` (never the page, the command line, stdio or the library's own calls), never an
//! error, never a private definition and never one that is only on a person's branch. Counts are kept in memory and
//! written at most every 10 minutes (`SAVE_EVERY`), with a save the server makes anyway, and when the space closes:
//! a server that is killed loses at most 10 minutes of them. They are a guide, not an audit log. Nothing ranks by
//! them: `search` scores words only (decision 8).

use crate::ontology::{Listed, Ontology};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The file, under `.lorefile/`.
pub const FILE: &str = "usage.json";
/// The layout of the file this Lorefile reads and writes.
const LAYOUT: u32 = 1;
/// How many days of daily counts are kept; older days are dropped when the file is written, `last` and `total` stay.
pub const DAYS_KEPT: i64 = 35;
/// Counts wait in memory at most this long before they are written.
pub const SAVE_EVERY: Duration = Duration::from_secs(600);
/// "Keep" stops Needs you asking about a definition for this many days.
pub const KEEP_DAYS: i64 = 90;
/// What "no AI has read this" looks back over, and how long counting must have been on before Needs you asks.
pub const QUIET_DAYS: i64 = 30;
/// How many reads by name, in the last `QUIET_DAYS` days, before Needs you asks: a space nobody uses yet has nothing to
/// learn from.
pub const READS_BEFORE_ASKING: u64 = 20;
/// The page shows no "AIs read this" line in counting's first days.
pub const LINES_AFTER: i64 = 7;
/// The most definitions one file names: past it, a new name is not counted (a space of 2,000 definitions, all read,
/// keeps under 1 MB).
const MOST_NAMES: usize = 20_000;
/// The longest name counted.
const LONGEST_NAME: usize = 200;

/// The definitions counted, in a key's words (`entity:Partner`): every kind a page of its own shows, but an area.
pub const KINDS: [Listed; 8] = [Listed::Entity, Listed::Link, Listed::Guardrail, Listed::Action, Listed::Metric, Listed::Function, Listed::Source, Listed::Word];

/// What the page says on a private definition.
pub const PRIVATE_WORDS: &str = "Private: reads are not counted.";
/// What Settings says counting keeps.
pub const KEEPS: &str = "Names of definitions and a count per day. Never rows, never the question, never who asked.";

fn yes() -> bool {
    true
}

fn layout() -> u32 {
    LAYOUT
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One definition's counts, or the space's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The last day it was read, `2026-12-16` (UTC); empty while it was only shown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last: String,
    /// Every read since counting began.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub total: u64,
    /// The reads of each day, the last `DAYS_KEPT` days.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub days: BTreeMap<String, u64>,
    /// How often it came back in a list (`search`, `list`, `neighbors`, `path`, a rule `constraints_for` returned):
    /// never a read, and nothing else uses it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub shown: u64,
    /// The day counting first saw it on main (0.4.23 review): how old a definition nobody graded is at least. Every
    /// definition main has is noted once a day, with the first count of the day.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub first: String,
}

impl Entry {
    fn is_empty(&self) -> bool {
        self.last.is_empty() && self.total == 0 && self.days.is_empty() && self.shown == 0 && self.first.is_empty()
    }

    /// The reads of the `n` days up to `today`, today included.
    pub fn within(&self, today: NaiveDate, n: i64) -> u64 {
        self.days.iter().filter(|(d, _)| day(d).is_some_and(|d| d <= today && (today - d).num_days() < n)).fold(0u64, |a, (_, c)| a.saturating_add(*c))
    }
}

/// `.lorefile/usage.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    #[serde(default = "layout")]
    pub v: u32,
    /// The space's own switch (Settings › Count what AIs read): off, nothing is counted and no count is kept.
    #[serde(default = "yes")]
    pub counting: bool,
    /// The day counting began, empty before the first count.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub since: String,
    /// How often AIs asked this space anything that counts, `summary` included.
    #[serde(default, skip_serializing_if = "Entry::is_empty")]
    pub space: Entry,
    /// Each definition's counts, by `kind:name`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub read: BTreeMap<String, Entry>,
    /// The definitions a person said to keep, each with the day Needs you may ask about it again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keep: BTreeMap<String, String>,
}

impl Default for Counts {
    fn default() -> Counts {
        Counts { v: LAYOUT, counting: true, since: String::new(), space: Entry::default(), read: BTreeMap::new(), keep: BTreeMap::new() }
    }
}

/// A day as the file writes it.
pub fn day(s: &str) -> Option<NaiveDate> {
    (s.len() == 10).then(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()).flatten()
}

fn day_text(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Today, as the file counts days: UTC, so two servers in two places count one day.
pub fn today() -> NaiveDate {
    chrono::Utc::now().date_naive()
}

/// Whether `key` is one this Lorefile counts: `kind:name`, a kind of `KINDS`, a name of at most `LONGEST_NAME`
/// characters with no control character.
pub fn key_ok(key: &str) -> bool {
    let Some((k, n)) = key.split_once(':') else { return false };
    KINDS.iter().any(|x| x.word() == k) && !n.trim().is_empty() && n.chars().count() <= LONGEST_NAME && !n.chars().any(char::is_control)
}

/// The key of a definition.
pub fn key(kind: Listed, name: &str) -> String {
    format!("{}:{}", kind.word(), name)
}

impl Counts {
    /// Read from the file's bytes: what can't be read is left out, never an error (a later Lorefile's file, of
    /// another layout, reads as `None`). Keys and days that aren't Lorefile's are dropped.
    pub fn from_bytes(bytes: &[u8]) -> Option<Counts> {
        let mut c: Counts = serde_json::from_slice(bytes).ok()?;
        if c.v != LAYOUT {
            return None;
        }
        let days_ok = |e: &mut Entry| {
            e.days.retain(|d, _| day(d).is_some());
            if day(&e.first).is_none() {
                e.first.clear();
            }
        };
        c.read.retain(|k, _| key_ok(k));
        while c.read.len() > MOST_NAMES {
            let last = c.read.keys().next_back().cloned().unwrap_or_default();
            c.read.remove(&last);
        }
        c.read.values_mut().for_each(days_ok);
        days_ok(&mut c.space);
        c.keep.retain(|k, d| key_ok(k) && day(d).is_some());
        if day(&c.since).is_none() {
            c.since.clear();
        }
        Some(c)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).map(|b| [b, b"\n".to_vec()].concat()).unwrap_or_default()
    }

    /// Off: nothing counted, no count kept.
    fn off() -> Counts {
        Counts { counting: false, ..Counts::default() }
    }

    /// Days past `DAYS_KEPT`, and keeps that ran out, dropped.
    fn trim(&mut self, today: NaiveDate) {
        let old = |d: &String| day(d).is_none_or(|d| (today - d).num_days() >= DAYS_KEPT);
        for e in self.read.values_mut().chain(std::iter::once(&mut self.space)) {
            e.days.retain(|d, _| !old(d));
        }
        self.keep.retain(|_, until| day(until).is_some_and(|u| u > today));
    }

    /// How many days counting has been on, `today` included.
    pub fn days_on(&self, today: NaiveDate) -> i64 {
        day(&self.since).map(|s| (today - s).num_days() + 1).unwrap_or(0).max(0)
    }

    /// Every read by name in the last `n` days.
    pub fn reads_within(&self, today: NaiveDate, n: i64) -> u64 {
        self.read.values().fold(0u64, |a, e| a.saturating_add(e.within(today, n)))
    }

    /// Whether counting has noted the definitions main has (`Entry::first`): then one with no note is newer than
    /// the last note.
    fn noted(&self) -> bool {
        self.read.values().any(|e| !e.first.is_empty())
    }

    /// The counts waiting in memory, added.
    fn add(&mut self, p: &Pending) {
        let put = |e: &mut Entry, d: &str, n: u64| {
            let x = e.days.entry(d.to_string()).or_insert(0);
            *x = x.saturating_add(n);
            e.total = e.total.saturating_add(n);
            if e.last.as_str() < d {
                e.last = d.to_string();
            }
        };
        for ((d, k), n) in &p.reads {
            if self.read.contains_key(k) || self.read.len() < MOST_NAMES {
                put(self.read.entry(k.clone()).or_default(), d, *n);
            }
        }
        for (k, n) in &p.shown {
            if self.read.contains_key(k) || self.read.len() < MOST_NAMES {
                let e = self.read.entry(k.clone()).or_default();
                e.shown = e.shown.saturating_add(*n);
            }
        }
        for (k, d) in &p.seen {
            if self.read.contains_key(k) || self.read.len() < MOST_NAMES {
                let e = self.read.entry(k.clone()).or_default();
                if e.first.is_empty() || e.first.as_str() > d.as_str() {
                    e.first = d.clone();
                }
            }
        }
        for (d, n) in &p.space {
            put(&mut self.space, d, *n);
        }
        if self.since.is_empty() {
            self.since = p.first.clone().unwrap_or_default();
        }
    }
}

// --- two servers' copies, lined up by adding (a bucket, #110) ----------------------------------------------------

/// `usage.json` changed here and in the bucket since `base`: both. Counts add up (`theirs + (ours − base)`, never
/// less than theirs), the last day and a keep take the later one, and a switch one side turned is turned. A file
/// that can't be read is the bucket's, as `bucket::current::line_up` has it.
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub fn add_up(base: &[u8], ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    let (Some(o), Some(t)) = (Counts::from_bytes(ours), Counts::from_bytes(theirs)) else { return theirs.to_vec() };
    let b = Counts::from_bytes(base);
    let counting = match &b {
        Some(b) if o.counting != b.counting => o.counting,
        Some(_) => t.counting,
        // nothing to compare with: an off on either side wins
        None => o.counting && t.counting,
    };
    if !counting {
        return Counts::off().to_bytes();
    }
    let none = Entry::default();
    let add = |b: &Entry, o: &Entry, t: &Entry| -> Entry {
        let more = |o: u64, b: u64, t: u64| t.saturating_add(o.saturating_sub(b));
        let mut days = t.days.clone();
        for (d, n) in &o.days {
            let x = more(*n, b.days.get(d).copied().unwrap_or(0), t.days.get(d).copied().unwrap_or(0));
            days.insert(d.clone(), x);
        }
        let first = [&o.first, &t.first].into_iter().filter(|f| !f.is_empty()).min().cloned().unwrap_or_default();
        Entry { last: o.last.clone().max(t.last.clone()), total: more(o.total, b.total, t.total), days, shown: more(o.shown, b.shown, t.shown), first }
    };
    let bb = b.clone().unwrap_or_default();
    let since = {
        let (bs, os, ts) = (&bb.since, &o.since, &t.since);
        if os != bs && ts == bs {
            os.clone()
        } else if ts != bs && os == bs {
            ts.clone()
        } else {
            [os, ts].into_iter().filter(|s| !s.is_empty()).min().cloned().unwrap_or_default()
        }
    };
    let mut read = BTreeMap::new();
    for k in t.read.keys().chain(o.read.keys()) {
        if read.contains_key(k) {
            continue;
        }
        let e = add(bb.read.get(k).unwrap_or(&none), o.read.get(k).unwrap_or(&none), t.read.get(k).unwrap_or(&none));
        read.insert(k.clone(), e);
    }
    let mut keep = t.keep.clone();
    for (k, d) in &o.keep {
        if keep.get(k).is_none_or(|x| x < d) {
            keep.insert(k.clone(), d.clone());
        }
    }
    let all = Counts { v: LAYOUT, counting: true, since, space: add(&bb.space, &o.space, &t.space), read, keep };
    all.to_bytes()
}

// --- the file ------------------------------------------------------------------------------------------------------

/// The counts a space keeps, `None` when there is no file. A file that can't be read (another layout, not JSON)
/// is `Err`: it is left alone, and nothing is counted into it.
pub fn read(root: &Path) -> Result<Option<Counts>, String> {
    match crate::spaces::read_own(root, FILE) {
        Ok(text) => Counts::from_bytes(text.as_bytes()).map(Some).ok_or_else(|| format!("{} is not a file this Lorefile reads", root.join(".lorefile").join(FILE).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn write(root: &Path, c: &Counts) -> Result<(), String> {
    let path = crate::spaces::own_path(root, FILE).map_err(|e| e.to_string())?;
    crate::edit::write_beside(&path, &c.to_bytes(), crate::edit::Perms::AsItWas).map_err(|e| format!("writing {}: {}", path.display(), e))
}

// --- counting, in memory -------------------------------------------------------------------------------------------

/// What one space counted and has not written yet.
#[derive(Debug, Default, Clone)]
struct Pending {
    /// Reads, by day and key.
    reads: BTreeMap<(String, String), u64>,
    shown: BTreeMap<String, u64>,
    /// The space's count, by day.
    space: BTreeMap<String, u64>,
    /// The day of the first count here, for `since`.
    first: Option<String>,
    /// The definitions main had at the day's first count, each with that day (`Entry::first`).
    seen: BTreeMap<String, String>,
    /// When the first count not yet written came.
    from: Option<Instant>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.reads.is_empty() && self.shown.is_empty() && self.space.is_empty() && self.seen.is_empty()
    }
}

/// Counts `Book::flush_for_save` wrote into a save, given back if that save doesn't go in.
#[derive(Debug)]
pub struct Taken(Pending);

#[derive(Debug, Default)]
struct Space {
    pending: Pending,
    /// The space's switch as last read, and when.
    on: Option<(bool, Instant)>,
    /// The day main's definitions were last noted (`Book::see`).
    noted: Option<NaiveDate>,
}

/// A server's counts, by space: kept in memory and written now and then. One for each server that counts
/// (`lorefile serve` and an app's `Host`, unless `--no-usage` / `ServeOptions::usage(false)`).
#[derive(Debug)]
pub struct Book {
    every: Duration,
    spaces: Mutex<HashMap<PathBuf, Space>>,
}

impl Default for Book {
    fn default() -> Book {
        Book::new()
    }
}

impl Book {
    pub fn new() -> Book {
        // Lorefile's own tests write at once; a release build always waits `SAVE_EVERY`
        let test = if cfg!(debug_assertions) { std::env::var("LOREFILE_TEST_USAGE_EVERY_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis) } else { None };
        Book::every(test.unwrap_or(SAVE_EVERY))
    }

    /// Counts written at most every `every` (tests).
    pub fn every(every: Duration) -> Book {
        Book { every, spaces: Mutex::new(HashMap::new()) }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Space>> {
        self.spaces.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the space counts now, read from its file at most every `every`. A file this Lorefile can't read
    /// counts nothing.
    fn on(&self, root: &Path, sp: &mut Space) -> bool {
        match sp.on {
            Some((on, at)) if at.elapsed() < self.every => on,
            _ => {
                let on = match read(root) {
                    Ok(None) => true,
                    Ok(Some(c)) => c.counting,
                    Err(_) => false,
                };
                sp.on = Some((on, Instant::now()));
                on
            }
        }
    }

    /// Count one answer: `reads` asked for by name, `shown` in a list, and the space once.
    pub fn count(&self, root: &Path, reads: &[String], shown: &[String]) {
        self.count_on(root, reads, shown, today());
    }

    pub fn count_on(&self, root: &Path, reads: &[String], shown: &[String], today: NaiveDate) {
        let mut all = self.lock();
        let sp = all.entry(root.to_path_buf()).or_default();
        if !self.on(root, sp) {
            return;
        }
        let d = day_text(today);
        let p = &mut sp.pending;
        for k in reads.iter().filter(|k| key_ok(k)) {
            *p.reads.entry((d.clone(), k.clone())).or_insert(0) += 1;
        }
        for k in shown.iter().filter(|k| key_ok(k)) {
            *p.shown.entry(k.clone()).or_insert(0) += 1;
        }
        *p.space.entry(d.clone()).or_insert(0) += 1;
        p.first.get_or_insert(d);
        // never written here: a count comes inside a read, and on a bucket only a save writes the folder. The server
        // writes what waited after a request and on its timer (`flush_due`), and with every save (`flush_for_save`)
        p.from.get_or_insert_with(Instant::now);
    }

    /// Note the definitions main has, once a day (`Entry::first`): `names` is asked only then.
    pub fn see(&self, root: &Path, names: impl FnOnce() -> Vec<String>) {
        let today = today();
        let mut all = self.lock();
        let sp = all.entry(root.to_path_buf()).or_default();
        if sp.noted == Some(today) || !self.on(root, sp) {
            return;
        }
        sp.noted = Some(today);
        let d = day_text(today);
        for k in names().into_iter().filter(|k| key_ok(k)).take(MOST_NAMES) {
            sp.pending.seen.entry(k).or_insert_with(|| d.clone());
        }
        sp.pending.from.get_or_insert_with(Instant::now);
    }

    /// Write what one space counted. Returns whether the file changed.
    fn flush_space(root: &Path, sp: &mut Space, today: NaiveDate) -> Result<bool, String> {
        if sp.pending.is_empty() {
            return Ok(false);
        }
        let p = std::mem::take(&mut sp.pending);
        // a file of a later Lorefile, or one that isn't JSON: left alone, and these counts with it
        let mut c = read(root)?.unwrap_or_default();
        if !c.counting {
            sp.on = Some((false, Instant::now()));
            return Ok(false);
        }
        c.add(&p);
        c.trim(today);
        write(root, &c)?;
        Ok(true)
    }

    /// Write what `root` counted now. Returns whether the file changed.
    #[cfg(test)]
    pub fn flush(&self, root: &Path) -> bool {
        let mut all = self.lock();
        all.get_mut(root).is_some_and(|sp| Self::flush_space(root, sp, today()).unwrap_or(false))
    }

    /// How often a server's timer asks `flush_due`: once a minute (sooner in Lorefile's own tests, where `every` is
    /// shorter).
    pub fn tick(&self) -> Duration {
        self.every.clamp(Duration::from_millis(200), Duration::from_secs(60))
    }

    /// Whether any space's counts have waited `every`: a bucket's timer saves only then.
    pub fn due(&self) -> bool {
        self.lock().values().any(|sp| sp.pending.from.is_some_and(|f| f.elapsed() >= self.every))
    }

    /// Write the spaces whose counts have waited `every`, and say which files changed: the server asks on each request
    /// and once a minute (`serve`'s timer), so a server stopped without warning loses at most about `every`.
    pub fn flush_due(&self) -> Vec<PathBuf> {
        let mut all = self.lock();
        let t = today();
        let mut wrote = Vec::new();
        for (root, sp) in all.iter_mut().filter(|(_, sp)| sp.pending.from.is_some_and(|f| f.elapsed() >= self.every)) {
            if Self::flush_space(root, sp, t).unwrap_or(false) {
                wrote.push(root.clone());
            }
        }
        wrote
    }

    /// Write every space's counts into a save the server makes now (no extra write), and give back what was written:
    /// when that save doesn't go in, a bucket puts the folder back as it was, and `put_back` counts it again.
    pub fn flush_for_save(&self) -> Vec<(PathBuf, Taken)> {
        self.flush_for_save_in(None)
    }

    /// `flush_for_save` for the space at `only` alone, when it is given: a save in a workspace kept in a bucket that
    /// touches one space writes that space's counts, and the others wait for theirs (or the timer's, `due`).
    pub fn flush_for_save_in(&self, only: Option<&Path>) -> Vec<(PathBuf, Taken)> {
        let mut all = self.lock();
        let t = today();
        let mut out = Vec::new();
        for (root, sp) in all.iter_mut().filter(|(root, _)| only.is_none_or(|o| o == root.as_path())) {
            let copy = sp.pending.clone();
            if Self::flush_space(root, sp, t).unwrap_or(false) {
                out.push((root.clone(), Taken(copy)));
            }
        }
        out
    }

    /// What `flush_for_save` wrote, counted again: the save it went with did not go in.
    pub fn put_back(&self, root: &Path, t: Taken) {
        let mut all = self.lock();
        let p = &mut all.entry(root.to_path_buf()).or_default().pending;
        for (k, n) in t.0.reads {
            *p.reads.entry(k).or_insert(0) += n;
        }
        for (k, n) in t.0.shown {
            *p.shown.entry(k).or_insert(0) += n;
        }
        for (k, n) in t.0.space {
            *p.space.entry(k).or_insert(0) += n;
        }
        for (k, d) in t.0.seen {
            p.seen.entry(k).or_insert(d);
        }
        if p.first.is_none() {
            p.first = t.0.first;
        }
        p.from = p.from.or(t.0.from).or(Some(Instant::now()));
    }

    /// Write every space's counts: when the server stops, or a space closes. Returns the spaces whose file changed.
    pub fn flush_all(&self) -> Vec<PathBuf> {
        let mut all = self.lock();
        let t = today();
        all.iter_mut().filter_map(|(root, sp)| Self::flush_space(root, sp, t).unwrap_or(false).then(|| root.clone())).collect()
    }

    /// The space's counts as they are now: its file, with what waits in memory added.
    pub fn counts(&self, root: &Path) -> Option<Counts> {
        let mut all = self.lock();
        let sp = all.entry(root.to_path_buf()).or_default();
        let mut c = match read(root) {
            Ok(c) => c.unwrap_or_default(),
            Err(_) => return None,
        };
        sp.on = Some((c.counting, Instant::now()));
        if c.counting {
            c.add(&sp.pending);
        }
        Some(c)
    }

    /// Settings › Count what AIs read: off writes `counting: false` and deletes the counts; on starts again today.
    pub fn set_counting(&self, root: &Path, on: bool) -> Result<Counts, String> {
        let mut all = self.lock();
        let sp = all.entry(root.to_path_buf()).or_default();
        let was = read(root).ok().flatten();
        // off drops what waits; on while on keeps it (the engineer's review, N3)
        if !on || !was.as_ref().is_none_or(|c| c.counting) {
            sp.pending = Pending::default();
        }
        let c = match (on, was) {
            (false, _) => Counts::off(),
            (true, Some(c)) if c.counting => c,
            (true, _) => Counts { since: day_text(today()), ..Counts::default() },
        };
        write(root, &c)?;
        sp.on = Some((on, Instant::now()));
        Ok(c)
    }

    /// Keep: Needs you doesn't ask about `key` for `KEEP_DAYS` days. Nothing in the definition changes.
    pub fn keep(&self, root: &Path, key: &str) -> Result<String, String> {
        if !key_ok(key) {
            return Err(format!("`{}` is not a definition's kind and name", key));
        }
        let mut all = self.lock();
        let sp = all.entry(root.to_path_buf()).or_default();
        let t = today();
        Self::flush_space(root, sp, t)?;
        let mut c = read(root)?.unwrap_or_default();
        if !c.counting {
            return Err("counting is off for this space, so Needs you asks nothing".into());
        }
        let until = day_text(t + chrono::Duration::days(KEEP_DAYS));
        c.keep.insert(key.to_string(), until.clone());
        c.trim(t);
        write(root, &c)?;
        Ok(until)
    }
}

// --- which server counts, for the request on this thread -----------------------------------------------------------

thread_local! {
    static NOW: RefCell<Option<Arc<Book>>> = const { RefCell::new(None) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

/// Puts back the book that counted before, also when `f` panics.
struct BookBack(Option<Arc<Book>>);

impl Drop for BookBack {
    fn drop(&mut self) {
        let was = self.0.take();
        NOW.with(|n| *n.borrow_mut() = was);
    }
}

struct PausedBack(bool);

impl Drop for PausedBack {
    fn drop(&mut self) {
        PAUSED.with(|p| p.set(self.0));
    }
}

/// Run `f` with `book` counting what an AI reads: a server's `/mcp` request, and nothing else.
pub fn counting<T>(book: Option<&Arc<Book>>, f: impl FnOnce() -> T) -> T {
    let _back = BookBack(NOW.with(|n| n.replace(book.cloned())));
    f()
}

/// Run `f` counting nothing: an answer worked out a second time (main's beside a person's branch).
pub fn paused<T>(f: impl FnOnce() -> T) -> T {
    let _back = PausedBack(PAUSED.with(|p| p.replace(true)));
    f()
}

/// The book counting for the request on this thread; `None` everywhere else.
pub fn current() -> Option<Arc<Book>> {
    if PAUSED.with(Cell::get) {
        return None;
    }
    NOW.with(|n| n.borrow().clone())
}

// --- what one answer read ------------------------------------------------------------------------------------------

/// The tools whose answers count (decision 1): asked for by name, shown in a list, or the space once (`summary`).
pub const COUNTED: [&str; 10] = ["describe", "where_is", "constraints_for", "validate", "check", "neighbors", "path", "search", "list", "summary"];

/// The definitions one answer read by name and showed in a list, as keys, of those `ont` holds: `ont` is main as a
/// caller who may not see private definitions reads it, so a private definition, or one only on a person's branch,
/// is never a key. `j` is the answer when it is JSON, `text` as it was sent.
pub fn names_in(ont: &Ontology, tool: &str, args: &Json, j: Option<&Json>, text: &str) -> (Vec<String>, Vec<String>) {
    let mut read: Vec<String> = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    let found = |k: Listed, n: &str| crate::flags::resolve(ont, k, n).map(|n| key(k, &n));
    // the first of these that names a definition of kind `k`
    let first = |k: Listed, names: &[Option<&str>]| names.iter().flatten().find_map(|n| found(k, n));
    let arg = |names: &[&str]| names.iter().find_map(|n| args.get(*n).and_then(Json::as_str)).map(str::to_string);
    let none = Json::Null;
    let j = j.unwrap_or(&none);
    let each = |v: &Json| v.as_array().cloned().unwrap_or_default();
    match tool {
        "describe" => {
            let asked = arg(&["name", "type"]);
            if let Some(k) = j["kind"].as_str().and_then(Listed::parse).filter(|k| KINDS.contains(k)) {
                let link = if k == Listed::Link { j["qualified"].as_str() } else { None };
                read.extend(first(k, &[link, j["id"].as_str(), j["name"].as_str(), j["connection"].as_str(), j["term"].as_str(), asked.as_deref()]));
            }
        }
        "where_is" => {
            let asked = arg(&["type", "name"]);
            read.extend(first(Listed::Entity, &[j["type"].as_str(), j["entity"].as_str(), j["name"].as_str(), asked.as_deref()]));
            let src = j["connection"].as_str().or(j["source"]["connection"].as_str()).or(j["source"].as_str());
            read.extend(first(Listed::Source, &[src]));
        }
        "constraints_for" => {
            let n = j["name"].as_str().map(str::to_string).or_else(|| arg(&["name", "type", "action"]));
            read.extend(first(Listed::Action, &[n.as_deref()]).or_else(|| first(Listed::Entity, &[n.as_deref()])));
            shown.extend(each(&j["constraints"]).iter().filter_map(|c| first(Listed::Guardrail, &[c["id"].as_str()])));
        }
        "validate" | "check" => {
            let n = j["action"].as_str().map(str::to_string).or_else(|| arg(&["action"]));
            read.extend(first(Listed::Action, &[n.as_deref()]));
            read.extend(each(&j["results"]).iter().filter_map(|r| first(Listed::Guardrail, &[r["id"].as_str()])));
        }
        "neighbors" | "path" => {
            let mut names: Vec<String> = [&j["root"], &j["from"], &j["to"]].iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
            names.extend(each(&j["nodes"]).iter().filter_map(|n| n["name"].as_str().map(str::to_string)));
            for e in each(&j["edges"]).iter().chain(each(&j["path"]).iter()) {
                names.extend([&e["from"], &e["to"]].iter().filter_map(|v| v.as_str().map(str::to_string)));
            }
            shown.extend(names.iter().filter_map(|n| found(Listed::Entity, n)));
        }
        "search" => {
            let hits = if j.is_array() { each(j) } else { each(&j["hits"]) };
            for h in hits {
                if let Some(k) = h["kind"].as_str().and_then(Listed::parse).filter(|k| KINDS.contains(k)) {
                    shown.extend(h["name"].as_str().and_then(|n| found(k, n)));
                }
            }
        }
        "list" => {
            if let Some(k) = arg(&["kind"]).as_deref().and_then(Listed::parse).filter(|k| KINDS.contains(k)) {
                // `list` answers in lines, `- Partner (…): …`; a word may be in quotes
                for line in text.lines().filter_map(|l| l.strip_prefix("- ")) {
                    let n = match line.strip_prefix(['"', '“']) {
                        Some(rest) => rest.split(['"', '”']).next().unwrap_or(""),
                        None => line.split([' ', '(', ':', '[']).next().unwrap_or(""),
                    };
                    shown.extend(found(k, n.trim()));
                }
            }
        }
        _ => {}
    }
    read.sort();
    read.dedup();
    shown.sort();
    shown.dedup();
    // what was read is not "shown" too
    shown.retain(|s| !read.contains(s));
    (read, shown)
}

// --- what a person sees --------------------------------------------------------------------------------------------

/// Every definition a page of its own shows, of `KINDS`.
pub fn definitions(ont: &Ontology) -> Vec<(Listed, String)> {
    let mut out: Vec<(Listed, String)> = Vec::new();
    out.extend(ont.types.keys().map(|n| (Listed::Entity, n.clone())));
    out.extend(ont.relationships.iter().map(|r| (Listed::Link, r.qualified())));
    out.extend(ont.constraints.keys().map(|n| (Listed::Guardrail, n.clone())));
    out.extend(ont.actions.keys().map(|n| (Listed::Action, n.clone())));
    out.extend(ont.metrics.keys().map(|n| (Listed::Metric, n.clone())));
    out.extend(ont.functions.keys().map(|n| (Listed::Function, n.clone())));
    out.extend(ont.sources.keys().map(|n| (Listed::Source, n.clone())));
    out.extend(ont.glossary.iter().map(|g| (Listed::Word, g.term.clone())));
    out
}

/// How old a definition is at least: the day it was graded first (`trust.yaml`), or the day counting first saw it on
/// main when that was after counting began; one counting has not noted yet, while it notes every definition, is
/// newer than its last note (`noted`: `Counts::noted`, worked out once by the caller). `None`: older than counting.
fn born(c: &Counts, noted: bool, ont: &Ontology, kind: Listed, name: &str, today: NaiveDate) -> Option<NaiveDate> {
    let since = day(&c.since);
    let seen = match c.read.get(&key(kind, name)).map(|e| e.first.as_str()).filter(|f| !f.is_empty()) {
        Some(f) => day(f).filter(|f| since.is_some_and(|s| *f > s)),
        None if noted => Some(today),
        None => None,
    };
    [graded(ont, kind, name), seen].into_iter().flatten().min()
}

/// The day a definition was graded first, as `trust.yaml` says.
fn graded(ont: &Ontology, kind: Listed, name: &str) -> Option<NaiveDate> {
    use crate::trust::Kind as T;
    let kinds: &[T] = match kind {
        Listed::Entity => &[T::Entity, T::Binding],
        Listed::Link => &[T::Link],
        Listed::Guardrail => &[T::Guardrail],
        Listed::Action => &[T::Action],
        Listed::Metric => &[T::Metric],
        Listed::Function => &[T::Function],
        Listed::Source => &[T::Source],
        Listed::Word => &[T::Term],
        Listed::Area => &[],
    };
    kinds
        .iter()
        .filter_map(|k| ont.graded.get(*k, name).record)
        .flat_map(|r| [Some(r.at.clone()), r.accepted_at.clone()])
        .flatten()
        .filter_map(|d| day(d.get(..10).unwrap_or("")))
        .min()
}

/// "once", "twice", "14 times".
fn times(n: u64) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{} times", n),
    }
}

/// "today", "yesterday", "2 Dec", "2 Dec 2025".
pub(crate) fn when(d: &str, today: NaiveDate) -> String {
    match day(d) {
        Some(x) if x == today => "today".into(),
        Some(x) if (today - x).num_days() == 1 => "yesterday".into(),
        Some(x) if x.format("%Y").to_string() == today.format("%Y").to_string() => x.format("%-d %b").to_string(),
        Some(x) => x.format("%-d %b %Y").to_string(),
        None => d.to_string(),
    }
}

/// The line a definition's page shows: "AIs read this 14 times this week · last today". `None` while counting is
/// off, or in its first `LINES_AFTER` days.
pub fn words(c: &Counts, kind: Listed, name: &str, ont: &Ontology, today: NaiveDate) -> Option<String> {
    if !c.counting || c.days_on(today) <= LINES_AFTER {
        return None;
    }
    let e = c.read.get(&key(kind, name));
    let (week, month) = e.map(|e| (e.within(today, 7), e.within(today, QUIET_DAYS))).unwrap_or((0, 0));
    let last = e.map(|e| e.last.as_str()).filter(|l| !l.is_empty());
    Some(match (week, month, last) {
        (w, _, Some(l)) if w > 0 => format!("AIs read this {} this week · last {}", times(w), when(l, today)),
        (_, m, Some(l)) if m > 0 => format!("AIs read this {} in the last 30 days · last {}", times(m), when(l, today)),
        (_, _, Some(l)) => format!("No AI has read this in 30 days · last {}", when(l, today)),
        // never read: "yet" for one made after counting began, or while counting is younger than 30 days
        _ if c.days_on(today) <= QUIET_DAYS || born(c, c.noted(), ont, kind, name, today).zip(day(&c.since)).is_some_and(|(b, s)| b >= s) => "No AI has read this yet".into(),
        _ => "No AI has read this in 30 days".into(),
    })
}

/// Needs you's one question (decision 7): the definitions no AI has read in `QUIET_DAYS` days, once counting has
/// been on that long and AIs read at least `READS_BEFORE_ASKING` definitions by name in them. Each is older than
/// that, not private (`ont` is the space as a caller who may not see private definitions reads it), not retired,
/// and has no Keep running. `{items, reads, rows: [{kind, name, last}]}`, the never-read first; `None` when it
/// asks nothing.
pub fn unread(c: &Counts, ont: &Ontology, today: NaiveDate) -> Option<Json> {
    if !c.counting || c.days_on(today) <= QUIET_DAYS {
        return None;
    }
    let reads = c.reads_within(today, QUIET_DAYS);
    if reads < READS_BEFORE_ASKING {
        return None;
    }
    let retired = ont.retired_tags();
    let noted = c.noted();
    let mut rows: Vec<(String, Listed, String)> = Vec::new();
    for (kind, name) in definitions(ont) {
        let k = key(kind, &name);
        if c.keep.get(&k).and_then(|d| day(d)).is_some_and(|until| until > today) || crate::ontology::retired_tag(&retired, &name).is_some() {
            continue;
        }
        if born(c, noted, ont, kind, &name, today).is_some_and(|b| (today - b).num_days() < QUIET_DAYS) {
            continue;
        }
        let e = c.read.get(&k);
        if e.is_some_and(|e| e.within(today, QUIET_DAYS) > 0) {
            continue;
        }
        rows.push((e.map(|e| e.last.clone()).unwrap_or_default(), kind, name));
    }
    if rows.is_empty() {
        return None;
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.word().cmp(b.1.word())).then(a.2.cmp(&b.2)));
    let rows: Vec<Json> = rows.into_iter().map(|(last, kind, name)| json!({ "kind": kind.word(), "name": name, "last": if last.is_empty() { Json::Null } else { json!(last) } })).collect();
    Some(json!({ "items": rows.len(), "reads": reads, "rows": rows }))
}

/// What `GET /api/usage` answers: whether the server and the space count, since when, each definition's line (a
/// private one's says reads are not counted), how often each was shown, and Needs you's question. `whole` is the
/// space as the page shows it, `seen` as a caller who may not see private definitions reads it.
pub fn page(c: Option<&Counts>, whole: &Ontology, seen: &Ontology, today: NaiveDate) -> Json {
    let Some(c) = c else { return json!({ "server": true, "counting": false, "error": "this space's usage.json is not a file this Lorefile reads, so it is left alone" }) };
    let mut j = json!({ "server": true, "counting": c.counting, "since": c.since, "days_on": c.days_on(today), "today": day_text(today), "keeps": KEEPS });
    if !c.counting {
        return j;
    }
    let public: std::collections::HashSet<(Listed, String)> = definitions(seen).into_iter().collect();
    let mut words_of = serde_json::Map::new();
    let mut shown = serde_json::Map::new();
    for (kind, name) in definitions(whole) {
        let k = key(kind, &name);
        if !public.contains(&(kind, name.clone())) {
            words_of.insert(k, json!(PRIVATE_WORDS));
            continue;
        }
        if let Some(w) = words(c, kind, &name, seen, today) {
            words_of.insert(k.clone(), json!(w));
        }
        if let Some(n) = c.read.get(&k).map(|e| e.shown).filter(|n| *n > 0 && c.days_on(today) > LINES_AFTER) {
            shown.insert(k, json!(n));
        }
    }
    j["words"] = Json::Object(words_of);
    j["shown"] = Json::Object(shown);
    j["reads_30"] = json!(c.reads_within(today, QUIET_DAYS));
    j["unread"] = unread(c, seen, today).unwrap_or(Json::Null);
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        day(s).unwrap()
    }

    fn folder(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("lorefile-usage-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn file(p: &Path) -> Counts {
        read(p).unwrap().unwrap()
    }

    /// What the server's timer does, on a given day.
    fn flush_on(b: &Book, p: &Path, t: NaiveDate) -> bool {
        let mut all = b.lock();
        all.get_mut(p).is_some_and(|sp| Book::flush_space(p, sp, t).unwrap_or(false))
    }

    #[test]
    fn reads_wait_in_memory_and_are_written_once_the_time_is_up() {
        let p = folder("wait");
        let b = Book::every(Duration::from_millis(300));
        for _ in 0..1000 {
            b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        }
        assert!(read(&p).unwrap().is_none(), "a thousand reads make no write before the limit");
        std::thread::sleep(Duration::from_millis(350));
        b.count_on(&p, &["entity:Partner".into()], &["metric:weekly".into()], d("2026-12-16"));
        assert!(read(&p).unwrap().is_none(), "a count never writes by itself: the server does, after a request and on its timer");
        assert_eq!(b.flush_due().len(), 1);
        let c = file(&p);
        assert_eq!(c.read["entity:Partner"].total, 1001);
        assert_eq!(c.read["entity:Partner"].days["2026-12-16"], 1001);
        assert_eq!(c.read["metric:weekly"].shown, 1);
        assert_eq!(c.read["metric:weekly"].total, 0);
        assert_eq!(c.space.total, 1001);
        assert_eq!(c.since, "2026-12-16");
        // and the next one waits again
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        assert!(b.flush_due().is_empty());
        assert_eq!(file(&p).read["entity:Partner"].total, 1001);
        assert!(b.flush(&p));
        assert_eq!(file(&p).read["entity:Partner"].total, 1002);
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn a_day_past_35_is_dropped_and_last_and_total_stay() {
        let p = folder("trim");
        let b = Book::every(Duration::ZERO);
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-11-01"));
        assert!(flush_on(&b, &p, d("2026-11-01")));
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        assert!(flush_on(&b, &p, d("2026-12-16")));
        let c = file(&p);
        assert_eq!(c.read["entity:Partner"].days.keys().collect::<Vec<_>>(), ["2026-12-16"]);
        assert_eq!((c.read["entity:Partner"].total, c.read["entity:Partner"].last.as_str()), (2, "2026-12-16"));
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn off_deletes_the_counts_and_counts_nothing_after() {
        let p = folder("off");
        let b = Book::every(Duration::ZERO);
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        b.set_counting(&p, false).unwrap();
        let c = file(&p);
        assert!(!c.counting && c.read.is_empty() && c.since.is_empty());
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        assert!(file(&p).read.is_empty());
        let text = std::fs::read_to_string(p.join(".lorefile").join(FILE)).unwrap();
        assert!(!text.contains("Partner"), "{}", text);
        b.set_counting(&p, true).unwrap();
        b.count_on(&p, &["entity:Partner".into()], &[], d("2026-12-16"));
        assert!(flush_on(&b, &p, d("2026-12-16")));
        assert_eq!(file(&p).read["entity:Partner"].total, 1);
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn two_servers_counts_add_up() {
        let base = Counts { since: "2026-12-10".into(), ..Counts::default() };
        let mut ours = base.clone();
        let mut theirs = base.clone();
        let mut p = Pending::default();
        for _ in 0..3 {
            *p.reads.entry(("2026-12-16".into(), "entity:Partner".into())).or_insert(0) += 1;
        }
        ours.add(&p);
        let mut q = Pending::default();
        for _ in 0..4 {
            *q.reads.entry(("2026-12-16".into(), "entity:Partner".into())).or_insert(0) += 1;
        }
        *q.shown.entry("metric:weekly".into()).or_insert(0) += 2;
        theirs.add(&q);
        theirs.keep.insert("entity:Old".into(), "2027-03-16".into());
        let all = Counts::from_bytes(&add_up(&base.to_bytes(), &ours.to_bytes(), &theirs.to_bytes())).unwrap();
        assert_eq!(all.read["entity:Partner"].total, 7);
        assert_eq!(all.read["entity:Partner"].days["2026-12-16"], 7);
        assert_eq!(all.read["metric:weekly"].shown, 2);
        assert_eq!(all.keep["entity:Old"], "2027-03-16");
        assert_eq!(all.since, "2026-12-10");
        // lined up again with nothing new: nothing added twice
        let again = Counts::from_bytes(&add_up(&all.to_bytes(), &all.to_bytes(), &all.to_bytes())).unwrap();
        assert_eq!(again.read["entity:Partner"].total, 7);
        // a side that turned counting off: off, with no counts
        let off = Counts::off();
        let all = Counts::from_bytes(&add_up(&base.to_bytes(), &off.to_bytes(), &theirs.to_bytes())).unwrap();
        assert!(!all.counting && all.read.is_empty());
        // a file that is no JSON: the bucket's
        assert_eq!(add_up(b"", b"x", b"y"), b"y");
    }

    #[test]
    fn a_file_from_outside_keeps_only_what_is_lorefiles() {
        let text = json!({ "v": 1, "counting": true, "since": "2026-12-01", "read": { "entity:Partner": { "total": 2, "days": { "2026-12-16": 2, "yesterday": 9 } }, "rows:secret": { "total": 1 }, "entity:a\u{7}b": { "total": 1 } }, "keep": { "entity:X": "soon" } });
        let c = Counts::from_bytes(text.to_string().as_bytes()).unwrap();
        assert_eq!(c.read.keys().collect::<Vec<_>>(), ["entity:Partner"]);
        assert_eq!(c.read["entity:Partner"].days.len(), 1);
        assert!(c.keep.is_empty());
        assert!(Counts::from_bytes(br#"{"v": 2}"#).is_none(), "a later layout is left alone");
    }

    #[test]
    fn the_line_says_how_often_and_when() {
        let mut c = Counts { since: "2026-11-01".into(), ..Counts::default() };
        let ont = Ontology::default();
        let mut e = Entry { last: "2026-12-16".into(), total: 20, ..Default::default() };
        e.days.insert("2026-12-16".into(), 5);
        e.days.insert("2026-12-12".into(), 9);
        e.days.insert("2026-12-01".into(), 6);
        c.read.insert("entity:Partner".into(), e);
        let t = d("2026-12-16");
        assert_eq!(words(&c, Listed::Entity, "Partner", &ont, t).unwrap(), "AIs read this 14 times this week · last today");
        c.read.get_mut("entity:Partner").unwrap().days.retain(|k, _| k == "2026-12-01");
        c.read.get_mut("entity:Partner").unwrap().last = "2026-12-01".into();
        assert_eq!(words(&c, Listed::Entity, "Partner", &ont, t).unwrap(), "AIs read this 6 times in the last 30 days · last 1 Dec");
        assert_eq!(words(&c, Listed::Entity, "Scorecard", &ont, t).unwrap(), "No AI has read this in 30 days");
        // the first week says nothing
        c.since = "2026-12-12".into();
        assert!(words(&c, Listed::Entity, "Partner", &ont, t).is_none());
        c.since = "2026-12-01".into();
        assert_eq!(words(&c, Listed::Entity, "Scorecard", &ont, t).unwrap(), "No AI has read this yet");
        c.counting = false;
        assert!(words(&c, Listed::Entity, "Partner", &ont, t).is_none());
    }

    #[test]
    fn a_definition_counting_saw_lately_is_not_asked_about() {
        // the ontology review's S6: GlobexFeed was added by hand last week, nobody graded it
        let dir = folder("born");
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::create_dir_all(dir.join("types")).unwrap();
        for e in ["Partner", "PartnerScorecard", "GlobexFeed", "Brand"] {
            std::fs::write(dir.join(format!("types/{}.yaml", e.to_lowercase())), format!("entity: {}\ndescription: One of Acme's.\nproperties:\n  id: {{ type: string, key: true, description: Its id. }}\n", e)).unwrap();
        }
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let t = d("2026-12-16");
        let mut c = Counts { since: "2026-11-06".into(), ..Counts::default() };
        let mut partner = Entry { last: "2026-12-16".into(), total: 25, first: "2026-11-06".into(), ..Default::default() };
        partner.days.insert("2026-12-16".into(), 25);
        c.read.insert("entity:Partner".into(), partner);
        c.read.insert("entity:PartnerScorecard".into(), Entry { first: "2026-11-06".into(), ..Default::default() });
        c.read.insert("entity:GlobexFeed".into(), Entry { first: "2026-12-10".into(), ..Default::default() });
        // Brand has no note while counting notes every definition: it is newer than the last note
        let names = |u: &Json| u["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let u = unread(&c, &ont, t).unwrap();
        assert_eq!(names(&u), ["PartnerScorecard"], "{:#}", u);
        assert_eq!(words(&c, Listed::Entity, "GlobexFeed", &ont, t).unwrap(), "No AI has read this yet");
        assert_eq!(words(&c, Listed::Entity, "PartnerScorecard", &ont, t).unwrap(), "No AI has read this in 30 days");
        // a file with no notes at all (counting before 0.4.23's review): every definition reads as old, as before
        for e in c.read.values_mut() {
            e.first.clear();
        }
        assert_eq!(names(&unread(&c, &ont, t).unwrap()).len(), 3);
        // two servers' notes: the earlier day stays
        let mut o = c.clone();
        o.read.insert("entity:Brand".into(), Entry { first: "2026-12-01".into(), ..Default::default() });
        let mut th = c.clone();
        th.read.insert("entity:Brand".into(), Entry { first: "2026-11-20".into(), ..Default::default() });
        let both = Counts::from_bytes(&add_up(&c.to_bytes(), &o.to_bytes(), &th.to_bytes())).unwrap();
        assert_eq!(both.read["entity:Brand"].first, "2026-11-20");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_an_answer_read_names_only_what_the_space_shows() {
        let dir = folder("names");
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("types/partner.yaml"), "entity: Partner\ndescription: A company that sends Acme data.\nproperties:\n  partner_id: { type: string, key: true, description: Its id. }\n").unwrap();
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let (r, s) = names_in(&ont, "describe", &json!({ "name": "partner" }), Some(&json!({ "kind": "type", "name": "Partner" })), "");
        assert_eq!((r, s), (vec!["entity:Partner".to_string()], vec![]));
        let hits = json!({ "hits": [{ "kind": "type", "name": "Partner" }, { "kind": "type", "name": "PayrollRun" }, { "kind": "owner", "name": "Sam" }] });
        assert_eq!(names_in(&ont, "search", &json!({ "query": "partner" }), Some(&hits), ""), (vec![], vec!["entity:Partner".to_string()]));
        assert_eq!(names_in(&ont, "list", &json!({ "kind": "entity" }), None, "Entities:\n- Partner (no area; 0 links): A company\n- Ghost (x)").1, vec!["entity:Partner".to_string()]);
        assert_eq!(names_in(&ont, "summary", &json!({}), None, "acme …"), (vec![], vec![]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
