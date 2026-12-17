//! Changes proposed by agents over MCP that were not written straight away,
//! waiting for a person to accept them in the web page, plus a small activity
//! log. Both live under `<ontology>/.lorefile/`, which the loader ignores.
//! Decided ones move out of the way once there are enough of them (`settled`, 0.4.24).

pub(crate) mod settled;

use crate::edit::Outcome;
use crate::history::Unasked;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub file: String,
    pub content: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub via: String,
    pub created_at: String,
    /// pending | accepted | set_aside | replaced. Files written before 2026-11-27 say
    /// `dismissed`, which reads as set_aside (or replaced, when `replaced_by` is set).
    pub status: String,
    /// True when the proposed file compiled without errors.
    pub ok: bool,
    #[serde(default)]
    pub errors: usize,
    #[serde(default)]
    pub diagnostics: Vec<Json>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub resolved_at: String,
    /// The file's current text when the proposal was made, so the page can show a diff.
    #[serde(default)]
    pub before: String,
    /// What the change does, in words: "added metric success". Empty for a raw file edit.
    #[serde(default)]
    pub summary: String,
    /// Every file of a batch; `file`, `content` and `before` are the first of them.
    #[serde(default)]
    pub files: Vec<ProposedFile>,
    /// An agent reporting a check (`record_check`): no file content; a person's
    /// "Yes, mark as checked" writes the grade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckClaim>,
    /// Made by `learn_file`: which entity, and the file's normalized column names, so the next
    /// file of the same shape is recognised while this waits. Names only, never values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned: Option<Learned>,
    /// Set aside because a newer `learn_file` for the same file replaced it: that proposal's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// How to make this proposal again on today's files, without values: `propose_patch`'s
    /// ops, or `learn_file`'s input without its examples. None for `propose_change`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<Replay>,
    /// The person who accepted it ("Priya via page").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_by: Option<String>,
    /// The person who set it aside or looked again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// Who verified the person who last accepted it or set it aside (#73): the `verified_by` of a
    /// host's `lorefile::Verified`, `acme-sign-in`; `None` when nobody verified them (the page, a
    /// plain `Decider::person`). Every later decision clears it, and only a verified one sets it
    /// again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
    /// Why it was set aside, in the person's words (the agent sees this).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The person who took an Accept back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_back_by: Option<String>,
    /// The person's fixes that rode along with Accept, as sentences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<String>,
    /// History off: the texts before and after Accept, so Take it back can put them back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    /// History on: the commit Accept made, so Take it back is that commit's Undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The errors the space had before Accept, so Take it back may bring them back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors_before: Vec<KnownError>,
    /// The branch it is also committed on (`proposals/<id>`, or `imports/<id>` for a bulk import),
    /// when the space's history is its own. Accept merges it into `main`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// That branch's commit, so Take it back can open the branch again after Accept merged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_commit: Option<String>,
    /// What a bundle or an import adds, by name (entities, metrics, sources, links), so an agent's
    /// error that names one is told it waits here without compiling the whole proposal again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// The groups a person accepted out of it (an area, a kind of thing), oldest first: each a
    /// merge into `main`; the files that are left wait on, rebased onto the new `main`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_groups: Vec<GroupAccepted>,
    /// Made by `learn_run` (0.3.6, #11): the run, who it was for, and each claim with the steps
    /// that showed it, so the review screen puts each step beside its claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunRecord>,
    /// The caller a person bound to the connection that sent it (#68: `lorefile mcp --as`, a
    /// token's `--as`, "Acts as"), read once off `via`'s tail: what its checks ran as. A proposal
    /// made before 0.4.4 has none and shows as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    /// A promote (#75): the space and file it came from, and its suggested reviewers in this space
    /// ("promote from sam", "suggested reviewer: Sales lead" on its card).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promote: Option<crate::promote::Origin>,
    /// What the space's policy said of it when it was queued (preview `origin-policy@1`, #76).
    /// Accept judges it again on today's files; this is what the card said then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<PolicyNote>,
    /// A bundle or an import that may let more through than main does (`review::lets_through`), worked out
    /// when it was sent: the list marks it without compiling it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loosens: Option<bool>,
    /// A bundle's or an import's counts the review's way (`review::tally`), worked out when it was
    /// sent, so Needs you shows them without compiling it again (0.4.14). Older ones have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tally: Option<Json>,
    /// A bundle's or an import's headline as its review says it (`review::headline`), worked out when it was
    /// sent, so its card on Needs you and Agents says the same without compiling it again (0.4.16). Older
    /// ones have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    /// The people who accepted it while the policy asked for more than one (`approvers: N`),
    /// oldest first, each once; the Nth Accept writes it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<PolicyApproval>,
    /// Listed from the index of settled suggestions, without the texts of its files (`settled::slim`, 0.4.24):
    /// `get` reads it whole. Never written anywhere.
    #[serde(skip)]
    pub slim: bool,
}

/// What the space's policy asked of a proposal when it was queued (preview `origin-policy@1`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PolicyNote {
    /// How many different people must accept it; absent when one is enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_approvers: Option<usize>,
    /// Why it may not land by Accept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
    /// The policy entry's sentence for `needs_approvers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
}

/// One person's Accept of a proposal the policy wants more than one person for.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PolicyApproval {
    /// The person's name, as they typed it.
    pub by: String,
    pub at: String,
}

/// What a run taught, as its proposal keeps it. Only the steps a claim cites, each at most 300
/// characters: the rest are dropped before anything is written. This folder is not part of the
/// file format and is never committed, exported or pushed, and no step text goes into a YAML file:
/// the files carry only the pointer (`decided.source: { kind: run, ref: "<run>#<step>" }`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunRecord {
    pub name: String,
    pub at: String,
    /// The person the run was for: each decision's `by`.
    pub by: String,
    pub claims: Vec<RunClaim>,
    /// The claims the person left out when they accepted it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<usize>,
    /// The claims already in the space when it was accepted (another run's Accept put them there),
    /// so not written again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<usize>,
}

/// One claim of a run: what it saves, its op (with its `decided`, never the step text), the steps
/// it cites, whether the user said yes in the chat, and a note for the reviewer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunClaim {
    pub n: usize,
    pub saves: String,
    pub op: Json,
    pub steps: Vec<RunStep>,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One cited step: its number, what the agent did, and what happened, in one line each.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunStep {
    pub n: u64,
    pub action: String,
    pub result: String,
}

/// One group accepted out of a large proposal (readiness spec, Part 7 "Accept by group").
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GroupAccepted {
    /// The group keys: `area:Stands`, `kind:rule`.
    pub groups: Vec<String>,
    /// "Stands (88 entities and what belongs to them)".
    pub words: String,
    pub by: String,
    pub at: String,
    /// The merge commit on main, when history is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Files merged, and changes taken.
    pub files: usize,
    pub things: usize,
}

/// How a proposal made from ops is made again when the files moved on since.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Replay {
    /// `propose_patch`: the ops as the agent sent them.
    Ops { ops: Vec<Json> },
    /// `learn_file`: the column names, their types, units and descriptions, the key and the
    /// answers. Never the examples: they are dropped before this is made.
    Learn { input: Json },
}

/// The files as they were before Accept and as Accept wrote them; `None` means the file did not exist.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub files: Vec<SnapFile>,
    #[serde(default)]
    pub trust_before: Option<String>,
    #[serde(default)]
    pub trust_after: Option<String>,
}

/// An error the space already had before Accept (a blank space's "no types found"): taking the
/// Accept back may bring exactly these back, and nothing else.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KnownError {
    pub code: String,
    #[serde(default)]
    pub file: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SnapFile {
    pub file: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
}

impl Proposal {
    /// Every file of the proposal as (file, proposed text, text when proposed).
    pub fn parts(&self) -> Vec<(String, String, String)> {
        if self.files.is_empty() {
            if self.file.is_empty() {
                return vec![];
            }
            vec![(self.file.clone(), self.content.clone(), self.before.clone())]
        } else {
            self.files.iter().map(|f| (f.file.clone(), f.content.clone(), f.before.clone())).collect()
        }
    }

    /// The person's name from `by` words: "Priya via page" → "Priya", "person via page" → "a person".
    pub fn who(by: &str) -> String {
        crate::trust::who_said(by)
    }

    /// What happened to it, in words, for a refusal or a linked screen: "accepted by Priya 3 minutes ago".
    pub fn state_words(&self) -> String {
        let when = ago(&self.resolved_at);
        match self.status.as_str() {
            "accepted" => format!("accepted by {} {}", Self::who(self.accepted_by.as_deref().unwrap_or("")), when),
            "set_aside" => {
                let why = self.why.as_ref().filter(|w| !w.trim().is_empty()).map(|w| format!(": \"{}\"", w)).unwrap_or_default();
                format!("set aside by {} {}{}", Self::who(self.decided_by.as_deref().unwrap_or("")), when, why)
            }
            "replaced" => format!("replaced by a newer version from the same chat ({})", self.replaced_by.as_deref().unwrap_or("?")),
            "pending" => "waiting for review".to_string(),
            other => other.to_string(),
        }
    }

    /// Old files said `dismissed`; it means set aside, or replaced when a newer learn replaced it.
    fn normalize(mut self) -> Proposal {
        if self.status == "dismissed" {
            self.status = if self.replaced_by.is_some() { "replaced".into() } else { "set_aside".into() };
        }
        self
    }
}

/// "a moment ago", "5 minutes ago", "2 hours ago", "on 27 Nov": no time zone needed.
pub fn ago(at: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(at) else { return String::new() };
    let secs = (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds();
    match secs {
        s if s < 90 => "a moment ago".into(),
        s if s < 3600 => format!("{} minutes ago", s / 60),
        s if s < 2 * 3600 => "an hour ago".into(),
        s if s < 24 * 3600 => format!("{} hours ago", s / 3600),
        _ => format!("on {}", t.format("%-d %b")),
    }
}

/// What a `learn_file` proposal is about.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Learned {
    pub entity: String,
    /// The file's column names, normalized (trimmed, lower case, `_`/space/`-` alike).
    pub headers: Vec<String>,
    #[serde(default)]
    pub file_name: String,
}

/// What an agent says it compared: the thing, the source whose rows it used, and what matched.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CheckClaim {
    /// metric | binding | guardrail
    pub kind: String,
    pub name: String,
    pub against: String,
    pub note: String,
    /// The fingerprint of the definition when the agent compared it: a check
    /// reported for one recipe never grades another.
    #[serde(default)]
    pub of: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProposedFile {
    pub file: String,
    pub content: String,
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub summary: String,
}

fn lorefile_dir(root: &Path) -> PathBuf {
    root.join(".lorefile")
}

fn proposals_dir(root: &Path) -> PathBuf {
    lorefile_dir(root).join("proposals")
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Record a proposal that was validated but not written.
/// A batch: several files, one proposal, accepted as one.
/// `fill` adds what else the caller knows of it (`store`).
pub fn store_many(root: &Path, files: &[ProposedFile], reason: &str, via: &str, out: &Outcome, summary: &str, fill: impl FnOnce(&mut Proposal)) -> Result<Proposal, String> {
    let first = files.first().ok_or_else(|| "nothing to propose".to_string())?;
    store(root, &first.file, &first.content, reason, via, out, summary, |p| {
        p.files = files.to_vec();
        p.kind = if files.len() > 1 { "batch".into() } else { out.kind.clone() };
        p.name = if files.len() > 1 { format!("{} files", files.len()) } else { out.name.clone() };
        fill(p)
    })
}

/// How many proposals the space keeps (the next id's number): its store's, or its folder's files,
/// the folder made first.
fn count(root: &Path) -> Result<usize, String> {
    if let Some(all) = crate::store::proposal_texts(root) {
        return Ok(all.len());
    }
    // made with the line that hides it from git: the first proposal may come before any server or save
    let dir = crate::spaces::own_path(root, "proposals").map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {}", dir.display(), e))?;
    // with the settled ones (0.4.24): the number goes on from where it was
    Ok(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0) + settled::count(root))
}

/// Queue one proposal, kept in one write: `fill` adds what the caller knows of it (its other files,
/// its ops, its run, what the policy asks) before anything is kept, so what waits is always the whole
/// of it. Kept in parts, a store that failed between two would leave a piece a person could accept.
#[allow(clippy::too_many_arguments)] // the change, why and by whom; a struct would only rename them
pub fn store(root: &Path, file: &str, content: &str, reason: &str, via: &str, out: &Outcome, summary: &str, fill: impl FnOnce(&mut Proposal)) -> Result<Proposal, String> {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let n = count(root)? + 1;
    let id = format!("p-{}-{}", stamp, n);
    let before = crate::store::read(root, file).unwrap_or_default();
    let p = Proposal {
        id: id.clone(),
        file: file.to_string(),
        content: content.to_string(),
        reason: reason.to_string(),
        via: via.to_string(),
        created_at: now(),
        status: "pending".into(),
        ok: out.ok,
        errors: out.errors(),
        diagnostics: out.diagnostics.iter().map(|d| serde_json::to_value(d).unwrap_or(Json::Null)).collect(),
        kind: out.kind.clone(),
        name: out.name.clone(),
        resolved_at: String::new(),
        before,
        summary: summary.to_string(),
        files: Vec::new(),
        caller: crate::mcp::split_via(via).1.map(String::from),
        ..Default::default()
    };
    let mut p = p;
    fill(&mut p);
    write_new(root, &mut p)?;
    Ok(p)
}

/// Queue an agent's report of a check. Always queued, whatever the edit mode:
/// an agent saying "I checked" is itself a model's output, so a person promotes it.
pub fn store_check(root: &Path, claim: &CheckClaim, reason: &str, via: &str) -> Result<Proposal, String> {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let n = count(root)? + 1;
    let mut p = Proposal {
        id: format!("p-{}-{}", stamp, n),
        file: String::new(),
        content: String::new(),
        reason: reason.to_string(),
        via: via.to_string(),
        created_at: now(),
        status: "pending".into(),
        ok: true,
        kind: "check".into(),
        name: claim.name.clone(),
        summary: format!("reports a check: {} {} against {}: {}", claim.kind, claim.name, claim.against, claim.note),
        check: Some(claim.clone()),
        caller: crate::mcp::split_via(via).1.map(String::from),
        ..Default::default()
    };
    write_new(root, &mut p)?;
    Ok(p)
}

pub fn save(root: &Path, p: &Proposal) -> Result<(), String> {
    write(root, p)
}

fn write(root: &Path, p: &Proposal) -> Result<(), String> {
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    // a space kept in a store (#72): its state keeps the proposal
    match crate::store::put_proposal(root, &p.id, &text, false) {
        Some(crate::store::Put::Kept) => return Ok(()),
        Some(crate::store::Put::Taken) => return Err(format!("the store refused proposal {}", p.id)),
        Some(crate::store::Put::Failed(e)) => return Err(e),
        None => {}
    }
    if p.id.contains(['/', '\\']) || p.id.contains("..") {
        return Err(format!("`{}` is not a proposal's id", p.id));
    }
    let path = crate::spaces::own_path(root, &format!("proposals/{}.json", p.id)).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("writing {}: {}", path.display(), e))
}

/// Create the proposal file without ever overwriting one: two processes that
/// compute the same id in the same second both keep their proposal, the
/// second under `<id>-2`, `<id>-3`, …
fn write_new(root: &Path, p: &mut Proposal) -> Result<(), String> {
    let dir = proposals_dir(root);
    let base = p.id.clone();
    for n in 1..=200u32 {
        let id = if n == 1 { base.clone() } else { format!("{}-{}", base, n) };
        // a space kept in a store (#72): kept only under an id it has none of
        if crate::store::is_bound(root) {
            let mut q = p.clone();
            q.id = id.clone();
            let text = serde_json::to_string_pretty(&q).map_err(|e| e.to_string())?;
            match crate::store::put_proposal(root, &id, &text, true) {
                Some(crate::store::Put::Kept) => {
                    p.id = id;
                    return Ok(());
                }
                Some(crate::store::Put::Taken) => continue,
                Some(crate::store::Put::Failed(e)) => return Err(e),
                None => {}
            }
        }
        // a settled one keeps its id (0.4.24)
        if settled::has(root, &id) {
            continue;
        }
        let path = dir.join(format!("{}.json", id));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                p.id = id;
                let text = serde_json::to_string_pretty(&*p).map_err(|e| e.to_string())?;
                return std::io::Write::write_all(&mut f, text.as_bytes()).map_err(|e| format!("writing {}: {}", path.display(), e));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("creating {}: {}", path.display(), e)),
        }
    }
    Err("could not find a free proposal id".into())
}

/// Every proposal, newest first. A settled one that moved out of the way (`settled`, 0.4.24) is listed without
/// the texts of its files (`settled::slim`): `get` reads it whole.
///
/// Approvals in a proposal git holds don't count (`approvals_given_here`).
pub fn list(root: &Path) -> Vec<Proposal> {
    let mut out: Vec<Proposal> = match crate::store::proposal_texts(root) {
        // a space kept in a store (#72)
        Some(all) => all.iter().filter_map(|t| serde_json::from_str::<Proposal>(t).ok()).map(Proposal::normalize).collect(),
        None => {
            let mut loose = settled::loose(root, settled::Want::All);
            // a backlog that moves now: what was read of it goes first, and what is left is read again
            if settled::due(root, loose.decided) {
                let decided = loose.decided;
                drop(loose);
                settled::tidy_at(root, decided);
                loose = settled::loose(root, settled::Want::All);
            }
            let here: Vec<Proposal> = loose.cards.into_iter().map(|(name, _, p)| approvals_given_here(root, &format!(".lorefile/proposals/{}", name), p)).collect();
            let ids: std::collections::HashSet<String> = here.iter().map(|p| p.id.clone()).collect();
            let gone = settled::slims(root).into_iter().filter(|p| !ids.contains(&p.id));
            here.into_iter().chain(gone).collect()
        }
    };
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    out
}

/// The proposals still waiting, newest first, each whole: what a page load, Needs you, `describe` and every
/// check of what waits read. Never a settled one, and in a folder never a settled card's file (0.4.24): this
/// process knows which of `proposals/` are decided and reads only the others.
pub fn waiting(root: &Path) -> Vec<Proposal> {
    if crate::store::is_bound(root) {
        return list(root).into_iter().filter(|p| p.status == "pending").collect();
    }
    let loose = settled::loose(root, settled::Want::Waiting);
    settled::tidy_at(root, loose.decided);
    let mut out: Vec<Proposal> = loose.cards.into_iter().map(|(name, _, p)| approvals_given_here(root, &format!(".lorefile/proposals/{}", name), p)).collect();
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    out
}

/// How many proposals wait: `waiting(root).len()`, mostly without reading a card.
pub fn waiting_count(root: &Path) -> usize {
    if crate::store::is_bound(root) {
        return waiting(root).len();
    }
    let loose = settled::loose(root, settled::Want::Count);
    settled::tidy_at(root, loose.decided);
    loose.waiting
}

/// `list` of a space's folder, for a caller to whom a record that can't be read is not one that isn't there
/// (Sync): the file and why, for the first that can't. One that doesn't parse is left out, as in `list`.
pub(crate) fn list_whole(root: &Path) -> Result<Vec<Proposal>, (String, String)> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let dir = proposals_dir(root);
    let said = |p: &Path, e: std::io::Error| (p.display().to_string(), e.to_string());
    let mut out: Vec<Proposal> = Vec::new();
    let rows = match std::fs::read_dir(&dir) {
        Err(e) if gone(&e) => return Ok(out),
        rows => rows.map_err(|e| said(&dir, e))?,
    };
    for row in rows {
        let path = row.map_err(|e| said(&dir, e))?.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match crate::spaces::read_plain(&path) {
            Ok(t) => out.extend(serde_json::from_str::<Proposal>(&t).ok().map(Proposal::normalize)),
            // gone since, or no text: one that doesn't parse
            Err(e) if gone(&e) || e.kind() == std::io::ErrorKind::InvalidData => {}
            Err(e) => return Err(said(&path, e)),
        }
    }
    // and the settled ones that moved out of the way (0.4.24), whole: a card in proposals/ counts first
    let ids: std::collections::HashSet<String> = out.iter().map(|p| p.id.clone()).collect();
    out.extend(settled::every(root)?.into_iter().filter(|p| !ids.contains(&p.id)));
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    Ok(out)
}

pub fn get(root: &Path, id: &str) -> Option<Proposal> {
    if !plain_id(id) {
        return None;
    }
    let read = |t: String| serde_json::from_str::<Proposal>(&t).ok().map(Proposal::normalize);
    match crate::store::proposal_text(root, id) {
        Some(t) => t.and_then(read),
        None => {
            let file = format!("{}.json", id);
            match crate::spaces::read_own(root, &format!("proposals/{}", file)) {
                Ok(t) => read(t).map(|p| approvals_given_here(root, &format!(".lorefile/proposals/{}", file), p)),
                // settled and moved out of the way (0.4.24)
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => settled::card(root, id).ok().flatten(),
                Err(_) => None,
            }
        }
    }
}

/// Why a proposal could not be read (`lookup`).
#[derive(Debug)]
pub enum Unread {
    /// Where it is kept didn't answer just now: a store that failed, a disk read that failed. Asked again, it may.
    NoAnswer(String),
    /// Its saved copy doesn't read as a proposal: asking again won't change that.
    Damaged(String),
}

/// `get`, telling "there is none" (`Ok(None)`) from "it could not be read" (`Err`): where it is kept didn't answer
/// just now, or its saved copy is damaged. The review asks this way (0.4.16), so a read that failed right after Accept
/// is never said as "there is no proposal".
pub fn lookup(root: &Path, id: &str) -> Result<Option<Proposal>, Unread> {
    if !plain_id(id) {
        return Ok(None);
    }
    let read = |t: String| serde_json::from_str::<Proposal>(&t).map(Proposal::normalize).map_err(|e| Unread::Damaged(e.to_string()));
    if crate::store::is_bound(root) {
        return match crate::store::proposal_text_checked(root, id) {
            Ok(Some(t)) => read(t).map(Some),
            Ok(None) => Ok(None),
            Err(e) => Err(Unread::NoAnswer(e)),
        };
    }
    let file = format!("{}.json", id);
    match crate::spaces::read_own(root, &format!("proposals/{}", file)) {
        Ok(t) => read(t).map(|p| Some(approvals_given_here(root, &format!(".lorefile/proposals/{}", file), p))),
        // settled and moved out of the way (0.4.24)
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => settled::card(root, id),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(Unread::Damaged(e.to_string())),
        Err(e) => Err(Unread::NoAnswer(e.to_string())),
    }
}

/// The proposal in the file `file`, less the approvals nobody here is known to have given (0.4.8). A
/// space's policy may want several people's Accept (#76), and each is kept in the proposal's file. In a
/// file git holds they may have come with the repository, so none of them counts; the proposal itself
/// still waits. One that was accepted keeps its record.
/// A repository that can't be asked, or gave no answer, is not a no: then none counts either. `rel` is the file in
/// the space's folder that held it: `.lorefile/proposals/p-1.json`, or a settled one's piece or the index (0.4.24).
fn approvals_given_here(root: &Path, rel: &str, p: Proposal) -> Proposal {
    given_here(p, || matches!(crate::history::held(root, rel), Ok(false)))
}

/// `approvals_given_here`, with `mine` saying whether this computer wrote the file that held it: asked only when it
/// matters, and so once for many cards of one file (the settled ones', 0.4.24).
fn given_here(mut p: Proposal, mut mine: impl FnMut() -> bool) -> Proposal {
    if !p.approvals.is_empty() && p.status != "accepted" && !mine() {
        p.approvals.clear();
    }
    // the title and counts a bundle kept when it was sent (0.4.16) count only when this computer wrote them: one
    // that came with the repository is shown as an older one is, its review working them out again
    if (p.headline.is_some() || p.tally.is_some()) && !mine() {
        p.headline = None;
        p.tally = None;
    }
    p
}

/// Why one more approval can't be kept in this proposal: git tracks its file, so it would not count, or
/// git gave no answer, so nobody knows which do (nothing is changed then). The approvals in a tracked file
/// are taken out of it now, while it is known where they came from.
pub fn approval_would_not_count(root: &Path, p: &Proposal) -> Option<String> {
    if crate::store::is_bound(root) {
        return None;
    }
    let rel = format!(".lorefile/proposals/{}.json", p.id);
    match crate::history::held(root, &rel).and_then(|held| Ok(held && crate::history::is_tracked(root, &rel)?)) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(Unasked::Closed) => return Some("Lorefile can't open this folder's repository, so it can't tell whether this proposal's file came with it, and approvals kept in it don't count. Nothing was changed. While that is so, make a change that needs several people by hand and commit it with git.".into()),
        Err(Unasked::Failed(_)) => return Some("Lorefile could not ask git whether this proposal's file came with the repository, so it can't tell which approvals count. Nothing was changed: try again in a moment.".into()),
    }
    if let Err(e) = write(root, &Proposal { approvals: vec![], ..p.clone() }) {
        return Some(e);
    }
    if std::fs::symlink_metadata(lorefile_dir(root).join(".git")).is_ok() {
        return Some("This space's .lorefile is a git repository of its own, so approvals kept in it don't count: they could have come with it. Make .lorefile a plain folder that git doesn't track, then approve this again.".into());
    }
    Some(format!("This proposal's file is in the folder's git history, so approvals kept in it don't count: they could have come with the repository. Set it aside and have it proposed again, or take the file out of git (git rm --cached .lorefile/proposals/{}.json in the space's folder, then commit) and approve it again.", p.id))
}

/// One more person's Accept of a proposal the policy wants several people for, unless they are
/// already on it. The caller holds the space's decision lock.
pub fn add_approval(root: &Path, id: &str, by: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("no proposal {}", id))?;
    if !p.approvals.iter().any(|a| crate::policy::one_person(&a.by, by)) {
        p.approvals.push(PolicyApproval { by: by.trim().to_string(), at: now() });
    }
    write(root, &p)?;
    Ok(p)
}

/// Record the run a `learn_run` proposal came from, with the cited steps only.
pub fn set_run(root: &Path, id: &str, run: &RunRecord) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("no proposal {}", id))?;
    p.run = Some(run.clone());
    write(root, &p)?;
    Ok(p)
}

/// A proposal's id as Lorefile makes it (`p-20261212-114618-1`): letters, digits, `-` and `_`, at most
/// 100 of them. Anything else names no proposal, so it never reaches a path (0.4.14 review: on
/// Windows a `\\host\share` or `C:\` part would leave the space's folder).
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Set a waiting proposal aside because a newer one for the same file replaced it. A proposal no
/// longer waiting (a person decided it meanwhile) is left as it is, and refused.
pub fn dismiss_replaced(root: &Path, id: &str, by: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("no proposal {}", id))?;
    if p.status != "pending" {
        return Err(format!("{} is no longer waiting ({})", p.id, p.status));
    }
    p.status = "replaced".into();
    p.resolved_at = now();
    p.replaced_by = Some(by.to_string());
    write(root, &p)?;
    Ok(p)
}

/// Not now: the proposal waits no more, with who and why. Only a waiting proposal.
pub fn set_aside(root: &Path, id: &str, by: &str, why: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    if p.status != "pending" {
        return Err(format!("{} is {}", p.id, p.state_words()));
    }
    p.status = "set_aside".into();
    p.resolved_at = now();
    p.decided_by = Some(by.to_string());
    // who verified the last decider is this decision's to say again (`mark_verified`), never kept
    p.verified_by = None;
    let why: String = why.trim().chars().take(300).collect();
    p.why = if why.is_empty() { None } else { Some(why) };
    write(root, &p)?;
    Ok(p)
}

/// Look again: a set-aside proposal waits again. A replaced one never does: its replacement is the one to review.
pub fn reopen(root: &Path, id: &str, by: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    match p.status.as_str() {
        "set_aside" => {}
        "replaced" => return Err(format!("{} was replaced by a newer version from the same chat ({}); review that one instead", p.id, p.replaced_by.as_deref().unwrap_or("?"))),
        _ => return Err(format!("{} is {}, not set aside", p.id, p.state_words())),
    }
    p.status = "pending".into();
    p.resolved_at = String::new();
    p.decided_by = Some(by.to_string());
    p.verified_by = None;
    p.why = None;
    write(root, &p)?;
    Ok(p)
}

/// "Put your name on it": `by` replaces a decision's missing name (`person via …`) when given,
/// and a snapshot that held `trust_was` as the text after Accept now holds `trust_now`, so the
/// name alone never blocks Take it back.
pub fn sign(root: &Path, id: &str, by: Option<&str>, trust_was: Option<String>, trust_now: Option<String>) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    let anon = |b: &Option<String>| b.as_deref().map(|b| crate::trust::who_said(b) == "a person").unwrap_or(false);
    if let Some(by) = by {
        match p.status.as_str() {
            "accepted" if anon(&p.accepted_by) => p.accepted_by = Some(by.to_string()),
            "set_aside" if anon(&p.decided_by) => p.decided_by = Some(by.to_string()),
            _ => return Err(format!("{} already says who decided it", p.id)),
        }
        p.verified_by = None;
    }
    if let Some(snap) = p.snapshot.as_mut() {
        if trust_was != trust_now && snap.trust_after == trust_was {
            snap.trust_after = trust_now;
        }
    }
    write(root, &p)?;
    Ok(p)
}

/// Accept wrote it: who, the fixes that rode along, and how to take it back.
pub fn mark_accepted(root: &Path, id: &str, by: &str, fixes: Vec<String>, snapshot: Option<Snapshot>, commit: Option<String>, errors_before: Vec<KnownError>) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    p.status = "accepted".into();
    p.resolved_at = now();
    p.accepted_by = Some(by.to_string());
    p.verified_by = None;
    p.fixes = fixes;
    p.snapshot = snapshot;
    p.commit = commit;
    p.errors_before = errors_before;
    p.taken_back_by = None;
    write(root, &p)?;
    Ok(p)
}

/// Keep who verified the person who decided it (#73), after `mark_accepted` or `set_aside`.
pub fn mark_verified(root: &Path, id: &str, verified_by: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    p.verified_by = Some(verified_by.to_string());
    write(root, &p)?;
    Ok(p)
}

/// Accept by group: what is left of the proposal waits on, as `rest` (each file's `before` is
/// main's text now), on its branch's new tip, with the group recorded. `None` keeps the files
/// as they are (the last group: the caller marks it accepted next). Nothing else changes.
pub fn keep_rest(root: &Path, id: &str, rest: Option<Vec<ProposedFile>>, tip: Option<String>, done: GroupAccepted) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    if p.status != "pending" {
        return Err(format!("{} is {}", p.id, p.state_words()));
    }
    if let Some(rest) = rest {
        let first = rest.first().cloned().unwrap_or_default();
        p.file = first.file;
        p.content = first.content;
        p.before = first.before;
        p.name = format!("{} files", rest.len());
        p.files = rest;
    }
    if tip.is_some() {
        p.branch_commit = tip;
    }
    p.accepted_groups.push(done);
    write(root, &p)?;
    Ok(p)
}

/// Take it back: the files are as they were, and the proposal waits again.
pub fn mark_taken_back(root: &Path, id: &str, by: &str) -> Result<Proposal, String> {
    let mut p = get(root, id).ok_or_else(|| format!("there is no proposal {}", id))?;
    p.status = "pending".into();
    p.resolved_at = String::new();
    p.taken_back_by = Some(by.to_string());
    p.verified_by = None;
    p.snapshot = None;
    p.commit = None;
    p.fixes = Vec::new();
    p.errors_before = Vec::new();
    write(root, &p)?;
    Ok(p)
}

/// A waiting proposal is also its own branch, `proposals/<id>`, made from `main`'s tip and
/// committed by the agent that made it; the proposal file stays what the review screen reads.
/// Only where the space's history is its own repository. When git does not answer, or the branch
/// can't be made, the proposal waits all the same, with no branch and nothing half made.
pub fn open_branch(root: &Path, spaces_root: &Path, p: &mut Proposal) -> Option<String> {
    open_branch_kind(root, spaces_root, p, crate::branch::Kind::Proposal)
}

/// `open_branch` for a bulk import or a bundle: the same, on `imports/<id>`.
pub fn open_branch_kind(root: &Path, spaces_root: &Path, p: &mut Proposal, kind: crate::branch::Kind) -> Option<String> {
    if p.branch.is_some() || p.check.is_some() {
        return p.branch.clone();
    }
    let repo = crate::branch::Repo::of(root, spaces_root).ok()??;
    let files: Vec<(String, Option<String>)> = p.parts().into_iter().map(|(f, t, _)| (f, Some(t))).collect();
    if files.is_empty() {
        return None;
    }
    let line = crate::edit::agent_line(&p.via, &p.summary);
    let mut message = if line.is_empty() { format!("Proposed a change to {}", p.file) } else { line };
    if !p.reason.trim().is_empty() {
        message = format!("{}\n\n{}", message, p.reason.trim());
    }
    let via = if p.via.trim().is_empty() { "agent" } else { p.via.as_str() };
    match crate::branch::open(&repo, kind, &p.id, &files, via, &message) {
        Ok((name, tip)) => {
            // the file as it is now (a learned file's columns, a replay may have been added since)
            let mut fresh = get(root, &p.id).unwrap_or_else(|| p.clone());
            fresh.branch = Some(name.clone());
            fresh.branch_commit = Some(tip.clone());
            let _ = write(root, &fresh);
            p.branch = Some(name.clone());
            p.branch_commit = Some(tip);
            Some(name)
        }
        Err(e) => {
            crate::notice(&format!("warn  proposal {} waits without a branch: {}", p.id, e));
            None
        }
    }
}

/// After Accept merged it, or once it can never be accepted (replaced): the branch goes; its
/// commit stays reachable from the merge, and `branch_commit` keeps it for Take it back.
pub fn close_branch(root: &Path, spaces_root: &Path, p: &Proposal) -> Result<(), String> {
    let (Some(name), Some(_)) = (&p.branch, &p.branch_commit) else { return Ok(()) };
    let Some(repo) = crate::branch::Repo::of(root, spaces_root)? else { return Ok(()) };
    let kind = if name.starts_with("imports/") { crate::branch::Kind::Import } else { crate::branch::Kind::Proposal };
    let refname = repo.refname(kind, &p.id)?;
    match repo.tip(&refname)? {
        Some(tip) => repo.delete(&refname, &tip),
        None => Ok(()),
    }
}

/// Take it back: the proposal waits again, so its branch is there again, where it was.
pub fn reopen_branch(root: &Path, spaces_root: &Path, p: &Proposal) -> Result<(), String> {
    let (Some(name), Some(commit)) = (&p.branch, &p.branch_commit) else { return Ok(()) };
    let Some(repo) = crate::branch::Repo::of(root, spaces_root)? else { return Ok(()) };
    let kind = if name.starts_with("imports/") { crate::branch::Kind::Import } else { crate::branch::Kind::Proposal };
    let refname = repo.refname(kind, &p.id)?;
    if repo.tip(&refname)?.is_some() {
        return Ok(());
    }
    repo.set(&refname, commit, None)
}

/// Append one line to the activity log. Never fails loudly: the log is a convenience.
pub fn log(root: &Path, who: &str, text: &str, file: &str) {
    let line = json!({ "at": now(), "who": who, "text": text, "file": file });
    // a space kept in a store (#72): its state keeps the line
    if crate::store::append_activity(root, &line.to_string()) {
        return;
    }
    let Ok(path) = crate::spaces::own_path(root, "activity.jsonl") else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", line);
    }
}

/// The most recent activity entries, newest first.
pub fn activity(root: &Path, limit: usize) -> Vec<Json> {
    let text = match crate::store::activity_lines(root, limit) {
        // a space kept in a store (#72)
        Some(lines) => lines.join("\n"),
        None => return log_tail(root, limit),
    };
    let mut rows: Vec<Json> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    rows.reverse();
    rows.truncate(limit);
    rows
}

/// A folder's last `limit` entries of the activity log that read, newest first, as reading it all gives them: read from
/// its end, a piece at a time, never the whole log for its last lines (0.4.24: each suggestion ever made left a line
/// there, and Needs you reads the last 500 on each answer). A line that doesn't read is left out, as before, and so is
/// one longer than `LONGEST_LINE`, which Lorefile never writes: it is passed over, not gathered a piece at a time.
fn log_tail(root: &Path, limit: usize) -> Vec<Json> {
    use std::io::{Read, Seek, SeekFrom};
    // where `read_own` reads it, and only a plain file: never through a link
    let dir = root.join(".lorefile");
    let Some(path) = crate::spaces::no_link(&dir).ok().and_then(|_| crate::spaces::way_in(dir, "activity.jsonl").ok()) else { return Vec::new() };
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    let Ok(mut f) = std::fs::File::open(&path) else { return Vec::new() };
    let Ok(len) = f.seek(SeekFrom::End(0)) else { return Vec::new() };
    const PIECE: u64 = 64 * 1024;
    let mut rows: Vec<Json> = Vec::new();
    // how much of the file is still to read, and the start of a line whose end was read already
    let (mut at, mut rest): (u64, Vec<u8>) = (len, Vec::new());
    // passing over a line longer than `LONGEST_LINE`, back to where it begins (0.4.24's security review)
    let mut passing = false;
    while at > 0 && rows.len() < limit {
        let from = at.saturating_sub(PIECE);
        let mut piece = vec![0u8; (at - from) as usize];
        if f.seek(SeekFrom::Start(from)).is_err() || f.read_exact(&mut piece).is_err() {
            break;
        }
        if passing {
            // what follows this piece's last line break is still the long line
            match piece.iter().rposition(|b| *b == b'\n') {
                Some(i) => {
                    piece.truncate(i + 1);
                    passing = false;
                }
                None => {
                    at = from;
                    continue;
                }
            }
        } else {
            piece.extend_from_slice(&rest);
        }
        // the piece's first line may begin before it: it waits for the piece before
        let whole = if from == 0 { 0 } else { piece.iter().position(|b| *b == b'\n').map_or(piece.len(), |i| i + 1) };
        for line in piece[whole..].split(|b| *b == b'\n').rev() {
            if rows.len() == limit {
                break;
            }
            if let Some(j) = std::str::from_utf8(line).ok().and_then(|l| serde_json::from_str::<Json>(l).ok()) {
                rows.push(j);
            }
        }
        piece.truncate(whole);
        rest = piece;
        if rest.len() > LONGEST_LINE {
            rest = Vec::new();
            passing = true;
        }
        at = from;
    }
    rows
}

/// The longest activity line `log_tail` reads: Lorefile's own lines are a few hundred bytes.
const LONGEST_LINE: usize = 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_id_gets_a_suffix_and_never_overwrites() {
        let root = std::env::temp_dir().join(format!("lorefile-proposals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(proposals_dir(&root)).unwrap();
        let mut a = Proposal { id: "p-x-1".into(), file: "a.yaml".into(), content: "a".into(), created_at: now(), status: "pending".into(), ok: true, ..Default::default() };
        write_new(&root, &mut a).unwrap();
        let mut b = Proposal { id: "p-x-1".into(), file: "b.yaml".into(), content: "b".into(), created_at: now(), status: "pending".into(), ok: true, ..Default::default() };
        write_new(&root, &mut b).unwrap();
        assert_eq!(a.id, "p-x-1");
        assert_eq!(b.id, "p-x-1-2");
        assert_eq!(list(&root).len(), 2);
        assert_eq!(get(&root, "p-x-1").unwrap().file, "a.yaml", "the first proposal is intact");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 0.4.24: the log is read from its end, and gives what reading it whole gave: the newest lines that read, newest
    /// first, across pieces, with a line longer than a piece, lines that don't read, and a last line with no end.
    #[test]
    fn the_end_of_the_activity_log_reads_as_the_whole_log() {
        let root = std::env::temp_dir().join(format!("lorefile-proposals-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::spaces::lorefile_dir(&root).unwrap();
        assert!(activity(&root, 10).is_empty(), "no log yet");
        let mut text = String::new();
        for i in 0..3000 {
            if i % 97 == 0 {
                text.push_str("not a line of the log\n");
                continue;
            }
            // a line far past the longest the log reads (3 MB, no line break): passed over, as one that doesn't read
            if i == 1500 || i == 2995 {
                text.push_str(&"y".repeat(3_000_000));
                text.push('\n');
            }
            let pad = "x".repeat(if i == 2990 { 200_000 } else { i % 300 });
            text.push_str(&json!({ "at": "2026-12-17T10:00:00Z", "who": "Priya Shah via page", "text": format!("accepted p-{} {}", i, pad), "file": "glossary.yaml" }).to_string());
            text.push_str(if i % 5 == 0 { "\r\n" } else { "\n" });
        }
        text.push_str("{\"at\":\"2026-12-17T10:01:00Z\",\"who\":\"Sam Lee\",\"text\":\"last\",\"file\":\"\"}");
        std::fs::write(root.join(".lorefile/activity.jsonl"), &text).unwrap();
        let whole = |limit: usize| {
            let mut rows: Vec<Json> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
            rows.reverse();
            rows.truncate(limit);
            rows
        };
        for limit in [0, 1, 2, 5, 50, 500, 2000, 2968, 5000] {
            assert_eq!(activity(&root, limit), whole(limit), "the last {}", limit);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #73, 0.4.5 review S1: `verified_by` says who verified the last decider only. A verified
    /// set-aside, then Kim's Look again and Accept on the page, leaves no `verified_by`; so does a
    /// take-back, and a name put on a decision.
    #[test]
    fn verified_by_belongs_to_the_last_decision_only() {
        let root = std::env::temp_dir().join(format!("lorefile-proposals-verified-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(proposals_dir(&root)).unwrap();
        let mut p = Proposal { id: "p-v-1".into(), file: "a.yaml".into(), content: "a".into(), created_at: now(), status: "pending".into(), ok: true, ..Default::default() };
        write_new(&root, &mut p).unwrap();
        let verified = |root: &Path| get(root, "p-v-1").unwrap().verified_by;
        set_aside(&root, "p-v-1", "Sam via library, verified by acme-sign-in", "").unwrap();
        mark_verified(&root, "p-v-1", "acme-sign-in").unwrap();
        assert_eq!(verified(&root).as_deref(), Some("acme-sign-in"));
        reopen(&root, "p-v-1", "Kim via page").unwrap();
        assert_eq!(verified(&root), None, "Look again is Kim's");
        mark_verified(&root, "p-v-1", "acme-sign-in").unwrap();
        mark_accepted(&root, "p-v-1", "Kim via page", vec![], None, None, vec![]).unwrap();
        assert_eq!(verified(&root), None, "Kim's accept is nobody's verified one");
        mark_verified(&root, "p-v-1", "acme-sign-in").unwrap();
        mark_taken_back(&root, "p-v-1", "Kim via page").unwrap();
        assert_eq!(verified(&root), None, "a take-back clears it");
        set_aside(&root, "p-v-1", "person via page", "").unwrap();
        mark_verified(&root, "p-v-1", "acme-sign-in").unwrap();
        sign(&root, "p-v-1", Some("Kim via page"), None, None).unwrap();
        assert_eq!(verified(&root), None, "a name put on a decision clears it");
        let _ = std::fs::remove_dir_all(&root);
    }
}
