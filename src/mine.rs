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
//! ```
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

/// The words Lorefile alone writes at the end of a commit's message.
pub const MARKERS: [&str; 5] = [CORRECTS, TAKES_OUT, BRINGS_BACK, PUBLISHED, "Lorefile-Save"];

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
    pub summary: String,
    pub reason: String,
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
        if let Some(id) = said(body, CORRECTS).into_iter().next() {
            if let Some(i) = find(&mut out, &id) {
                let s = &mut out[i];
                s.commits.push(e.id.clone());
                s.steps.push(Step { parent: e.parents.first().cloned().unwrap_or_default(), commit: e.id.clone(), files: files.clone() });
                s.corrected.push(e.subject.clone());
                for f in files {
                    if !s.files.contains(&f) {
                        s.files.push(f);
                    }
                }
                continue;
            }
        }
        let id = id_of(&e.id);
        let block = trailer_block(body);
        let reason = body.trim_end().strip_suffix(block).unwrap_or(body).trim().to_string();
        let before = e.parents.first().cloned().unwrap_or_default();
        let steps = vec![Step { parent: before.clone(), commit: e.id.clone(), files: files.clone() }];
        out.push(Save { id, n: 0, commits: vec![e.id.clone()], steps, before, who: who(&e.author), via: e.author.clone(), at: e.at.clone(), summary: e.subject.clone(), reason, files, corrected: vec![], out: false, published: false });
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
    if now == to {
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
    let (_, report) = crate::edit::check_many(root, &ov).map_err(|e| format!("{:#}", e))?;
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
    let message = format!("Take out: {}\n\n{}", s.summary, trailer(TAKES_OUT, std::slice::from_ref(&s.id)));
    commit_on(repo, d, &files, by, &message)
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
        for (f, t) in repo.read(&head, &missing)? {
            texts.insert(f.clone(), t);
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
    let via = if chosen.iter().all(|s| s.via == chosen[0].via) { chosen[0].via.clone() } else { author.to_string() };
    // who made each save, in the words the page shows: a person People names, never an app's sign-in label (0.4.21)
    let mut names = crate::people::named(loaded);
    // two sign-ins among these saves that spell one person are tied to neither (0.4.21 review)
    for s in &chosen {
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
    let body = chosen.iter().map(|s| format!("{} ({}): {}", s.id, maker(&s.via), crate::edit::defang(&s.summary))).collect::<Vec<_>>().join("\n");
    let note = crate::edit::Note { via: &via, summary: line, reason: &body, accepted_by: Some(by), loaded: Some(loaded), ..Default::default() };
    let n = chosen.len();
    let words = format!("{} save{}", n, if n == 1 { "" } else { "s" });
    let mut out = crate::edit::apply_files(root, cfg, before, &files, &note, Some(("publish", &words)));
    if !out.written {
        return out;
    }
    let id = repo.id_of(&d.branch);
    // first, said on the branch: which saves joined main, whatever lining it up says after
    let said = branch::draft(repo, &id).and_then(|now| match now {
        Some(now) => commit_on(repo, &now, &[], by, &format!("Joined {}: {}\n\n{}", repo.main, words, trailer(PUBLISHED, &ids))).map(|_| ()),
        None => Ok(()),
    });
    // then what is left, read again: a save that came in meanwhile is never thrown away
    let lined = said.and_then(|_| branch::draft(repo, &id)).and_then(|now| match now {
        Some(now) => {
            let left = saves(repo, &now)?.iter().filter(|s| s.live()).count();
            if left == 0 { branch::discard(repo, &now) } else { branch::update(repo, &now, by).map(|_| ()) }
        }
        None => Ok(()),
    });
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

/// A person's view, kept: main's state, the branch's tip, the view and what it marks.
type Kept = (crate::spaces::Fingerprint, String, std::sync::Arc<crate::spaces::Loaded>, std::sync::Arc<HashMap<String, Json>>, std::time::Instant);

/// A person's view and what in it comes from their branch.
pub type View = (std::sync::Arc<crate::spaces::Loaded>, std::sync::Arc<HashMap<String, Json>>);

static VIEWS: std::sync::LazyLock<std::sync::Mutex<HashMap<(std::path::PathBuf, String), Kept>>> = std::sync::LazyLock::new(Default::default);

/// The space as a person and their AIs read it: main with their branch laid over it (as the page does,
/// `serve::view_for`), and what in it comes from the branch. Kept by the branch's tip, so a server
/// that hasn't seen the tip compiles it once.
pub fn view(main: &std::sync::Arc<crate::spaces::Loaded>, d: &Draft, saves: &[Save]) -> Result<View, String> {
    let key = (main.dir.clone(), d.branch.clone());
    {
        let v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((fp, tip, l, m, _)) = v.get(&key) {
            if *fp == main.fp && *tip == d.tip {
                return Ok((l.clone(), m.clone()));
            }
        }
    }
    let (ont, report) = crate::edit::check_many(&main.dir, &d.overrides()).map_err(|e| format!("{:#}", e))?;
    let l = std::sync::Arc::new(main.overlay(ont, report, fp_with(main.fp, &d.tip)));
    let m = std::sync::Arc::new(marks(&main.ont, &l.ont, saves));
    let mut v = VIEWS.lock().unwrap_or_else(|e| e.into_inner());
    // a few people's views at most: the one kept longest goes first, never all of them at once
    if v.len() >= 64 {
        if let Some(k) = v.iter().min_by_key(|(_, k)| k.4).map(|(k, _)| k.clone()) {
            v.remove(&k);
        }
    }
    v.insert(key, (main.fp, d.tip.clone(), l.clone(), m.clone(), std::time::Instant::now()));
    Ok((l, m))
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
