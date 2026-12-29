//! My branch (specs/2026-12-15-my-branch.md): what a person's own AI saves becomes commits on that
//! person's branch, `drafts/<id>`, the one their page edits use. They and their AIs read it at once;
//! one Publish takes it to `main`, where everyone else reads.
//!
//! The branch is read as a list of saves, each a card on the Publish screen. A save is one commit
//! (an AI's save, or a page edit); what came after it about it is said in its commit's last lines:
//!
//! ```text
//! Corrects: s-c41d0e9b12      a corrected save (`replaces`): folded into the save it corrects
//! Takes out: s-c41d0e9b12     Take out: a revert inside the branch
//! Brings back: s-c41d0e9b12   Bring back: the revert of the revert
//! Published: s-3f2a91c0d4     on the commit that says which saves joined main (part of the branch was accepted)
//! Describes: s-c41d0e9b12     a person's new title and description for a save, on a commit that changes no file
//! ```
//!
//! A save's title and description (0.4.36) are its commit's body: `Title: …` alone on the first line, then the
//! description (`Said`). A correction's, or a `Describes:` commit's, take their place: the newest wins.
//!
//! Lorefile reads these only from a commit's last paragraph when every line of it is one of them, and a line
//! of a reason or a summary that reads like one is written another way (`edit::defang`): nobody makes a
//! save look taken out, or folds one into another, by what they write.
//!
//! A save's id is `s-` and the first 10 characters of its commit, so two servers in front of one bucket
//! never hand out the same one, and nothing is kept beside the history. The branch is never rewritten:
//! Take out, Bring back and a correction are new commits.

use crate::branch::{self, Draft, Repo};
use crate::history::{self, How};
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};

pub const CORRECTS: &str = "Corrects";
pub const TAKES_OUT: &str = "Takes out";
pub const BRINGS_BACK: &str = "Brings back";
pub const PUBLISHED: &str = "Published";
/// A person's new title and description for a save (0.4.36): a commit that changes no file.
pub const DESCRIBES: &str = "Describes";

/// The words Lorefile alone writes at the end of a commit's message.
pub const MARKERS: [&str; 6] = [CORRECTS, TAKES_OUT, BRINGS_BACK, PUBLISHED, DESCRIBES, "Lorefile-Save"];

/// A save's title, at most this many characters, one line (0.4.36).
pub const TITLE_MAX: usize = 100;
/// A save's description (an AI's `reason`), at most this many characters, cut at a sentence end (0.4.36).
pub const DESCRIPTION_MAX: usize = 1500;
/// The same, as people read it.
pub const DESCRIPTION_MAX_WORDS: &str = "1,500";
/// How a save's title starts its commit's body: alone on the first line.
const TITLE: &str = "Title:";

/// What is said of a save (0.4.36): a title and a description, as the save's commit keeps them. The subject
/// stays Lorefile's own sentence (`summary`); the body starts with `Title: …` alone on its first line when there
/// is a title, then the description.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    pub title: String,
    pub description: String,
    /// The description was longer than `DESCRIPTION_MAX` and was cut.
    pub cut: bool,
}

impl Said {
    /// From what was sent: the title on one line, the description with its lines kept, both without invisible
    /// characters.
    pub fn new(title: Option<&str>, description: &str) -> Said {
        let title = one_line(&visible(title.unwrap_or("")), TITLE_MAX);
        let kept = visible(&description.replace("\r\n", "\n").replace('\r', "\n"));
        let lines: Vec<&str> = kept.lines().map(str::trim_end).collect();
        let (description, cut) = cut_at_sentence(lines.join("\n").trim(), DESCRIPTION_MAX);
        Said { title, description, cut }
    }

    /// The commit's body. A description whose first line reads like a title is written another way, so
    /// nobody's words become a title by accident.
    pub fn body(&self) -> String {
        let d = match self.description.strip_prefix(TITLE) {
            Some(_) => format!("· {}", self.description),
            None => self.description.clone(),
        };
        match (self.title.is_empty(), d.is_empty()) {
            (true, _) => d,
            (false, true) => format!("{} {}", TITLE, self.title),
            (false, false) => format!("{} {}\n\n{}", TITLE, self.title, d),
        }
    }

    /// Read back from a commit's body (its markers taken off already).
    pub fn read(body: &str) -> Said {
        let b = body.trim();
        let (first, rest) = b.split_once('\n').unwrap_or((b, ""));
        match first.strip_prefix(TITLE) {
            Some(t) if rest.is_empty() || rest.starts_with('\n') => Said { title: t.trim().to_string(), description: rest.trim().to_string(), cut: false },
            _ => Said { title: String::new(), description: b.to_string(), cut: false },
        }
    }
}

/// Text without its invisible characters: a tab is a space, a line end stays; an emoji's joiner (U+200D) and its
/// style mark (U+FE0F) are kept, so 👩‍💻 stays one picture.
fn visible(text: &str) -> String {
    text.chars().filter_map(|c| match c {
        '\t' => Some(' '),
        '\n' | '\u{200D}' | '\u{FE0F}' => Some(c),
        c if crate::ontology::invisible(c) => None,
        c => Some(c),
    }).collect()
}

/// Text on one line, at most `max` characters, cut at a word with "…".
fn one_line(text: &str, max: usize) -> String {
    let words: Vec<&str> = text.split(char::is_whitespace).filter(|w| !w.is_empty()).collect();
    let line = words.join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let mut out = String::new();
    for w in words {
        if out.chars().count() + w.chars().count() + 2 > max {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    if out.is_empty() {
        out = line.chars().take(max - 1).collect();
    }
    out.push('…');
    out
}

/// `text` when it is at most `max` characters; else cut at the last sentence end (or line end) before `max`,
/// or at a word with "…" when there is none in its second half. `true` when it was cut.
fn cut_at_sentence(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let head: String = text.chars().take(max).collect();
    // the character after each one in the whole text, so a "3." cut from "3.14" is no sentence end
    let mut ends = head.char_indices().filter(|(i, c)| {
        let next = text[i + c.len_utf8()..].chars().next();
        (matches!(c, '.' | '!' | '?' | '。' | '！' | '？') && next.is_none_or(char::is_whitespace)) || *c == '\n'
    });
    match ends.next_back().map(|(i, c)| i + c.len_utf8()).filter(|i| *i >= head.len() / 2) {
        Some(end) => (head[..end].trim_end().to_string(), true),
        None => {
            // room for the "…": at most `max` characters in all
            let room: String = head.chars().take(max - 1).collect();
            let cut = room.rfind(char::is_whitespace).filter(|i| *i >= room.len() / 2).unwrap_or(room.len());
            (format!("{}…", room[..cut].trim_end()), true)
        }
    }
}

/// What the person's page calls it, and what every answer about it says (decision 11).
pub const WORDS: &str = "in your branch, not yet published";

/// Whether `s` is a save's id: `s-` and ten hex digits.
pub fn is_id(s: &str) -> bool {
    s.len() == 12 && s.starts_with("s-") && s[2..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The id of the save a commit makes.
pub fn id_of(commit: &str) -> String {
    format!("s-{}", &commit[..commit.len().min(10)])
}

/// Whether a line reads like one of Lorefile's own last lines (`Corrects: …`), whatever follows.
pub fn is_marker(line: &str) -> bool {
    let l = line.trim_start();
    MARKERS.iter().any(|m| l.strip_prefix(m).is_some_and(|r| r.trim_start().starts_with(':')))
}

/// A commit's last paragraph when every line of it is one of Lorefile's own (`Corrects: s-…`); else nothing.
fn trailer_block(body: &str) -> &str {
    let last = body.trim_end().rsplit("\n\n").next().unwrap_or("").trim();
    let ok = !last.is_empty() && last.lines().all(|l| is_marker(l) && l.split_once(':').is_some_and(|(_, r)| r.split(',').all(|id| is_id(id.trim()))));
    if ok { last } else { "" }
}

/// A commit's body without Lorefile's own last lines.
fn without_trailers(body: &str) -> &str {
    let block = trailer_block(body);
    body.trim_end().strip_suffix(block).unwrap_or(body).trim()
}

/// The ids a commit's message says after `key: ` in its last lines (`Published: s-…, s-…`).
pub fn said(body: &str, key: &str) -> Vec<String> {
    trailer_block(body)
        .lines()
        .filter_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix(':')))
        .flat_map(|r| r.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>())
        .filter(|s| is_id(s))
        .collect()
}

/// The line a commit's message ends with for one id.
pub fn trailer(key: &str, ids: &[String]) -> String {
    format!("{}: {}", key, ids.join(", "))
}

/// One save on a person's branch, as its card shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Save {
    pub id: String,
    /// Its number on the branch, from 1, in the order the saves were made.
    pub n: usize,
    /// Its own commit, then each correction's, oldest first.
    pub commits: Vec<String>,
    /// The same, each with the commit before it and the files it changed: what laying the save on, or taking
    /// it off, does one step at a time, so another save made in between is never part of it.
    #[serde(skip)]
    pub steps: Vec<Step>,
    /// The commit just before its first: what Take out goes back to.
    pub before: String,
    /// Who made it, as its commit says: an AI's label (`agent via MCP (connection "ChatGPT", …)`) or a person.
    pub via: String,
    /// "ChatGPT", "Priya Shah": who made it, in words.
    pub who: String,
    pub at: String,
    /// Lorefile's own sentence for it: its first commit's subject.
    pub summary: String,
    /// What its maker titled it (0.4.36), the newest one said: empty when nobody did.
    pub title: String,
    /// Its description: the maker's `reason`, or the newest a correction or a person's edit said.
    pub reason: String,
    /// Who wrote the title and description when a person edited them (0.4.36); `None`: its maker did. A person's
    /// words stay until a person edits them again: an AI's correction never takes their place.
    pub words_by: Option<String>,
    /// The files it changed, relative to the space (the grades file left out).
    pub files: Vec<String>,
    /// What each correction said, oldest first.
    pub corrected: Vec<String>,
    /// Taken out: still on the branch, no longer in what its person and their AIs read.
    pub out: bool,
    /// Joined main already (part of the branch was accepted).
    pub published: bool,
}

/// One commit of a save: (the commit before it, the commit, the files it changed).
#[derive(Debug, Clone)]
pub struct Step {
    pub parent: String,
    pub commit: String,
    pub files: Vec<String>,
}

impl Save {
    pub fn live(&self) -> bool {
        !self.out && !self.published
    }

    pub fn by_agent(&self) -> bool {
        crate::review::big::is_agent(&self.via)
    }
}

/// Who made a commit, in words: the AI app's name for an AI, the person's name for a person.
pub fn who(via: &str) -> String {
    // the words every screen uses (0.4.21): "ChatGPT for priyashah at harborpine.example" here, where People
    // isn't at hand; "ChatGPT for Priya Shah" where it is (`cards`, `publish_some`)
    crate::review::who_for(via, &[])
}

/// Which branch, in words (0.4.21): "Your branch" for your own, "Priya Shah's branch" for another person's, "a
/// suggestion" for an agent's proposal, "an import" for a bulk import. The git name stays in the answers' `branch`.
pub fn branch_words(branch: &str, own: bool, whose: Option<&str>) -> String {
    match branch.split('/').next() {
        Some("proposals") => "a suggestion".into(),
        Some("imports") => "an import".into(),
        Some("drafts") if own => "Your branch".into(),
        Some("drafts") => match whose.map(str::trim).filter(|w| !w.is_empty()) {
            Some(w) => format!("{}'s branch", w),
            None => "a person's branch".into(),
        },
        _ => branch.to_string(),
    }
}

/// Every save on the branch, in the order they were made, with what came after each folded in.
pub fn saves(repo: &Repo, d: &Draft) -> Result<Vec<Save>, String> {
    let range = format!("{}..{}", d.base, d.tip);
    let mut rows = history::current().log(&repo.top, &history::LogAsk { rev: &range, names: true, ..Default::default() }, How::Plumb)?;
    rows.reverse();
    let mut out: Vec<Save> = Vec::new();
    let find = |out: &mut Vec<Save>, id: &str| out.iter().position(|s| s.id == id);
    for e in rows {
        let body = e.body.as_str();
        // a merge: lining the branch up with main; it may say which saves joined main
        if e.parents.len() > 1 {
            for id in said(body, PUBLISHED) {
                if let Some(i) = find(&mut out, &id) {
                    out[i].published = true;
                }
            }
            continue;
        }
        let files: Vec<String> = e.files.iter().filter_map(|f| repo.rel(f)).filter(|f| !crate::edit::is_trust_file(f)).collect();
        // which saves joined main (a part of the branch was accepted): a commit that changes nothing
        let published = said(body, PUBLISHED);
        if !published.is_empty() {
            for id in published {
                if let Some(i) = find(&mut out, &id) {
                    out[i].published = true;
                }
            }
            continue;
        }
        if let Some(id) = said(body, TAKES_OUT).into_iter().next() {
            if let Some(i) = find(&mut out, &id) {
                out[i].out = true;
            }
            continue;
        }
        if let Some(id) = said(body, BRINGS_BACK).into_iter().next() {
            if let Some(i) = find(&mut out, &id) {
                out[i].out = false;
            }
            continue;
        }
        // a person's new title and description (0.4.36): both take the place of what was said, on a commit that
        // changes no file (a commit that changes files is never one, whatever its last lines say)
        if let Some(id) = said(body, DESCRIBES).into_iter().next().filter(|_| files.is_empty()) {
            if let Some(i) = find(&mut out, &id) {
                let words = Said::read(without_trailers(body));
                let s = &mut out[i];
                s.title = words.title;
                s.reason = words.description;
                s.words_by = Some(who(&e.author));
            }
            continue;
        }
        if let Some(id) = said(body, CORRECTS).into_iter().next() {
            if let Some(i) = find(&mut out, &id) {
                let s = &mut out[i];
                s.commits.push(e.id.clone());
                s.steps.push(Step { parent: e.parents.first().cloned().unwrap_or_default(), commit: e.id.clone(), files: files.clone() });
                s.corrected.push(e.subject.clone());
                // what the correction says of itself takes the place of what its AI said before (0.4.36); words the
                // person wrote on the page stay until the person edits them again
                let words = Said::read(without_trailers(body));
                if s.words_by.is_none() {
                    if !words.title.is_empty() {
                        s.title = words.title;
                    }
                    if !words.description.is_empty() && words.description != e.subject.trim() {
                        s.reason = words.description;
                    }
                }
                for f in files {
                    if !s.files.contains(&f) {
                        s.files.push(f);
                    }
                }
                continue;
            }
        }
        let id = id_of(&e.id);
        let words = Said::read(without_trailers(body));
        let before = e.parents.first().cloned().unwrap_or_default();
        let steps = vec![Step { parent: before.clone(), commit: e.id.clone(), files: files.clone() }];
        out.push(Save { id, n: 0, commits: vec![e.id.clone()], steps, before, who: who(&e.author), via: e.author.clone(), at: e.at.clone(), summary: e.subject.clone(), title: words.title, reason: words.description, words_by: None, files, corrected: vec![], out: false, published: false });
    }
    for (i, s) in out.iter_mut().enumerate() {
        s.n = i + 1;
    }
    Ok(out)
}

/// How many saves the branch holds that are not published and not taken out.
pub fn unpublished(saves: &[Save]) -> usize {
    saves.iter().filter(|s| s.live()).count()
}

/// One file's text after a save's change is laid on `now` (`forward`), or taken off it (back): a
/// three-way merge, line by line and else by value. `Err` names the file when the two can't be told apart.
pub(crate) fn lay(now: Option<&str>, from: Option<&str>, to: Option<&str>, file: &str) -> Result<Option<String>, String> {
    if now == from {
        return Ok(to.map(str::to_string));
    }
    if now == to || from == to {
        return Ok(now.map(str::to_string));
    }
    match (now, from, to) {
        (Some(n), Some(f), Some(t)) => crate::lineup::line_up(n, f, t).map(Some).map_err(|_| file.to_string()),
        (Some(n), None, Some(t)) => crate::lineup::by_value(n, "{}\n", t).map(Some).map_err(|_| file.to_string()),
        _ => Err(file.to_string()),
    }
}

/// The texts of a save's files at the tip with the save laid on (`forward`) or taken off: each of its commits
/// in turn (taken off newest first), by that commit's own change alone.
fn moved(repo: &Repo, tip: &str, s: &Save, forward: bool) -> Result<Vec<(String, Option<String>)>, String> {
    let mut texts: HashMap<String, Option<String>> = repo.read(tip, &s.files)?;
    let steps: Vec<&Step> = if forward { s.steps.iter().collect() } else { s.steps.iter().rev().collect() };
    for st in steps {
        lay_step(repo, st, forward, &mut texts)?;
    }
    Ok(s.files.iter().map(|f| (f.clone(), texts.get(f).cloned().flatten())).collect())
}

/// The texts of a save's files with that save taken off the branch, for a correction that sends the whole of it again
/// (0.4.38). `Err` names the files a later save changed in the same lines.
pub fn without(repo: &Repo, d: &Draft, s: &Save) -> Result<Vec<(String, Option<String>)>, String> {
    moved(repo, &d.tip, s, false)
}

/// One commit's change laid on these texts (`forward`), or taken off them. `Err` names the files that clash.
fn lay_step(repo: &Repo, st: &Step, forward: bool, texts: &mut HashMap<String, Option<String>>) -> Result<(), String> {
    let (before, after) = (repo.read(&st.parent, &st.files)?, repo.read(&st.commit, &st.files)?);
    let mut clash = Vec::new();
    for f in &st.files {
        let (b, a) = (before.get(f).cloned().flatten(), after.get(f).cloned().flatten());
        let (from, to) = if forward { (b, a) } else { (a, b) };
        let now = texts.get(f).cloned().flatten();
        match lay(now.as_deref(), from.as_deref(), to.as_deref(), f) {
            Ok(t) => {
                texts.insert(f.clone(), t);
            }
            Err(f) => clash.push(f),
        }
    }
    if clash.is_empty() { Ok(()) } else { Err(clash.join(" and ")) }
}

/// The errors a space has with these files over main: (code, message, file).
fn errors_with(root: &std::path::Path, d: &Draft, files: &[(String, Option<String>)]) -> Result<HashSet<(String, String, String)>, String> {
    let mut ov = d.overrides();
    for (f, t) in files {
        ov.insert(f.clone(), t.clone());
    }
    let (_, report) = crate::compose::on_branch(&d.id, || crate::edit::check_many(root, &ov)).map_err(|e| format!("{:#}", e))?;
    Ok(report.diags.iter().filter(|x| x.level == crate::validate::Level::Error).map(|x| (x.code.to_string(), x.message.clone(), x.file.clone())).collect())
}

/// Take out one save: a revert of it, committed on the branch ("Take out: …"). It leaves what its
/// person's AIs read at once. Refused, naming both, when a later save needs it (decision 14).
pub fn take_out(repo: &Repo, d: &Draft, id: &str, by: &str) -> Result<String, String> {
    let all = saves(repo, d)?;
    let Some(s) = all.iter().find(|s| s.id == id) else { return Err(format!("There is no save {} on this branch.", id)) };
    if s.out {
        return Err(format!("Save {} is taken out already.", s.n));
    }
    if s.published {
        return Err(format!("Save {} joined main already: it can't be taken out of the branch.", s.n));
    }
    let files = moved(repo, &d.tip, s, false).map_err(|f| format!("Save {} can't be taken out by itself: a later save changed the same lines of {}. Take that one out first.", s.n, f))?;
    let root = repo.space_dir();
    let had = errors_with(&root, d, &[])?;
    let now = errors_with(&root, d, &files)?;
    let new: Vec<&(String, String, String)> = now.iter().filter(|e| !had.contains(*e)).collect();
    if let Some(first) = new.first() {
        let files_of: HashSet<&String> = new.iter().map(|e| &e.2).collect();
        let needs: Vec<&Save> = all.iter().filter(|x| x.n > s.n && x.live() && x.files.iter().any(|f| files_of.contains(f))).collect();
        let why = first.1.trim_end_matches('.');
        return Err(match needs.as_slice() {
            [] => format!("Taking out save {} would leave your branch with an error ({}), so it stays.", s.n, why),
            [one] => format!("Save {} needs save {} ({}): take both out, or neither.", one.n, s.n, why),
            many => format!("Saves {} need save {} ({}): take them out first, or leave it.", many.iter().map(|x| x.n.to_string()).collect::<Vec<_>>().join(" and "), s.n, why),
        });
    }
    commit_on(repo, d, &files, by, &taken_out(s))
}

/// The message of the commit that takes a save out.
pub(crate) fn taken_out(s: &Save) -> String {
    format!("Take out: {}\n\n{}", s.summary, trailer(TAKES_OUT, std::slice::from_ref(&s.id)))
}

/// Bring back a save that was taken out: the revert of its revert.
pub fn bring_back(repo: &Repo, d: &Draft, id: &str, by: &str) -> Result<String, String> {
    let all = saves(repo, d)?;
    let Some(s) = all.iter().find(|s| s.id == id) else { return Err(format!("There is no save {} on this branch.", id)) };
    if !s.out {
        return Err(format!("Save {} is in your branch already.", s.n));
    }
    let files = moved(repo, &d.tip, s, true).map_err(|f| format!("Save {} can't come back by itself: a later save changed the same lines of {}.", s.n, f))?;
    let root = repo.space_dir();
    let had = errors_with(&root, d, &[])?;
    let now = errors_with(&root, d, &files)?;
    if let Some(e) = now.iter().find(|e| !had.contains(*e)) {
        return Err(format!("Bringing back save {} would leave your branch with an error ({}), so it stays out.", s.n, e.1.trim_end_matches('.')));
    }
    let message = format!("Bring back: {}\n\n{}", s.summary, trailer(BRINGS_BACK, std::slice::from_ref(&s.id)));
    commit_on(repo, d, &files, by, &message)
}

/// A person's new title and description for a save (0.4.36): a commit that changes no file, its body the new
/// words and its last line `Describes: s-…`. The newest words win, whoever wrote them.
pub fn describe(repo: &Repo, d: &Draft, id: &str, words: &Said, by: &str) -> Result<String, String> {
    let all = saves(repo, d)?;
    let Some(s) = all.iter().find(|s| s.id == id) else { return Err(format!("There is no save {} on this branch.", id)) };
    if s.published {
        return Err(format!("Save {} joined main already: its words are in main's history now.", s.n));
    }
    if s.title == words.title && s.reason == words.description {
        return Err(format!("Save {}'s title and description are as they were: nothing to save.", s.n));
    }
    let body = crate::edit::defang(&words.body());
    let mut message = format!("Edited the title and description of \"{}\"", crate::edit::defang(&s.summary).trim_end_matches('.'));
    if !body.trim().is_empty() {
        message.push_str("\n\n");
        message.push_str(body.trim());
    }
    message.push_str("\n\n");
    message.push_str(&trailer(DESCRIBES, std::slice::from_ref(&s.id)));
    commit_on(repo, d, &[], by, &message)
}

/// One file a save changed, as its card's Files show it (0.4.36): its text before and after (`None`: no file).
#[derive(Debug, Clone, Serialize)]
pub struct FileChange {
    pub file: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Where a save's Files were laid (0.4.36): on main as it is now, as Publish would write it; on the branch just before
/// the save, which it builds on (an earlier save of the branch changed the same lines); on the branch just before it
/// while main changed the same lines since; or, when even that clashes, the file before the save and after its last
/// correction, which may hold another save's change to the same file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilesOn {
    Main,
    Branch,
    MainMoved,
    Mixed,
}

impl FilesOn {
    pub fn word(self) -> &'static str {
        match self {
            FilesOn::Main => "main",
            FilesOn::Branch => "branch",
            FilesOn::MainMoved => "main_moved",
            FilesOn::Mixed => "mixed",
        }
    }
}

/// These files' texts at `rev`, with the save's own changes to them laid on, one commit at a time.
fn laid_own(repo: &Repo, rev: &str, s: &Save, files: &[String]) -> Result<HashMap<String, Option<String>>, String> {
    let mut texts = repo.read(rev, files)?;
    for st in &s.steps {
        let mine: Vec<String> = st.files.iter().filter(|f| files.contains(f)).cloned().collect();
        if !mine.is_empty() {
            lay_step(repo, &Step { parent: st.parent.clone(), commit: st.commit.clone(), files: mine }, true, &mut texts)?;
        }
    }
    Ok(texts)
}

/// What a save alone does to each file it changed (0.4.36), its first `max` files by path and how many more: the
/// text before and after, laid where `FilesOn` says, so another save on the same file is never part of it but in
/// the last, said case.
pub fn save_files(repo: &Repo, d: &Draft, s: &Save, max: usize) -> Result<(Vec<FileChange>, FilesOn, usize), String> {
    let mut files = s.files.clone();
    files.sort();
    let more = files.len().saturating_sub(max);
    files.truncate(max);
    let head = repo.head()?;
    let (mut before, mut after, on) = match laid_own(repo, &head, s, &files) {
        Ok(after) => (repo.read(&head, &files)?, after, FilesOn::Main),
        Err(_) => match laid_own(repo, &s.before, s, &files) {
            Ok(after) => {
                // main's texts of these files as the branch began: the same means an earlier save of the branch
                let moved = repo.read(&head, &files)? != repo.read(&d.base, &files)?;
                (repo.read(&s.before, &files)?, after, if moved { FilesOn::MainMoved } else { FilesOn::Branch })
            }
            Err(_) => {
                let last = s.commits.last().cloned().unwrap_or_default();
                (repo.read(&s.before, &files)?, repo.read(&last, &files)?, FilesOn::Mixed)
            }
        },
    };
    let out = files.into_iter().map(|file| FileChange { before: before.remove(&file).flatten(), after: after.remove(&file).flatten(), file }).collect();
    Ok((out, on, more))
}

/// The lines a commit that brings saves to main says of them (0.4.36): each save's id, who made it and, by its title
/// when it has one, what it does, so main's history reads like merged pull requests. Who made each is said in the
/// page's words, its sign-in kept beside a person People ties it to.
pub fn said_of(chosen: &[&Save], loaded: &crate::ontology::Ontology) -> String {
    // who made each save, in the words the page shows: a person People names, never an app's sign-in label (0.4.21)
    let mut names = crate::people::named(loaded);
    // two sign-ins among these saves that spell one person are tied to neither (0.4.21 review)
    for s in chosen {
        crate::review::add_signin(&crate::review::who_for(&s.via, &[]), &mut names);
    }
    // the lasting record keeps the sign-in beside the person it was tied to: "ChatGPT for Priya Shah, as priyashah at
    // harborpine.example" (0.4.21 review); screens tie it, the commit never loses who signed in
    let maker = |via: &str| {
        let (tied, raw) = (crate::review::who_for(via, &names), crate::review::who_for(via, &[]));
        match raw.rsplit_once(" for ").map(|(_, s)| s.trim()).filter(|s| tied != raw && crate::people::signin_local(s).is_some()) {
            Some(signin) => format!("{}, as {}", tied, signin),
            None => tied,
        }
    };
    // each save by its title when it has one (0.4.36), so main's history reads like merged pull requests
    let said = |s: &Save| if s.title.is_empty() { crate::edit::defang(&s.summary) } else { format!("{} ({})", crate::edit::defang(&s.title), crate::edit::defang(&s.summary)) };
    // the words' writer too, when a person rewrote them: the record never passes them off as the AI's
    let words_by = |s: &Save| s.words_by.as_ref().map(|w| format!(", words by {}", crate::edit::defang(w))).unwrap_or_default();
    chosen.iter().map(|s| format!("{} ({}{}): {}", s.id, maker(&s.via), words_by(s), said(s))).collect::<Vec<_>>().join("\n")
}

/// A commit on the branch's tip with these files, the ref moved only if nobody saved meanwhile.
fn commit_on(repo: &Repo, d: &Draft, files: &[(String, Option<String>)], by: &str, message: &str) -> Result<String, String> {
    let lock = crate::edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let commit = repo.commit(&d.tip, &[&d.tip], files, by, None, message)?;
    repo.set(&d.refname, &commit, Some(&d.tip)).map_err(|e| if e.contains("but expected") || e.contains("reference already exists") { "your branch changed while this was done (another tab, or your AI saved); look again and try once more".to_string() } else { e })?;
    Ok(commit)
}

/// The files a set of saves writes on `main` as it is now: each save's commits laid on in order, each by its
/// own change alone. `Err` names a file main changed in the same lines.
pub fn laid_on_main(repo: &Repo, saves: &[&Save]) -> Result<Vec<(String, Option<String>)>, String> {
    let head = repo.head()?;
    let mut texts: HashMap<String, Option<String>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for s in saves {
        let missing: Vec<String> = s.files.iter().filter(|f| !texts.contains_key(*f)).cloned().collect();
        // in the save's own order, never a map's: the same answer every time (0.4.36 review)
        let mut read = repo.read(&head, &missing)?;
        for f in missing {
            texts.insert(f.clone(), read.remove(&f).flatten());
            order.push(f);
        }
        for st in &s.steps {
            lay_step(repo, st, true, &mut texts)?;
        }
    }
    Ok(order.into_iter().map(|f| {
        let t = texts.remove(&f).flatten();
        (f, t)
    }).collect())
}

/// Part of a branch joins main (Part 4): the saves `keep` names, laid on main as it is now, written through the
/// save gate as one commit, accepted and graded by `by`. Its author is the AI that made them when one did all
/// of them (else `author`, the branch's person), and its message names each save and who made it. Then a commit
/// on the branch says which saves joined main (`Published:`), and the branch is lined up with the new main:
/// the rest stays on it, still read by its person's AIs. When nothing is left, the branch goes.
#[allow(clippy::too_many_arguments)] // the space, the branch and who; a struct would only rename them
pub fn publish_some(root: &std::path::Path, cfg: crate::edit::EditConfig, repo: &Repo, d: &Draft, all: &[Save], keep: &[String], before: &crate::validate::Report, by: &str, author: &str, loaded: &crate::ontology::Ontology, line: &str) -> crate::edit::Outcome {
    let chosen: Vec<&Save> = all.iter().filter(|s| s.live() && keep.contains(&s.id)).collect();
    if chosen.is_empty() {
        return crate::edit::Outcome::refuse("", "none of these saves can be published now");
    }
    let files = match laid_on_main(repo, &chosen) {
        Ok(f) => f,
        Err(f) if crate::edit::is_silent(&f) => return crate::edit::Outcome::refuse("", crate::edit::git_silent_save()),
        Err(f) => return crate::edit::Outcome::refuse(&f, format!("{} changed on {} in the same lines as these saves since the branch began: press Update my branch, then publish again.", f, repo.main)),
    };
    let ids: Vec<String> = chosen.iter().map(|s| s.id.clone()).collect();
    join_main(root, cfg, repo, d, &chosen, &files, before, by, author, loaded, line, &|now, words| {
        // first, said on the branch: which saves joined main, whatever lining it up says after
        commit_on(repo, now, &[], by, &format!("Joined {}: {}\n\n{}", repo.main, words, trailer(PUBLISHED, &ids)))?;
        // then what is left, read again: a save that came in meanwhile is never thrown away
        let Some(now) = branch::draft(repo, &now.id)? else { return Ok(()) };
        let left = saves(repo, &now)?.iter().filter(|s| s.live()).count();
        if left == 0 { branch::discard(repo, &now) } else { branch::update(repo, &now, by).map(|_| ()) }
    })
}

/// Part of a branch joins main by what it writes, not by its saves (0.4.38, a space that gains and loses in one change of
/// spaces): `files` go to main, and the branch goes on from there with `rest`, its own texts. `whole`: the saves nothing
/// is left of on the branch; `named`: those its commit names.
#[allow(clippy::too_many_arguments)] // as `publish_some`
pub fn publish_texts(root: &std::path::Path, cfg: crate::edit::EditConfig, repo: &Repo, d: &Draft, files: &[(String, Option<String>)], rest: &[(String, Option<String>)], named: &[&Save], whole: &[String], before: &crate::validate::Report, by: &str, loaded: &crate::ontology::Ontology, line: &str) -> crate::edit::Outcome {
    join_main(root, cfg, repo, d, named, files, before, by, by, loaded, line, &|now, _| {
        if now.tip != d.tip {
            return Err("your branch changed while this was done".into());
        }
        // its own texts as they are, and its grades as Update my branch lines them up
        let mut grades = now.clone();
        grades.files.retain(|(f, _)| crate::edit::is_trust_file(f));
        let mut all = branch::lined_up(repo, &grades)?.files;
        all.extend(rest.iter().cloned());
        let said = if whole.is_empty() { String::new() } else { format!("\n\n{}", trailer(PUBLISHED, whole)) };
        let c = repo.commit(&now.head, &[&now.tip, &now.head], &all, by, None, &format!("Update the branch with {}{}", repo.main, said))?;
        repo.set(&now.refname, &c, Some(&now.tip))
    })
}

/// `files` written to main through the save gate as one commit that names `chosen`, then `then`: what the branch is after.
#[allow(clippy::too_many_arguments)] // as `publish_some`
fn join_main(root: &std::path::Path, cfg: crate::edit::EditConfig, repo: &Repo, d: &Draft, chosen: &[&Save], files: &[(String, Option<String>)], before: &crate::validate::Report, by: &str, author: &str, loaded: &crate::ontology::Ontology, line: &str, then: &dyn Fn(&Draft, &str) -> Result<(), String>) -> crate::edit::Outcome {
    let via = chosen.first().map(|s| s.via.clone()).filter(|v| chosen.iter().all(|s| s.via == *v)).unwrap_or_else(|| author.to_string());
    let body = said_of(chosen, loaded);
    let note = crate::edit::Note { via: &via, summary: line, reason: &body, accepted_by: Some(by), loaded: Some(loaded), ..Default::default() };
    let n = chosen.len();
    let words = format!("{} save{}", n, if n == 1 { "" } else { "s" });
    let mut out = crate::edit::apply_files(root, cfg, before, files, &note, Some(("publish", &words)));
    if !out.written {
        return out;
    }
    let lined = branch::draft(repo, &repo.id_of(&d.branch)).and_then(|now| now.map_or(Ok(()), |now| then(&now, &words)));
    if let Err(e) = lined {
        out.git_error = Some(format!("{} joined main; the rest of the branch could not be lined up with it ({}): its person presses Update my branch", words, e));
    }
    out
}

/// The names the branch adds or changes, each with the save that last touched where it lives: what every
/// read answer marks "in your branch, not yet published".
pub fn marks(main: &crate::ontology::Ontology, view: &crate::ontology::Ontology, saves: &[Save]) -> HashMap<String, Json> {
    let live: Vec<&Save> = saves.iter().filter(|s| s.live()).collect();
    let mut out = HashMap::new();
    if live.is_empty() {
        return out;
    }
    for c in crate::review::compare_whole(main, view) {
        let name = c["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() || c["op"] == "remove" {
            continue;
        }
        let file = view.describe(&name).and_then(|j| j["file"].as_str().map(str::to_string));
        let s = file.as_ref().and_then(|f| live.iter().rev().find(|s| s.files.contains(f))).or(live.last()).copied();
        if let Some(s) = s {
            out.insert(name.clone(), mark(s));
        }
    }
    out
}

/// What an answer says of something from the branch.
pub fn mark(s: &Save) -> Json {
    json!({ "save": s.id, "words": WORDS, "by": s.who, "at": s.at })
}

/// Whether a reviewer's Accept leaves this card on the branch: the space's policy denies it to an agent, or it
/// asks for more people than the branch's person, who asked, and the reviewer. The page holds the same ones.
pub fn held_from_review(card: &Json) -> bool {
    card["denied"].is_array() || card["approvers"].as_u64().is_some_and(|n| n > 2)
}

/// Whether the person's own Publish leaves this card on the branch: denied, or a second person must say yes
/// (Ask for review: their Accept is the second).
pub fn held_from_publish(card: &Json) -> bool {
    card["denied"].is_array() || card["approvers"].as_u64().is_some_and(|n| n > 1)
}

/// The cards of a branch for the Publish screen: each save, what it needs, what the policy says.
pub fn cards(repo: &Repo, d: &Draft, all: &[Save], main: &crate::ontology::Ontology) -> Vec<Json> {
    let root = repo.space_dir();
    let mut names = crate::people::named(main);
    // two sign-ins on this branch that spell one person are tied to neither (0.4.21 review)
    for s in all {
        crate::review::add_signin(&crate::review::who_for(&s.via, &[]), &mut names);
    }
    all.iter()
        .map(|s| {
            let mut j = json!(s);
            j["agent"] = json!(s.by_agent());
            // "ChatGPT for Priya Shah", and a sign-in People can't tie to a person (0.4.21)
            let (who, unsure) = crate::review::who_for_unsure(&s.via, &names);
            j["who"] = json!(who);
            // asked only where People can act on that name: a sign-in it has never seen would open "Nobody here is
            // called …" (0.4.21 review); the card then says the sign-in as it is
            if let Some(u) = unsure.filter(|u| main.people_seen().find(u).is_some()) {
                j["who_unsure"] = json!(u);
            }
            // the space's policy (#76): what it denies an agent can't be ticked; a second person's yes is asked
            if s.live() && s.by_agent() {
                // this save's own change, laid on main: another save in the same file is never judged for it
                let texts = laid_on_main(repo, &[s]).or_else(|_| repo.read(&d.tip, &s.files).map(|m| m.into_iter().collect()));
                if let Ok(texts) = texts {
                    let files: Vec<(String, String)> = texts.into_iter().filter_map(|(f, t)| t.map(|t| (f, t))).collect();
                    let judged = crate::policy::judge_files(&root, main, &files);
                    if !judged.denied.is_empty() {
                        j["denied"] = json!(judged.denied.iter().map(|d| d.split(". A person can").next().unwrap_or(d).trim_end_matches('.').to_string()).collect::<Vec<_>>());
                    }
                    if let Some((n, w)) = &judged.approvers {
                        j["approvers"] = json!(n);
                        j["approvers_say"] = json!(w);
                    }
                }
            }
            j
        })
        .collect()
}

/// main's fingerprint with a branch's tip mixed in: another branch, or another tip, is another version.
pub fn fp_with(fp: crate::spaces::Fingerprint, tip: &str) -> crate::spaces::Fingerprint {
    let h = tip.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    (fp.0, fp.1, fp.2 ^ ((h as u128) << 64 | h as u128))
}

/// A person's view, kept: main's state, the branch's tip, the view and what it marks (worked out when an AI
/// first reads it; the page keeps a view without), when it was last read, and about how much memory it takes
/// (`view_bytes`).
type Kept = (crate::spaces::Fingerprint, String, std::sync::Arc<crate::spaces::Loaded>, Option<std::sync::Arc<HashMap<String, Json>>>, std::time::Instant, usize);

/// A person's view and what in it comes from their branch.
pub type View = (std::sync::Arc<crate::spaces::Loaded>, std::sync::Arc<HashMap<String, Json>>);

static VIEWS: std::sync::LazyLock<std::sync::Mutex<HashMap<(std::path::PathBuf, String), Kept>>> = std::sync::LazyLock::new(Default::default);

/// The most people's views kept, for every space in the process together, however small.
const MOST_VIEWS: usize = 64;

/// The memory people's views may take together, in megabytes, unless `ServeOptions::view_memory_mb` says
/// otherwise (0.4.24): each view is a whole compiled copy of a space with a person's branch laid over it, about
/// 30 MB for a 1,000-entity space. 0.4.23 kept 64 for AIs and one more for every person on the page: 3.8 GB
/// for 64 people, past a 2 GB instance at about 30. 300 MB keeps about 10 views of a 1,000-entity space and 64
/// of a 100-entity one, and leaves a 2 GB instance room for the spaces themselves.
pub const VIEW_MEMORY_MB: u32 = 300;

static VIEW_BUDGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(VIEW_MEMORY_MB as usize * MB);

const MB: usize = 1024 * 1024;

/// Sets the memory people's views may take together, for the whole process (`ServeOptions::view_memory_mb`):
/// views are shared by every server and host in it, so the last one started with it sets it. Views kept past
/// it go at the next view worked out; 0 keeps none.
pub fn set_view_memory_mb(mb: u32) {
    VIEW_BUDGET.store(mb as usize * MB, std::sync::atomic::Ordering::Relaxed);
}

/// About how much memory a view of `ont` takes, in bytes, reckoned from what it holds (`view_counts`): its
/// definitions, its decisions and the values of its inline rows. Not measured as it runs: the numbers are a
/// view's live memory, counted with a counting allocator on 0.4.23 (`PER_DEFINITION`).
pub fn view_bytes(ont: &crate::ontology::Ontology) -> usize {
    let (definitions, decisions, cells) = view_counts(ont);
    BASE_BYTES + definitions * PER_DEFINITION + decisions * PER_DECISION + cells * PER_CELL
}

/// What a view is reckoned by (`view_bytes`): its definitions (each entity, field, link, guardrail, action,
/// metric and variant, function, word, source, known question and field set), its decisions, and the values
/// of its inline rows.
fn view_counts(ont: &crate::ontology::Ontology) -> (usize, usize, usize) {
    use crate::schema::PropertySpec;
    let (mut defs, mut decided, mut cells) = (0usize, 0usize, 0usize);
    for t in ont.types.values() {
        defs += 1 + t.properties.len() + t.relationships.len();
        decided += t.decided.len();
        cells += t.instances.iter().map(|r| r.len()).sum::<usize>();
        for p in t.properties.values() {
            if let PropertySpec::Full(p) = p {
                decided += p.decided.len();
            }
        }
        decided += t.source.as_ref().map_or(0, |s| s.decided.len()) + t.sample.as_ref().map_or(0, |s| s.decided.len());
    }
    for r in &ont.relationships {
        defs += 1 + r.properties.len();
        decided += r.decided.len();
    }
    for c in ont.constraints.values() {
        defs += 1;
        decided += c.decided.len();
    }
    for a in ont.actions.values() {
        defs += 1;
        decided += a.decided.len();
    }
    for m in ont.metrics.values() {
        defs += 1 + m.variants.len();
        decided += m.decided.len() + m.variants.iter().map(|v| v.decided.len()).sum::<usize>();
    }
    for f in ont.functions.values() {
        defs += 1;
        decided += f.decided.len();
    }
    for g in &ont.glossary {
        defs += 1;
        decided += g.decided.len();
    }
    for s in ont.sources.values() {
        defs += 1;
        decided += s.decided.len();
    }
    for q in ont.questions.values() {
        defs += 1;
        decided += q.decided.len();
    }
    defs += ont.field_sets.values().map(|s| 1 + s.properties.len()).sum::<usize>();
    (defs, decided, cells)
}

/// What a view holds, in bytes (`view_bytes`): a part whatever its size, then each definition, decision and
/// row value. Counted with a counting allocator, as the live memory one more person adds who saves on the page
/// and whose AI reads through their branch (`search`), on the report's made-up spaces: 100, 300 and 1,000
/// entities (2,858, 7,627 and 25,506 definitions) took 3.6, 9.1 and 29.6 MB a view; 20,000 decisions 10.3 MB
/// more; 20,000 rows of 4 values 12.6 MB more. macOS's own figure (RSS) is lower, as it compresses memory
/// nobody touches; Linux, where the app runs, does not.
const BASE_BYTES: usize = 320 * 1024;
const PER_DEFINITION: usize = 1_200;
const PER_DECISION: usize = 540;
const PER_CELL: usize = 165;

/// The space as a person and their AIs read it: main with their branch laid over it, and what in it comes from
/// the branch. Kept by the branch's tip, so a server that hasn't seen the tip compiles it once; the page's view
/// of the same branch (`serve::view_for`, `keep_page_view`) is the same one, kept once (0.4.24).
pub fn view(main: &std::sync::Arc<crate::spaces::Loaded>, d: &Draft, saves: &[Save]) -> Result<View, String> {
    view_with(main, d, saves, true)
}

/// `view`, reading the person's branch of each base only when `bases` (their own view); a reviewer's view of the branch
/// reads each base as it is live, what Accept publishes it against (the 0.4.33 security review).
pub fn view_with(main: &std::sync::Arc<crate::spaces::Loaded>, d: &Draft, saves: &[Save], bases: bool) -> Result<View, String> {
    let key = (main.dir.clone(), d.branch.clone());
    // kept by the branch's tips in the bases it reads too (0.4.33): a save there reaches this view
    let tips = if bases { format!("{}{}", d.tip, crate::compose::branch_tips(&main.dir, &d.id)) } else { format!("{}:live", d.tip) };
    let hit = {
        let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
        match v.get_mut(&key) {
            Some((fp, tip, l, m, read, _)) if *fp == main.fp && *tip == tips => {
                *read = std::time::Instant::now();
                match m {
                    Some(m) => return Ok((l.clone(), m.clone())),
                    None => Some(l.clone()),
                }
            }
            _ => None,
        }
    };
    let l = match hit {
        Some(l) => l,
        None => {
            let compile = || crate::edit::check_many(&main.dir, &d.overrides());
            let (ont, report) = if bases { crate::compose::on_branch(&d.id, compile) } else { compile() }.map_err(|e| format!("{:#}", e))?;
            std::sync::Arc::new(main.overlay(ont, report, fp_with(main.fp, &tips)))
        }
    };
    let m = std::sync::Arc::new(marks(&main.ont, &l.ont, saves));
    put(&main.dir, &d.branch, main.fp, &tips, l.clone(), Some(m.clone()));
    Ok((l, m))
}

/// A person's view of a space where they have no branch, but have one in a space it builds on (0.4.33): main, with each
/// base read as their branch has it. `None` when no base has their branch: main is their view. Kept as their views
/// are, by the bases' tips.
pub fn bases_view(main: &std::sync::Arc<crate::spaces::Loaded>, id: &str) -> Option<std::sync::Arc<crate::spaces::Loaded>> {
    let tips = crate::compose::branch_tips(&main.dir, id);
    if tips.is_empty() {
        return None;
    }
    let branch = format!("bases-of/{}", id);
    if let Some(v) = kept_view(&main.dir, &branch, main.fp, &tips) {
        return Some(v);
    }
    let (ont, report) = crate::compose::on_branch(id, || crate::edit::check_many(&main.dir, &crate::loader::Overrides::new())).ok()?;
    let v = std::sync::Arc::new(main.overlay(ont, report, fp_with(main.fp, &tips)));
    put(&main.dir, &branch, main.fp, &tips, v.clone(), None);
    Some(v)
}

/// What an answer marks as not yet published in a view of a space that reads a person's branch of its bases, with no
/// branch here (0.4.33 review): each definition that differs from main, as their branch's.
pub fn base_marks(main: &crate::ontology::Ontology, view: &crate::ontology::Ontology) -> HashMap<String, Json> {
    crate::review::compare_whole(main, view)
        .into_iter()
        .filter(|c| c["op"] != "remove")
        .filter_map(|c| c["name"].as_str().filter(|n| !n.is_empty()).map(|n| (n.to_string(), json!({ "words": WORDS, "base": true }))))
        .collect()
}

/// The most changes one save's card lists in each group, as the Review board caps its cards (`review/big.rs`).
const SAVE_CHANGES: usize = 50;

/// One save's changes (0.4.33): its files as they were just before it and just after its last correction, laid over
/// the rest of the branch, compared as the Review board compares (`review::compare_whole`). What changes a shared
/// shape (an entity other entities here are kinds of) comes first, whole, with before and after and its W197; the
/// rest as one line each. Each group is capped at `SAVE_CHANGES`.
pub fn save_changes(main: &crate::spaces::Loaded, repo: &Repo, d: &Draft, all: &[Save], id: &str, bases: bool) -> Result<Json, String> {
    let s = all.iter().find(|s| s.id == id).ok_or_else(|| format!("There is no save {} on this branch.", id))?;
    let ((b, _), (a, report)) = save_pair(main, repo, d, s, bases)?;
    let mut j = changes_between(&b, &a, &report, if s.title.is_empty() { None } else { Some(&s.title) });
    j["id"] = json!(s.id);
    j["n"] = json!(s.n);
    Ok(j)
}

/// The whole branch as one change (0.4.38, "All changes"): main against main with every save that is live on it, once per
/// definition, as it ends up. A save taken out or published already is no part of it. `bases` as in `save_changes`.
pub fn all_changes(main: &std::sync::Arc<crate::spaces::Loaded>, d: &Draft, all: &[Save], bases: bool) -> Result<Json, String> {
    let (v, _) = view_with(main, d, all, bases)?;
    let mut j = changes_between(&main.ont, &v.ont, &v.report, None);
    j["saves"] = json!(unpublished(all));
    j["corrected"] = json!(all.iter().filter(|s| s.live()).map(|s| s.corrected.len()).sum::<usize>());
    j["warnings_after"] = json!(v.report.diags.iter().filter(|x| x.level == crate::validate::Level::Warning).count());
    Ok(j)
}

/// The files of the whole branch, each once (0.4.38): every live save laid on main in order, as Publish writes them, its
/// first `max` by path. When main changed the same lines since, the branch as it stands against where it began.
pub fn all_files(repo: &Repo, d: &Draft, all: &[Save], max: usize) -> Result<(Vec<FileChange>, FilesOn, usize), String> {
    let live: Vec<&Save> = all.iter().filter(|s| s.live()).collect();
    let mut files: Vec<String> = live.iter().flat_map(|s| s.files.iter().cloned()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let head = repo.head()?;
    let (mut before, mut after, on) = match laid_on_main(repo, &live) {
        Ok(texts) => (repo.read(&head, &files)?, texts.into_iter().collect::<HashMap<_, _>>(), FilesOn::Main),
        Err(e) if crate::edit::is_silent(&e) => return Err(e),
        Err(_) => (repo.read(&d.base, &files)?, repo.read(&d.tip, &files)?, FilesOn::MainMoved),
    };
    // a file two saves changed and changed back is no change
    files.retain(|f| before.get(f) != after.get(f));
    let more = files.len().saturating_sub(max);
    files.truncate(max);
    Ok((files.into_iter().map(|file| FileChange { before: before.remove(&file).flatten(), after: after.remove(&file).flatten(), file }).collect(), on, more))
}

/// What changes between two states of a space, for the page: what changes a shared shape first and whole, the rest as one
/// line each, and all of it as the list a person reads (`changelist`).
fn changes_between(b: &crate::ontology::Ontology, a: &crate::ontology::Ontology, report: &crate::validate::Report, title: Option<&str>) -> Json {
    let changes = crate::review::compare_whole(b, a);
    let list = crate::changelist::of(b, a, &changes, title, None, crate::changelist::PAGE);
    let (shared_a, shared_b) = (a.shared_all(), b.shared_all());
    let w197: HashMap<String, String> = report.diags.iter().filter(|x| x.code == "W197").filter_map(|x| x.subject.as_ref().map(|s| (s.name.clone(), x.message.clone()))).collect();
    let (mut shared, mut rest) = (Vec::new(), Vec::new());
    for mut c in changes {
        let name = c["name"].as_str().unwrap_or("").to_string();
        if c["kind"] == "entity" && (shared_a.contains_key(&name) || shared_b.contains_key(&name)) {
            if let Some(m) = w197.get(&name) {
                c["w197"] = json!(m);
            }
            c["shared"] = json!(shared_a.get(&name).or_else(|| shared_b.get(&name)));
            shared.push(c);
        } else {
            let words = c["summary"].as_str().or_else(|| c["op"].as_str()).unwrap_or("changed").to_string();
            rest.push(json!({ "kind": c["kind"], "name": name, "label": c["label"], "words": words }));
        }
    }
    let (ns, nr) = (shared.len(), rest.len());
    shared.truncate(SAVE_CHANGES);
    rest.truncate(SAVE_CHANGES);
    json!({ "changelist": list, "shared": shared, "shared_more": ns.saturating_sub(SAVE_CHANGES), "rest": rest, "rest_more": nr.saturating_sub(SAVE_CHANGES) })
}

/// A space compiled, and its check.
type Compiled = (crate::ontology::Ontology, crate::validate::Report);

/// One save's files as they were just before it and just after its last correction, each laid over the rest of the
/// branch and compiled: what `save_changes` and `save_headline` compare. `bases`: read the person's branch of each
/// space this one builds on (their own view), or each as it is live (a reviewer's).
fn save_pair(main: &crate::spaces::Loaded, repo: &Repo, d: &Draft, s: &Save, bases: bool) -> Result<(Compiled, Compiled), String> {
    let last = s.commits.last().cloned().unwrap_or_else(|| d.tip.clone());
    let at = |rev: &str| -> Result<crate::loader::Overrides, String> {
        let texts = repo.read(rev, &s.files)?;
        let mut ov = d.overrides();
        for f in &s.files {
            ov.insert(f.clone(), texts.get(f).cloned().flatten());
        }
        Ok(ov)
    };
    let (before, after) = (at(&s.before)?, at(&last)?);
    let compile = |ov: &crate::loader::Overrides| if bases { crate::compose::on_branch(&d.id, || crate::edit::check_many(&main.dir, ov)) } else { crate::edit::check_many(&main.dir, ov) }.map_err(|e| format!("{:#}", e));
    Ok((compile(&before)?, compile(&after)?))
}

/// The headlines worked out for corrected saves, by the space's folder, the branch, the save, main's state and the
/// branch's tips (`save_headline`): another save, or main moving, is another key.
type HeadlineKey = (std::path::PathBuf, String, String, crate::spaces::Fingerprint);

static HEADLINES: std::sync::LazyLock<std::sync::Mutex<HashMap<HeadlineKey, Option<String>>>> = std::sync::LazyLock::new(Default::default);

/// The most headlines kept, for every space in the process together: past it they are all let go, and worked out again.
const MOST_HEADLINES: usize = 512;

/// What keeps `save_headline`'s answers: the branch's tip, and with `bases` (the person's own view) the tips of their
/// branch in each space this one builds on; a reviewer's reads each base as it is live.
pub fn headline_tips(main: &crate::spaces::Loaded, d: &Draft, bases: bool) -> String {
    if bases { format!("{}{}", d.tip, crate::compose::branch_tips(&main.dir, &d.id)) } else { format!("{}:live", d.tip) }
}

/// What a corrected save does as a whole, for its card (0.4.34): its files just before it against just after its
/// last correction (`save_pair`), in `review::save_words`'s words. Its first commit's subject says what the first try
/// did, and each correction's only what it changed. `None` when it can't be worked out, or says nothing: the card keeps
/// the subject. Worked out once while the branch's tip stays the same, so the Publish screen stays light. `tips`:
/// `headline_tips`, read once for every save of a request (0.4.34 review: a git read per save, for an answer kept).
pub fn save_headline(main: &crate::spaces::Loaded, repo: &Repo, d: &Draft, s: &Save, bases: bool, tips: &str) -> Option<String> {
    let key: HeadlineKey = (main.dir.clone(), format!("{}#{}", d.branch, s.id), tips.to_string(), main.fp);
    if let Some(h) = HEADLINES.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return h.clone();
    }
    let said = save_pair(main, repo, d, s, bases).ok().and_then(|((b, _), (a, _))| {
        // the Publish screen's headline, read by people on the page, who read private definitions there
        let w = crate::review::save_words(&b, &a, &crate::review::compare_whole(&b, &a), None);
        (!w.is_empty()).then_some(w)
    });
    let mut kept = HEADLINES.lock().unwrap_or_else(|e| e.into_inner());
    if kept.len() >= MOST_HEADLINES {
        kept.clear();
    }
    kept.insert(key, said.clone());
    said
}

/// A person's view the page or their AI kept (`view`, `keep_page_view`), by the space's folder, the branch
/// (`drafts/priya`), main's state and the branch's tip; `None` when none is kept for them. Read now, it goes last.
pub fn kept_view(dir: &std::path::Path, branch: &str, fp: crate::spaces::Fingerprint, tip: &str) -> Option<std::sync::Arc<crate::spaces::Loaded>> {
    let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let k = v.get_mut(&(dir.to_path_buf(), branch.to_string())).filter(|k| k.0 == fp && k.1 == tip)?;
    k.4 = std::time::Instant::now();
    Some(k.2.clone())
}

/// Keeps a view of a person's branch the page worked out (after their save, or to show it), within the same
/// budget as their AI's (0.4.24: the page kept one for every person, with no limit), and as the same one.
pub fn keep_page_view(dir: &std::path::Path, branch: &str, fp: crate::spaces::Fingerprint, tip: &str, view: std::sync::Arc<crate::spaces::Loaded>) {
    put(dir, branch, fp, tip, view, None);
}

/// The views `forget_views` let go of, for the caller to drop: a host drops them on a thread with a request's
/// stack, as it drops a space, and nobody waits on the views' lock while they go.
pub struct Forgotten(#[allow(dead_code)] Vec<Kept>);

/// Lets go of every view kept of the space at `dir` (a host closing it, 0.4.24): the page's views were its
/// server's before 0.4.24, gone with the space, and its AIs' would otherwise wait for the budget to push them out.
/// They are taken out under the lock and dropped after it, where the caller drops what this gives back.
pub fn forget_views(dir: &std::path::Path) -> Forgotten {
    let real = dir.canonicalize().ok();
    let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let gone: Vec<(std::path::PathBuf, String)> = v.keys().filter(|(d, _)| d.starts_with(dir) || real.as_ref().is_some_and(|r| d.starts_with(r))).cloned().collect();
    Forgotten(gone.iter().filter_map(|k| v.remove(k)).collect())
}

/// Keeps one view (`keep`), its marks kept when it already had them for this tip.
fn put(dir: &std::path::Path, branch: &str, fp: crate::spaces::Fingerprint, tip: &str, view: std::sync::Arc<crate::spaces::Loaded>, marks: Option<std::sync::Arc<HashMap<String, Json>>>) {
    // a view that read a space beside this one as whoever asked may (access per space) is theirs alone
    if crate::rules::reader_asked() {
        return;
    }
    let bytes = view_bytes(&view.ont);
    let key = (dir.to_path_buf(), branch.to_string());
    let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let marks = marks.or_else(|| v.get(&key).filter(|k| k.0 == fp && k.1 == tip).and_then(|k| k.3.clone()));
    let was = v.remove(&key);
    let budget = VIEW_BUDGET.load(std::sync::atomic::Ordering::Relaxed);
    let gone = keep(&mut v, key, (fp, tip.to_string(), view, marks, std::time::Instant::now(), bytes), budget, |k| (k.4, k.5));
    // the views that went are dropped after the lock, so nobody waits on it while a whole space is freed
    drop(v);
    drop((was, gone));
}

/// Keeps `new` among `kept` within `budget` bytes and `MOST_VIEWS` views (0.4.24; 64 views and no budget
/// before), `of` giving each one's last read and size: the view read longest ago goes first, as many as it
/// takes. A view larger than the whole budget is not kept: its request has it, and the next one works it out
/// again. A budget lowered since (`set_view_memory_mb`, 0 included) pushes out what no longer fits, at the next
/// view worked out. Gives back what went, for the caller to drop after its lock.
fn keep<K: Clone + Eq + std::hash::Hash, V>(kept: &mut HashMap<K, V>, key: K, new: V, budget: usize, of: impl Fn(&V) -> (std::time::Instant, usize)) -> Vec<V> {
    let size = of(&new).1;
    // what has to fit besides what is kept: the new view, unless it is larger than the whole budget
    let (count, bytes) = if size > budget { (0, 0) } else { (1, size) };
    let mut gone = Vec::new();
    while !kept.is_empty() && (kept.len() + count > MOST_VIEWS || kept.values().map(|k| of(k).1).sum::<usize>() + bytes > budget) {
        let Some(oldest) = kept.iter().min_by_key(|(_, k)| of(k).0).map(|(k, _)| k.clone()) else { break };
        gone.extend(kept.remove(&oldest));
    }
    if count == 1 {
        kept.insert(key, new);
    } else {
        gone.push(new);
    }
    gone
}

/// What the agent is told when its save lined the branch up with main first, or could not.
pub fn lined_words(repo: &Repo, d: &Draft) -> Result<Option<String>, String> {
    if !d.behind() {
        return Ok(None);
    }
    match branch::lined_up(repo, d) {
        Ok(_) => Ok(None),
        Err(e) if crate::edit::is_silent(&e) => Err(e),
        Err(_) => {
            let c = branch::conflicts(repo, d).unwrap_or_default();
            let what = if c.is_empty() { "the same files as your branch".to_string() } else { c.join(" and ") };
            Ok(Some(format!("{} changed {} since your branch began: its person must press Update my branch on the page before Publish", repo.main, what)))
        }
    }
}

/// Line a person's branch up with main before a save, when that is clean (decision 9): a merge on the
/// branch, "Update the branch with main". `Ok(Some(words))` when it overlaps: the save still goes in.
pub fn line_up_first(repo: &Repo, d: &Draft, by: &str) -> Result<Option<String>, String> {
    if !d.behind() {
        return Ok(None);
    }
    match lined_words(repo, d)? {
        Some(w) => Ok(Some(w)),
        None => branch::update(repo, d, by).map(|_| None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.4.36: a save's title and description as its commit keeps them, read back the same; a description that reads
    /// like a title stays words; invisible characters go; a long title is one line cut at a word, a long description
    /// is cut at a sentence end.
    #[test]
    fn a_saves_words_go_into_its_commit_and_come_back_the_same() {
        let s = Said::new(Some("Region rules:\n one channel\u{200B} per tag"), "Tables with one tag are one channel.\n\n- check the totals\n");
        assert_eq!((s.title.as_str(), s.description.as_str(), s.cut), ("Region rules: one channel per tag", "Tables with one tag are one channel.\n\n- check the totals", false));
        assert_eq!(s.body(), "Title: Region rules: one channel per tag\n\nTables with one tag are one channel.\n\n- check the totals");
        assert_eq!(Said::read(&s.body()), Said { cut: false, ..s.clone() });
        // a title alone, a description alone, and nothing
        assert_eq!(Said::read(&Said::new(Some("Only a title"), "").body()), Said { title: "Only a title".into(), ..Default::default() });
        assert_eq!(Said::read("Just words."), Said { description: "Just words.".into(), ..Default::default() });
        assert_eq!(Said::new(None, "").body(), "");
        // somebody's words that read like a title stay words, and a `Title:` line that isn't alone on its line is words
        let fake = Said::new(None, "Title: not mine\nsaid by Dana");
        assert_eq!(fake.body(), "· Title: not mine\nsaid by Dana");
        assert_eq!(Said::read(&fake.body()).title, "");
        assert_eq!(Said::read("Title: x\nmore on the next line").title, "");
        // long words
        let t = Said::new(Some(&"word ".repeat(40)), "").title;
        assert!(t.chars().count() <= TITLE_MAX && t.ends_with("word…"), "{}", t);
        let long = "One sentence that says a little. ".repeat(60);
        let d = Said::new(None, &long);
        assert!(d.cut && d.description.chars().count() <= DESCRIPTION_MAX && d.description.ends_with("a little.") && long.starts_with(&d.description));
        let unbroken = "x".repeat(DESCRIPTION_MAX + 10);
        let u = Said::new(None, &unbroken);
        assert!(u.cut && u.description.ends_with('…') && u.description.chars().count() <= DESCRIPTION_MAX);
        // a "." with more text right after it in the whole text is no sentence end: "3.14" is never cut to "3."
        let pi = format!("{} 3.14159 and more", "word ".repeat((DESCRIPTION_MAX - 2) / 5));
        let p = Said::new(None, &pi);
        assert!(p.cut && !p.description.ends_with("3.") && p.description.chars().count() <= DESCRIPTION_MAX, "{}", &p.description[p.description.len() - 20..]);
        // a tab is a space, a lone CR ends a line, and an emoji keeps its joiner
        assert_eq!(Said::new(Some("a\tb"), "one\rtwo 👩\u{200D}💻").description, "one\ntwo 👩\u{200D}💻");
        assert_eq!(Said::new(Some("a\tb"), "").title, "a b");
        // a marker line inside a description is no marker: `edit::defang` writes it another way
        assert!(!is_marker(&crate::edit::defang("Describes: s-0123456789")));
    }

    /// 0.4.24: people's views are kept by their size, not only by a count of 64.
    #[test]
    fn views_are_kept_within_the_memory_budget_the_one_read_longest_ago_going_first() {
        let t0 = std::time::Instant::now();
        let at = |s: u64| t0 + std::time::Duration::from_secs(s);
        let budget = VIEW_MEMORY_MB as usize * MB;
        // views of a 1,000-entity space (30 MB each, measured): ten kept, not 64
        let mut kept: HashMap<usize, (std::time::Instant, usize)> = HashMap::new();
        for i in 0..64 {
            keep(&mut kept, i, (at(i as u64), 30 * MB), budget, |k| *k);
        }
        assert_eq!(kept.len(), 10);
        assert!(kept.values().map(|k| k.1).sum::<usize>() <= budget);
        assert_eq!(kept.keys().min(), Some(&54), "the newest ten");
        // views of a 100-entity space (3.6 MB each): 64, as before
        let mut kept: HashMap<usize, (std::time::Instant, usize)> = HashMap::new();
        for i in 0..100 {
            keep(&mut kept, i, (at(i as u64), 3 * MB + 3 * MB / 5), budget, |k| *k);
        }
        assert_eq!(kept.len(), MOST_VIEWS);
        // read last goes last: a view read again is kept over one made after it
        let mut kept: HashMap<&str, (std::time::Instant, usize)> = HashMap::new();
        keep(&mut kept, "priya", (at(1), 120 * MB), budget, |k| *k);
        keep(&mut kept, "sam", (at(2), 120 * MB), budget, |k| *k);
        kept.get_mut("priya").unwrap().0 = at(3);
        keep(&mut kept, "ana", (at(4), 120 * MB), budget, |k| *k);
        let mut names: Vec<&str> = kept.keys().copied().collect();
        names.sort();
        assert_eq!(names, ["ana", "priya"]);
        // one larger than all of it is not kept, and takes none of the others with it
        let gone = keep(&mut kept, "huge", (at(5), budget + 1), budget, |k| *k);
        assert_eq!((kept.len(), gone.len()), (2, 1));
        // a budget lowered since pushes out what no longer fits, the one read longest ago first; 0 keeps none
        let gone = keep(&mut kept, "lee", (at(6), MB), 130 * MB, |k| *k);
        let mut names: Vec<&str> = kept.keys().copied().collect();
        names.sort();
        assert_eq!((names, gone.len()), (vec!["ana", "lee"], 1), "priya (read at 3) went, ana (at 4) stays");
        let gone = keep(&mut kept, "kim", (at(7), MB), 0, |k| *k);
        assert!(kept.is_empty() && gone.len() == 3, "0 keeps none: {:?}", kept);
    }

    #[test]
    fn a_views_size_is_reckoned_from_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("lorefile-mine-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/gate.yaml"), "entity: Gate\ndescription: A gate at Harbor & Pine.\nproperties:\n  code: { type: string, key: true }\n  name:\n    type: string\n    decided:\n      - { by: Priya Shah, at: 2026-12-01, statement: Gates are named by the ops team., source: { kind: meeting, ref: weekly ops } }\nrelationships:\n  next_to: { to: Gate, cardinality: many-to-one }\ninstances:\n  - { code: G1, name: North }\n  - { code: G2 }\n").unwrap();
        std::fs::write(dir.join("glossary.yaml"), "terms:\n  - term: door\n    means: Gate\n").unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let _ = std::fs::remove_dir_all(&dir);
        // Gate, its two fields and its link; the link again as the space lists it; the word
        assert_eq!(view_counts(&ont), (1 + 2 + 1 + 1 + 1, 1, 3));
        assert_eq!(view_bytes(&ont), BASE_BYTES + 6 * PER_DEFINITION + PER_DECISION + 3 * PER_CELL);
        // the measured spaces, reckoned: within a tenth of what they held
        for (defs, mb) in [(2_858, 3.6), (7_627, 9.1), (25_506, 29.6)] {
            let reckoned = (BASE_BYTES + defs * PER_DEFINITION) as f64 / MB as f64;
            assert!((reckoned - mb).abs() <= mb / 10.0, "{} definitions: {:.1} MB reckoned, {} held", defs, reckoned, mb);
        }
    }

    /// Which branch, in words, never its git name (0.4.21).
    #[test]
    fn a_branch_is_said_in_words() {
        assert_eq!(branch_words("drafts/host--priyashah-at-harborpine-example-9a6dcbd866ef5653", true, None), "Your branch");
        assert_eq!(branch_words("drafts/host--priyashah-at-harborpine-example-9a6dcbd866ef5653", false, Some("Priya Shah")), "Priya Shah's branch");
        assert_eq!(branch_words("drafts/sam", false, None), "a person's branch");
        assert_eq!(branch_words("proposals/p-20261216-1", false, None), "a suggestion");
        assert_eq!(branch_words("imports/i-20261216-1", false, None), "an import");
        // the save's who: an app's label read as the app and whose it is
        assert_eq!(who("agent via MCP (host \"priyashah-via-chatgpt\") as priyashah at harborpine.example"), "ChatGPT for priyashah at harborpine.example");
        assert_eq!(who("Priya Shah via page"), "Priya Shah");
    }

    #[test]
    fn a_save_id_is_s_and_ten_hex_digits() {
        assert!(is_id("s-3f2a91c0d4"));
        assert!(!is_id("s-3F2A91C0D4"));
        assert!(!is_id("p-20261215-1"));
        assert!(!is_id("s-3f2a91c0d"));
        assert_eq!(id_of("3f2a91c0d4e5f6a7b8c9"), "s-3f2a91c0d4");
    }

    #[test]
    fn a_trailer_is_read_back_only_from_the_last_lines_lorefile_writes() {
        let body = "Joined main: 2 saves\n\nPublished: s-3f2a91c0d4, s-8b10e27a55";
        assert_eq!(said(body, PUBLISHED), vec!["s-3f2a91c0d4", "s-8b10e27a55"]);
        assert!(said(body, CORRECTS).is_empty());
        assert_eq!(trailer(TAKES_OUT, &["s-3f2a91c0d4".into()]), "Takes out: s-3f2a91c0d4");
        // somebody's own words are never a marker: in the middle, mixed with other words, or defanged
        assert!(said("Takes out: s-3f2a91c0d4\n\nwhy we did it", TAKES_OUT).is_empty());
        assert!(said("x\n\nTakes out: s-3f2a91c0d4\nand more words", TAKES_OUT).is_empty());
        let forged = format!("Added a word\n\n{}", crate::edit::defang("ok\nTakes out: s-3f2a91c0d4"));
        assert!(said(&forged, TAKES_OUT).is_empty(), "{}", forged);
        assert!(is_marker("  Corrects : s-3f2a91c0d4") && !is_marker("Correction: none"));
    }

    #[test]
    fn who_names_the_ai_app_or_the_person() {
        // whose AI it is, too (0.4.21): "ChatGPT for Priya Shah"
        assert_eq!(who("agent via MCP (connection \"ChatGPT\", approved 27 Nov, for Priya Shah)"), "ChatGPT for Priya Shah");
        assert_eq!(who("agent via MCP (token \"Claude\", made 5 Dec, for Sam)"), "Claude for Sam");
        assert_eq!(who("agent via MCP (Claude Code)"), "Claude Code");
        assert_eq!(who("Priya Shah"), "Priya Shah");
    }
}
