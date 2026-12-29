//! Named releases (specs/2026-12-16-releases-and-email.md, Part A): a person puts a name on `main` as it
//! is now ("December release"), AIs can say how what they read relates to it, History lists it, and the
//! way back is one save on the person's branch, which goes through Publish like any other change.
//!
//! A release is one small commit and one name, in git only:
//!
//! ```text
//! refs/heads/releases/december-release  →  R
//!     R's parent:   the commit of main it marks (M)
//!     R's files:    exactly M's
//!     R's author:   Priya Shah, when she marked it
//!     R's message:  Release: December release
//!
//!                   Agreed with Sam for the board pack
//!
//!                   Lorefile-Release: december-release
//!                   Lorefile-Release-Of: <M>
//! ```
//!
//! The name is made once (`update_ref` with no old value) and never moved, the folder never leaves
//! `main`, and `main` does not move, so nobody's branch becomes "behind". No file of the space changes, and
//! the bucket keeps `releases/…` as it keeps any branch. A release is not a `branch::Kind`: nothing that
//! walks drafts, proposals and imports (Needs you, History's lanes, `Repo::list`) counts it.
//!
//! Only a person on the page marks, removes or goes back. AIs read `main` by default and a release only
//! when they ask (`release` on the read tools); checks always answer from `main`.

use crate::branch::Repo;
use crate::history::{self, How};
use crate::loader::Overrides;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The folder of branch names releases live in: `releases/<id>`.
pub const FOLDER: &str = "releases";
/// The last lines of a marker commit.
const KEY: &str = "Lorefile-Release";
const KEY_OF: &str = "Lorefile-Release-Of";
/// What the marker commit's subject begins with.
const SUBJECT: &str = "Release: ";
/// The longest name and note, in characters.
pub const LONGEST_NAME: usize = 60;
pub const LONGEST_NOTE: usize = 500;

/// Where the space's history is not its own.
pub const NO_HISTORY: &str = "Releases need this space's own history. Start history first (Settings › History).";
/// `NO_HISTORY` as a customer key is told it: it reads no Settings page (the 0.4.30 ontology review).
pub const NO_HISTORY_READER: &str = "This space has no history of its own, so it has no releases.";
/// A check asked at a release (decision 1, the review's point 4): an agent could pick the release whose guardrail suits it.
pub const CHECKS_FROM_MAIN: &str = "Checks answer from main, never from a release: a release is a name on an older state of the space, and its guardrails decide nothing now. Call it again without `release`.";
/// The read tools that take `release`.
pub const READ_TOOLS: [&str; 6] = ["describe", "search", "list", "summary", "neighbors", "path"];
/// What a release never holds, said in every answer read from one.
pub const NOTHING_PRIVATE: &str = "A release never holds what the private/ folder keeps.";
/// A write sent while the page reads a release ("Read it").
pub const READING: &str = "You are reading a release, which only shows how things were: go back to main to change anything.";

/// One release, as `list` reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Release {
    /// The slug: `december-release`.
    pub id: String,
    /// As the person typed it: `December release`.
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Who marked it, as a person reads it: `Priya Shah`.
    pub by: String,
    /// When (ISO 8601).
    pub at: String,
    /// The marker commit.
    pub commit: String,
    /// The commit of `main` it marks.
    pub of: String,
    /// The branch name: `releases/december-release`.
    pub branch: String,
}

impl Release {
    /// "15 Dec 2026".
    pub fn day(&self) -> String {
        day_of(&self.at)
    }

    /// "the December release", "the release “v1.2”".
    pub fn called(&self) -> String {
        called(&self.name)
    }

    /// "the December release (15 Dec 2026, by Priya Shah)".
    pub fn words(&self) -> String {
        format!("{} ({}, by {})", self.called(), self.day(), self.by)
    }

    pub fn json(&self) -> Json {
        let mut j = json!(self);
        j["day"] = json!(self.day());
        j
    }

    /// The release as a caller who may not see a private definition reads it (`shown` is the last guard's
    /// reading): a name that names one reads as `shown` says, the id made from it reads `(private)`, and such
    /// a note is left out.
    pub fn shown(&self, shown: &dyn Fn(&str) -> String) -> Release {
        let name = shown(&self.name);
        let hid = name != self.name;
        let note = shown(&self.note);
        Release { id: if hid { crate::private::PLACEHOLDER.to_string() } else { self.id.clone() }, name, note: if note != self.note { String::new() } else { note }, ..self.clone() }
    }
}

/// "the December release", "the release “v1.2”": a name that says it is a release is said as it is.
pub fn called(name: &str) -> String {
    if name.to_lowercase().split_whitespace().any(|w| w == "release") {
        format!("the {}", name)
    } else {
        format!("the release \u{201c}{}\u{201d}", name)
    }
}

/// "15 Dec 2026" from an ISO 8601 time; the time as it is when it isn't one.
pub fn day_of(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at).map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| at.to_string())
}

/// The id a name gets: lower case, dashes (`December release` → `december-release`); a name with no
/// ASCII letter or digit gets a stable one of its own.
pub fn slug_of(name: &str) -> String {
    let s = crate::spaces::slug(name);
    if !s.is_empty() {
        return s;
    }
    let h: u64 = name.trim().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("release-{:08x}", h as u32)
}

/// A name as it is kept: one line, 1 to 60 characters, no control characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    // control characters and invisible format characters (bidi marks, zero-width spaces) are no part of a name: they
    // make it read differently on the page and in an AI's words (0.4.23 review)
    let one: String = name.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{ad}')).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = one.chars().count();
    if n == 0 {
        return Err("Give the release a name, such as \u{201c}December release\u{201d}.".into());
    }
    if n > LONGEST_NAME {
        return Err(format!("A release's name is at most {} characters; this one has {}.", LONGEST_NAME, n));
    }
    Ok(one)
}

/// A note as it is kept: up to 500 characters; a line that reads like the marker's own last lines is
/// written another way, so nobody makes one release look like another by what they write.
pub fn clean_note(note: &str) -> Result<String, String> {
    let text = note.replace("\r\n", "\n").replace('\r', "\n");
    let text: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    let text = text.trim().to_string();
    let n = text.chars().count();
    if n > LONGEST_NOTE {
        return Err(format!("A release's note is at most {} characters; this one has {}.", LONGEST_NOTE, n));
    }
    // one blank line at most between paragraphs, and never a line of the marker's own
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        let l = l.trim_end();
        if l.is_empty() && out.last().is_some_and(|p| p.is_empty()) {
            continue;
        }
        out.push(if l.trim_start().starts_with("Lorefile-") { format!("· {}", l.trim_start()) } else { l.to_string() });
    }
    Ok(out.join("\n"))
}

/// The marker commit's message.
fn message(name: &str, note: &str, id: &str, of: &str) -> String {
    let mut m = format!("{}{}\n\n", SUBJECT, name);
    if !note.is_empty() {
        m.push_str(note);
        m.push_str("\n\n");
    }
    m.push_str(&format!("{}: {}\n{}: {}", KEY, id, KEY_OF, of));
    m
}

/// A marker commit's id and the commit it marks, from the last paragraph of its body when that is exactly
/// the two lines Lorefile writes; `None` for any other commit.
pub(crate) fn trailer(body: &str) -> Option<(String, String)> {
    let last = body.trim_end().rsplit("\n\n").next()?.trim();
    let lines: Vec<&str> = last.lines().map(str::trim).collect();
    let [a, b] = lines[..] else { return None };
    let id = a.strip_prefix(KEY)?.strip_prefix(':')?.trim();
    let of = b.strip_prefix(KEY_OF)?.strip_prefix(':')?.trim();
    (!id.is_empty() && of.len() >= 7 && of.bytes().all(|c| c.is_ascii_hexdigit())).then(|| (id.to_string(), of.to_string()))
}

/// The note: what the body holds before the last lines.
fn note_of(body: &str) -> String {
    let t = body.trim_end();
    match t.rsplit_once("\n\n") {
        Some((before, _)) => before.trim().to_string(),
        None => String::new(),
    }
}

/// One release by its branch: the marker commit read and checked. `None` for a branch in the folder
/// whose commit Lorefile didn't make (no trailer, another id, more or fewer than one parent).
fn read_one(repo: &Repo, refname: &str, tip: &str) -> Result<Option<Release>, String> {
    let rows = history::current().log(&repo.top, &history::LogAsk { rev: tip, limit: Some(1), ..Default::default() }, How::Plumb)?;
    let Some(e) = rows.into_iter().next() else { return Ok(None) };
    let short = Repo::short(refname);
    let id = repo.id_of(&short);
    let Some((said, of)) = trailer(&e.body) else { return Ok(None) };
    if said != id || e.parents.len() != 1 || !e.parents[0].starts_with(&of) {
        return Ok(None);
    }
    let name = e.subject.strip_prefix(SUBJECT).unwrap_or(&e.subject).trim().to_string();
    Ok(Some(Release { id, name, note: note_of(&e.body), by: crate::trust::who_said(&e.author), at: e.at, commit: e.id, of: e.parents[0].clone(), branch: short }))
}

/// Every release of this space, newest first.
pub fn list(repo: &Repo) -> Result<Vec<Release>, String> {
    let rows = history::current().refs(&repo.top, &[repo.pattern_in(FOLDER)])?;
    let mut out = Vec::new();
    for r in rows {
        if !repo.owns(&Repo::short(&r.name)) {
            continue;
        }
        if let Some(rel) = read_one(repo, &r.name, &r.id)? {
            out.push(rel);
        }
    }
    let t = |r: &Release| chrono::DateTime::parse_from_rfc3339(&r.at).map(|d| d.timestamp()).unwrap_or(0);
    out.sort_by(|a, b| t(b).cmp(&t(a)).then_with(|| b.id.cmp(&a.id)));
    Ok(out)
}

/// The newest release, read alone (one `refs`, one commit): for `summary`'s line.
pub fn latest(repo: &Repo) -> Result<Option<Release>, String> {
    let mut rows = history::current().refs(&repo.top, &[repo.pattern_in(FOLDER)])?;
    rows.retain(|r| repo.owns(&Repo::short(&r.name)));
    let t = |at: &str| chrono::DateTime::parse_from_rfc3339(at).map(|d| d.timestamp()).unwrap_or(0);
    rows.sort_by_key(|r| std::cmp::Reverse(t(&r.at)));
    for r in rows {
        if let Some(rel) = read_one(repo, &r.name, &r.id)? {
            return Ok(Some(rel));
        }
    }
    Ok(None)
}

/// A release by its id or its name (any case).
pub fn get(repo: &Repo, asked: &str) -> Result<Option<Release>, String> {
    let asked = asked.trim();
    if asked.is_empty() {
        return Ok(None);
    }
    let all = list(repo)?;
    let slug = slug_of(asked);
    Ok(all.iter().find(|r| r.id == asked).or_else(|| all.iter().find(|r| r.name.eq_ignore_ascii_case(asked))).or_else(|| all.iter().find(|r| r.id == slug)).cloned())
}

/// What an unknown name is told: the releases there are.
pub fn unknown(asked: &str, all: &[Release]) -> String {
    if all.is_empty() {
        return format!("This space has no release called \u{201c}{}\u{201d}: it has no release yet. A person marks one on the page (History › Mark a release).", asked);
    }
    let names: Vec<String> = all.iter().take(20).map(|r| format!("\u{201c}{}\u{201d} ({}, {})", r.name, r.id, r.day())).collect();
    format!("This space has no release called \u{201c}{}\u{201d}. Its releases, newest first: {}.", asked, names.join(", "))
}

/// Mark a release on `main` as it is now, by `by` (`Priya Shah via page`). Refused when its id is taken.
pub fn mark(repo: &Repo, name: &str, note: &str, by: &str) -> Result<Release, String> {
    let name = clean_name(name)?;
    let note = clean_note(note)?;
    let id = slug_of(&name);
    let refname = repo.ref_in(FOLDER, &id)?;
    let lock = crate::edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(had) = list(repo)?.into_iter().find(|r| r.id == id) {
        return Err(taken(&had));
    }
    let head = repo.head()?;
    let commit = repo.commit(&head, &[&head], &[], by, None, &message(&name, &note, &id, &head))?;
    match repo.set(&refname, &commit, None) {
        Ok(()) => {}
        // made by somebody else at the same moment, or a branch of that name nobody's release
        Err(e) => {
            return Err(match list(repo).ok().and_then(|l| l.into_iter().find(|r| r.id == id)) {
                Some(had) => taken(&had),
                None if crate::edit::is_silent(&e) => crate::edit::git_silent_save(),
                None => format!("The release could not be marked: {}", e),
            })
        }
    }
    read_one(repo, &refname, &commit)?.ok_or_else(|| "The release was marked, but it could not be read back.".to_string())
}

fn taken(had: &Release) -> String {
    format!("There is already a release called {} ({}, by {}). Give this one another name.", had.name, had.day(), had.by)
}

/// The local name a release has once it is on a shared copy (step 6): Push makes it when it sends the
/// release as a tag, and Pull when it brings one.
pub(crate) fn shared_ref(id: &str) -> String {
    format!("refs/tags/release/{}", id)
}

/// Whether the release was pushed to (or pulled from) a git host: then it is removed there first.
pub fn shared(repo: &Repo, r: &Release) -> bool {
    history::current().tip(&repo.top, &shared_ref(&r.id)).ok().flatten().is_some()
}

/// Remove a release: the name only. `main` and History keep every commit.
pub fn remove(repo: &Repo, r: &Release) -> Result<(), String> {
    if shared(repo, r) {
        return Err(format!("{} is shared: it was pushed to the git host as the tag release/{}. Remove it there first; this copy then forgets it at the next Pull.", cap(&r.called()), r.id));
    }
    let refname = repo.ref_in(FOLDER, &r.id)?;
    let lock = crate::edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    repo.delete(&refname, &r.commit)
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Reading a release
// ---------------------------------------------------------------------------

/// The space's files as the release has them, as overrides on the folder (`loader::load_with`): each YAML
/// file the release holds, and "gone" for every other YAML file the loader would read here, `private/`
/// included (it never enters history).
pub fn files_at(repo: &Repo, r: &Release, dir: &Path) -> Result<Overrides, String> {
    files_of(repo, &r.commit, dir)
}

/// `files_at`, for any change of the space's history.
fn files_of(repo: &Repo, commit: &str, dir: &Path) -> Result<Overrides, String> {
    let all = history::plain_files(history::current(), &repo.top, commit)?;
    let rels: Vec<String> = all.iter().filter_map(|p| repo.rel(p)).filter(|rel| crate::edit::loader_reads(rel) && !crate::private::under_private(rel)).collect();
    let texts = repo.read(commit, &rels)?;
    let mut ov: Overrides = texts.into_iter().filter_map(|(f, t)| t.map(|t| (f, Some(t)))).collect();
    for f in crate::edit::disk_yaml(dir) {
        let f = f.replace('\\', "/");
        ov.entry(f).or_insert(None);
    }
    Ok(ov)
}

/// What one change in History did, as the list a person reads (0.4.38, `changelist`): the space as it was just before it
/// against just after. `Err` when either no longer loads with this Lorefile: the page then keeps the change's sentence.
pub fn changes_in(main: &crate::spaces::Loaded, repo: &Repo, hash: &str) -> Result<serde_json::Value, String> {
    let (at, before) = crate::edit::commit_and_before(&main.dir, hash)?;
    let gone = || crate::edit::disk_yaml(&main.dir).into_iter().map(|f| (f.replace('\\', "/"), None)).collect::<Overrides>();
    let read = |c: &str| files_of(repo, c, &main.dir);
    let (was, is) = (before.as_deref().map(read).unwrap_or_else(|| Ok(gone()))?, read(&at)?);
    let compile = |ov: &Overrides| crate::edit::check_many(&main.dir, ov).map(|(o, _)| o).map_err(|_| "that change no longer loads with this Lorefile".to_string());
    let after = compile(&is)?;
    // the first change of a space: everything in it is new
    let was = if was.values().all(Option::is_none) { compile(&[("ontology.yaml".to_string(), is.get("ontology.yaml").cloned().flatten())].into_iter().chain(was).collect())? } else { compile(&was)? };
    let changes = crate::review::compare_whole(&was, &after);
    Ok(serde_json::json!({ "hash": at, "changelist": crate::changelist::of(&was, &after, &changes, None, None, crate::changelist::PAGE) }))
}

/// The releases kept read, by (space folder, marker commit, main's private print): a release never changes, but
/// what main keeps private does, and a release is guarded by main's private set too.
type Kept = Vec<(PathBuf, String, u64, Arc<crate::spaces::Loaded>)>;
static VIEWS: Mutex<Kept> = Mutex::new(Vec::new());
/// How many are kept for one space (reading one compiles the whole space once), and for the whole server.
const KEPT: usize = 2;
const KEPT_IN_ALL: usize = 8;

/// The space as the release has it, compiled once and kept (two a space), laid over `main`'s state for its data
/// and settings. What main keeps private now is private in it too: a release keeps nothing from `private/`, and
/// holds the old, public text of a definition made private since. A release in an older format than this
/// Lorefile writes, where `main` is not, is not read.
pub fn view(main: &crate::spaces::Loaded, repo: &Repo, r: &Release) -> Result<Arc<crate::spaces::Loaded>, String> {
    let dir = crate::edit::canon(&main.dir);
    let private = main.private_set();
    let print = private.print();
    {
        let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = v.iter().position(|(d, c, p, _)| *d == dir && *c == r.commit && *p == print) {
            let hit = v.remove(i);
            let out = hit.3.clone();
            v.insert(0, hit);
            return Ok(out);
        }
    }
    // the error says the release as a caller reads its name: the space's last guard is not on this path
    let unread = || format!("{} could not be read: it no longer compiles with this Lorefile.", cap(&r.shown(&|t: &str| main.scrub().generated(t)).called()));
    let ov = files_at(repo, r, &main.dir)?;
    let (ont, report) = crate::edit::check_many(&main.dir, &ov).map_err(|_| unread())?;
    if let (Some(_), None) = (ont.older_refusal(), main.ont.older_refusal()) {
        return Err(format!("{} is in an older format than this space is now: it can be listed and compared with main, not read.", cap(&r.shown(&|t: &str| main.scrub().generated(t)).called())));
    }
    if let Some(sentence) = ont.newer_refusal() {
        return Err(sentence);
    }
    let view = Arc::new(main.overlay(ont, report, crate::mine::fp_with(main.fp, &r.commit)).with_private_too(private));
    let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(d, c, _, _)| !(*d == dir && *c == r.commit));
    v.insert(0, (dir.clone(), r.commit.clone(), print, view.clone()));
    let mut here = 0;
    v.retain(|(d, _, _, _)| {
        if *d != dir {
            return true;
        }
        here += 1;
        here <= KEPT
    });
    v.truncate(KEPT_IN_ALL);
    Ok(view)
}

/// A file's text as the release has it, for the page's YAML screen while it reads one; `None` when the
/// release has no such file.
pub fn text_at(repo: &Repo, r: &Release, rel: &str) -> Result<Option<String>, String> {
    if crate::private::under_private(rel) {
        return Ok(None);
    }
    Ok(repo.read(&r.commit, &[rel.to_string()])?.remove(rel).flatten())
}

// ---------------------------------------------------------------------------
// What changed since
// ---------------------------------------------------------------------------

/// What `main` changed since a release, kept by (release, main's state).
type Since = Vec<((PathBuf, String, crate::spaces::Fingerprint), Arc<Json>)>;
static SINCE: Mutex<Since> = Mutex::new(Vec::new());

/// What `main` changed since the release, in `review::compare`'s words: `changes_since`, `changed` (the
/// names, up to 10, words counted), `changes` (each thing) and `counts`. Both sides are read as a caller who
/// may not see private definitions reads them: a release keeps nothing from `private/`, so main's private
/// definitions would read as "added since", and nobody is told a private name this way.
pub fn since(main: &crate::spaces::Loaded, release: &crate::spaces::Loaded, r: &Release) -> Arc<Json> {
    let key = (crate::edit::canon(&main.dir), r.commit.clone(), main.fp);
    if let Some((_, j)) = SINCE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return j.clone();
    }
    let before = release.public().unwrap_or(release);
    let after = main.public().unwrap_or(main);
    let changes = crate::review::compare(&before.ont, &after.ont);
    let j = Arc::new(since_json(&changes));
    let mut s = SINCE.lock().unwrap_or_else(|e| e.into_inner());
    s.insert(0, (key, j.clone()));
    s.truncate(8);
    j
}

/// The answer `since` keeps, from the review's list of changes. `changed` names each thing as the space writes it
/// (`weekly_reach`, `GlobexFeed`), which an AI can `describe`; each change keeps the review's `label` beside it.
fn since_json(changes: &[Json]) -> Json {
    let label = |c: &Json| c["name"].as_str().filter(|n| !n.is_empty()).or_else(|| c["label"].as_str()).unwrap_or("").to_string();
    let words = changes.iter().filter(|c| c["kind"] == "word").count();
    let mut named: Vec<String> = changes.iter().filter(|c| c["kind"] != "word").map(label).filter(|l| !l.is_empty()).collect();
    let mut seen = BTreeSet::new();
    named.retain(|n| seen.insert(n.clone()));
    let mut changed: Vec<String> = named.into_iter().take(10).collect();
    if words > 0 && changed.len() < 10 {
        changed.push(crate::review::plural(words, "word"));
    }
    let each: Vec<Json> = changes.iter().map(|c| json!({ "kind": c["kind"], "op": c["op"], "name": c["name"], "label": c["label"], "summary": c["summary"].as_str().or_else(|| c["sentence"].as_str()).unwrap_or("") })).collect();
    json!({ "changes_since": changes.len(), "changed": changed, "changes": each, "counts": crate::review::counts(changes) })
}

/// "main has 4 changes since (Partner, Client.partner_id, weekly_impressions, 1 word)"; "main is as it was then".
pub fn since_words(main_name: &str, s: &Json) -> String {
    let n = s["changes_since"].as_u64().unwrap_or(0) as usize;
    if n == 0 {
        return format!("{} is as it was then", main_name);
    }
    let names: Vec<&str> = s["changed"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).collect();
    format!("{} has {} since ({})", main_name, crate::review::plural(n, "change"), names.join(", "))
}

/// `summary`'s line, and the `release` object beside it (`name`, `id`, `at`, `by`, `changes_since`, `changed`).
/// `you_read`: what this caller reads, `main` or (a person's own AI) main with their branch laid over it.
pub fn summary_line(main: &crate::spaces::Loaded, repo: &Repo, shown: &dyn Fn(&str) -> String, you_read: &str) -> Option<(String, Json)> {
    let real = latest(repo).ok()??;
    let view = view(main, repo, &real).ok();
    let s = view.as_ref().map(|v| since(main, v, &real));
    let r = real.shown(shown);
    let after = match &s {
        Some(s) => format!(" {}.", since_words(&format!("`{}`", repo.main), s)),
        None => String::new(),
    };
    let line = format!("Latest release: {}, {}, by {} (`release: \"{}\"` reads it; `releases` lists them).{} You read {}; say how what you read relates to the release when it helps the user.", r.name, r.day(), r.by, r.id, after, you_read);
    let mut j = json!({ "name": r.name, "id": r.id, "at": r.at, "by": r.by });
    if let Some(s) = &s {
        j["changes_since"] = s["changes_since"].clone();
        j["changed"] = s["changed"].clone();
    }
    Some((line, j))
}

// ---------------------------------------------------------------------------
// Going back
// ---------------------------------------------------------------------------

/// What "Go back to this release" saves on the person's branch: every definition file whose text on the
/// space as the person sees it (their branch laid over `main`) differs from the release's, with the
/// release's text (`None` for one the release didn't have). Grades (`trust.yaml`), `people.yaml` and
/// `private/` are left alone: grades are not rewound.
pub fn go_back_files(repo: &Repo, r: &Release, draft: Option<&crate::branch::Draft>) -> Result<Vec<(String, Option<String>)>, String> {
    let head = repo.head()?;
    let keep = |f: &str| crate::edit::loader_reads(f) && !crate::edit::is_trust_file(f) && !crate::edit::is_people_file(f) && !crate::private::under_private(f);
    let mut files: BTreeSet<String> = repo.changed(&head, &r.commit)?.into_iter().map(|(f, _)| f).filter(|f| keep(f)).collect();
    let drafted: HashMap<String, Option<String>> = draft.map(|d| d.files.iter().cloned().collect()).unwrap_or_default();
    files.extend(drafted.keys().filter(|f| keep(f)).cloned());
    let rels: Vec<String> = files.into_iter().collect();
    let at_release = repo.read(&r.commit, &rels)?;
    let on_main = repo.read(&head, &rels)?;
    let mut out = Vec::new();
    for f in rels {
        let want = at_release.get(&f).cloned().flatten();
        let now = match drafted.get(&f) {
            Some(t) => t.clone(),
            None => on_main.get(&f).cloned().flatten(),
        };
        if want != now {
            out.push((f, want));
        }
    }
    Ok(out)
}

/// The save's words on its card: "Go back to the December release: puts back 4 definitions".
pub fn go_back_words(r: &Release, n: usize) -> String {
    format!("Go back to {}: puts back {}", r.called(), crate::review::plural(n.max(1), "definition"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn has_git() -> bool {
        Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(dir).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Acme's space with history of its own: two entities, committed on main.
    fn acme(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-releases-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("types")).unwrap();
        fs::write(d.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        fs::write(d.join("types/client.yaml"), "entity: Client\ndescription: A company Acme works for.\nproperties:\n  client_id: { type: string, key: true, description: Its number. }\n").unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        fs::write(d.join(".gitignore"), "/.lorefile/\n/private/\n").unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["-c", "user.name=Priya Shah", "-c", "user.email=p@localhost", "commit", "-qm", "First"]);
        d
    }

    fn repo(d: &Path) -> Repo {
        Repo::of(d, d.parent().unwrap()).unwrap().unwrap()
    }

    #[test]
    fn names_ids_and_notes() {
        assert_eq!(slug_of("December release"), "december-release");
        assert!(slug_of("Décembre — 2026").starts_with("d-cembre"));
        assert!(slug_of("年度").starts_with("release-"));
        assert_eq!(clean_name("  December\nrelease \t").unwrap(), "December release");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(61)).is_err());
        assert!(clean_note(&"x".repeat(501)).is_err());
        let n = clean_note("Agreed with Sam\nLorefile-Release: other\n\n\n\nfor the board").unwrap();
        assert_eq!(n, "Agreed with Sam\n· Lorefile-Release: other\n\nfor the board");
        assert_eq!(called("December release"), "the December release");
        assert_eq!(called("v1.2"), "the release \u{201c}v1.2\u{201d}");
        assert_eq!(day_of("2026-12-15T10:02:00+00:00"), "15 Dec 2026");
        let m = message("December release", &n, "december-release", "0123456789abcdef");
        let body = m.split_once("\n\n").unwrap().1;
        assert_eq!(trailer(body), Some(("december-release".into(), "0123456789abcdef".into())));
        assert_eq!(note_of(body), n);
        // a note's own words never make the trailer
        assert_eq!(trailer("Lorefile-Release: x\nLorefile-Release-Of: 0123456789\nmore"), None);
    }

    #[test]
    fn a_release_is_a_name_on_main_that_never_moves_main() {
        if !has_git() {
            return;
        }
        #[allow(unused_mut)]
        let mut backends = vec![history::Backend::Shell];
        #[cfg(feature = "git-builtin")]
        backends.push(history::Backend::Builtin);
        for b in backends {
            history::use_for_tests(b);
            let d = acme(&format!("mark-{:?}", b));
            let repo = repo(&d);
            let main_before = repo.head().unwrap();
            let r = mark(&repo, "December release", "Agreed with Sam for the board pack", "Priya Shah via page").unwrap();
            assert_eq!((r.id.as_str(), r.name.as_str(), r.by.as_str(), r.of.as_str()), ("december-release", "December release", "Priya Shah", main_before.as_str()));
            assert_eq!(r.note, "Agreed with Sam for the board pack");
            assert_eq!(repo.head().unwrap(), main_before, "main does not move");
            assert_eq!(git(&d, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the folder stays on main");
            assert_eq!(git(&d, &["rev-parse", "refs/heads/releases/december-release^{tree}"]), git(&d, &["rev-parse", "main^{tree}"]), "no file changes");
            // a second with the same id is refused, in words
            let again = mark(&repo, "december release!", "", "Sam Lee via page").unwrap_err();
            assert!(again.starts_with("There is already a release called December release"), "{}", again);
            // drafts, proposals and imports don't count it
            assert!(repo.list().unwrap().is_empty());
            // listed, newest first; found by name or id
            std::thread::sleep(std::time::Duration::from_millis(1100));
            fs::write(d.join("types/partner.yaml"), "entity: Partner\ndescription: A company Acme sells through.\nproperties:\n  partner_id: { type: string, key: true, description: Its number. }\n").unwrap();
            git(&d, &["add", "-A"]);
            git(&d, &["-c", "user.name=Priya Shah", "-c", "user.email=p@localhost", "commit", "-qm", "Partner"]);
            let r2 = mark(&repo, "v1.2", "", "Sam Lee via page").unwrap();
            let all = list(&repo).unwrap();
            assert_eq!(all.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["v1-2", "december-release"]);
            assert_eq!(latest(&repo).unwrap().unwrap().id, "v1-2");
            assert_eq!(get(&repo, "DECEMBER RELEASE").unwrap().unwrap().commit, r.commit);
            assert!(get(&repo, "nope").unwrap().is_none());
            assert!(unknown("nope", &all).contains("\u{201c}v1.2\u{201d} (v1-2,"));
            // a branch in the folder that isn't a marker is no release
            git(&d, &["branch", "releases/by-hand", "main"]);
            assert_eq!(list(&repo).unwrap().len(), 2);
            // the way back: the files main changed since, as the release has them
            let back = go_back_files(&repo, &r, None).unwrap();
            assert_eq!(back, vec![("types/partner.yaml".to_string(), None)]);
            assert!(go_back_files(&repo, &r2, None).unwrap().is_empty());
            // removed: the name only
            remove(&repo, &r2).unwrap();
            assert_eq!(list(&repo).unwrap().len(), 1);
            assert!(!git(&d, &["cat-file", "-t", &r2.commit]).is_empty(), "the commit stays");
            // shared with a git host: removed there first
            git(&d, &["tag", "release/december-release", &r.commit]);
            assert!(remove(&repo, &r).unwrap_err().contains("is shared"));
            let _ = fs::remove_dir_all(&d);
        }
        history::use_for_tests(history::Backend::Shell);
    }

    #[test]
    fn a_release_is_read_as_it_was() {
        if !has_git() {
            return;
        }
        let d = acme("read");
        let repo = repo(&d);
        let r = mark(&repo, "December release", "", "Priya Shah via page").unwrap();
        fs::write(d.join("types/partner.yaml"), "entity: Partner\ndescription: A company Acme sells through.\nproperties:\n  partner_id: { type: string, key: true, description: Its number. }\n").unwrap();
        fs::create_dir_all(d.join("private")).unwrap();
        fs::write(d.join("private/glossary.yaml"), "terms:\n  - term: golden goose\n    means: Client\n").unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["-c", "user.name=Priya Shah", "-c", "user.email=p@localhost", "commit", "-qm", "Partner"]);
        let ov = files_at(&repo, &r, &d).unwrap();
        assert_eq!(ov.get("types/partner.yaml"), Some(&None), "added after: gone at the release");
        assert_eq!(ov.get("private/glossary.yaml"), Some(&None), "private/ never");
        assert!(matches!(ov.get("types/client.yaml"), Some(Some(_))));
        let main = crate::spaces::Loaded::open(&d, false).unwrap();
        let v = view(&main, &repo, &r).unwrap();
        assert!(v.ont.types.contains_key("Client") && !v.ont.types.contains_key("Partner"));
        assert!(Arc::ptr_eq(&v, &view(&main, &repo, &r).unwrap()), "kept");
        let s = since(&main, &v, &r);
        assert_eq!(s["changes_since"], 1, "{}", s);
        assert_eq!(s["changed"], json!(["Partner"]), "the private word is never named: {}", s);
        assert_eq!(since_words("main", &s), "main has 1 change since (Partner)");
        let (line, j) = summary_line(&main, &repo, &|t: &str| t.to_string(), "main").unwrap();
        assert!(line.starts_with("Latest release: December release, ") && line.contains("`main` has 1 change since (Partner)."), "{}", line);
        assert_eq!(j["changes_since"], 1);
        assert_eq!(text_at(&repo, &r, "types/partner.yaml").unwrap(), None);
        let _ = fs::remove_dir_all(&d);
    }
}
