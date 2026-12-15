//! A person's draft that waits for another person (#108): "Ask for review" puts it in Needs you, on the
//! screen an agent's proposal has; Accept publishes it, written by its author and accepted by the
//! reviewer; "Not now" gives it back with a reason.
//!
//! What waits is the draft's branch itself, as it is when somebody looks: here is only who asked, when
//! and what was answered, a file for each draft in the space's `.lorefile/draft-reviews/` (so two people's
//! never stand in each other's way, #110). It is no proposal file, so
//! nothing that reads those (agents, exports, sync, a move of format) sees a draft. The caller holds the
//! space for writing.

use crate::branch::{self, Draft, Repo};
use crate::proposals::{Proposal, ProposedFile};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The kind a draft's review has among proposals.
pub const DRAFT: &str = "draft";
/// What a draft's review id starts with: `draft-sam`, for the branch `drafts/sam`.
const ID: &str = "draft-";
const FOLDER: &str = "draft-reviews";

/// One draft somebody asked a review of.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// `sam`, of `drafts/sam`.
    pub draft: String,
    /// "Sam via page".
    pub by: String,
    /// The person's id, when they signed in as themselves; none for a typed name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// The draft when they asked.
    pub tip: String,
    pub at: String,
    /// What they say about it, in their words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub says: String,
    /// "Not now": who, when and why. None while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_now: Option<NotNow>,
    /// My branch (decision 3): the saves a reviewer said "Not now" on while accepting the rest, each with
    /// why. They stay on the branch, with the reason on their card.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Left>,
}

/// One save a reviewer left on the branch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub save: String,
    pub by: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotNow {
    pub by: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// The draft a review's id names.
pub fn draft_of(id: &str) -> Option<&str> {
    id.strip_prefix(ID).filter(|d| !d.is_empty())
}

pub fn id_of(draft: &str) -> String {
    format!("{}{}", ID, draft)
}

/// Every one, in the order of the drafts' names. A file that is not the draft's its name says is none.
pub fn all(root: &Path) -> Vec<Ask> {
    let mut out: Vec<Ask> = std::fs::read_dir(root.join(".lorefile").join(FOLDER)).into_iter().flatten().flatten().filter_map(|e| get(root, e.file_name().to_str()?.strip_suffix(".json")?)).collect();
    out.sort_by(|a, b| a.draft.cmp(&b.draft));
    out
}

/// Whether this is about the draft that is there: its author asked when it was at `tip`, and has only
/// saved on since. An entry that came with the folder, or is left of an older draft, knows no such commit.
pub fn about(repo: &Repo, ask: &Ask, tip: &str) -> bool {
    ask.tip == tip || (ask.tip.len() >= 40 && ask.tip.chars().all(|c| c.is_ascii_hexdigit()) && crate::history::current().is_ancestor(&repo.top, &ask.tip, tip).unwrap_or(false))
}

/// A draft that sync made again on the new history (`drafts/sam`, from `was` to `now`) still waits for
/// its review. Nothing to say when this can't be kept: its author asks again.
pub fn moved(root: &Path, repo: &Repo, branch: &str, was: &str, now: &str) {
    let draft = repo.id_of(branch);
    if let Some(ask) = get(root, &draft).filter(|a| about(repo, a, was)) {
        let _ = set(root, &draft, Some(Ask { tip: now.to_string(), ..ask }));
    }
}

pub fn get(root: &Path, draft: &str) -> Option<Ask> {
    let plain = !draft.is_empty() && draft.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
    let text = plain.then(|| format!("{}/{}.json", FOLDER, draft)).and_then(|rel| crate::spaces::read_own(root, &rel).ok())?;
    // one that says another author than its branch has is none Lorefile wrote
    // (somebody the app signed in has a draft named by their id, `host:` and the draft's name)
    serde_json::from_str::<Ask>(&text).ok().filter(|a| a.draft == draft && (branch::draft_id(&a.by) == draft || a.person.as_deref().and_then(|p| p.strip_prefix("host:")) == Some(draft)))
}

/// Keep what is known of one draft; `None` forgets it (published, accepted, discarded).
pub fn set(root: &Path, draft: &str, ask: Option<Ask>) -> Result<(), String> {
    if ask.is_none() && get(root, draft).is_none() {
        return Ok(());
    }
    let path = crate::spaces::own_path(root, &format!("{}/{}.json", FOLDER, draft)).map_err(|e| e.to_string())?;
    let done = match ask {
        Some(a) => std::fs::create_dir_all(path.with_file_name("")).and_then(|_| crate::edit::write_beside(&path, (serde_json::to_string_pretty(&a)? + "\n").as_bytes(), crate::edit::Perms::AsItWas)),
        None => std::fs::remove_file(&path),
    };
    done.map_err(|e| format!("writing {}: {}", path.display(), e))
}

/// A draft as its reviewer sees it: lined up with main as it is now, which is what Accept writes.
pub struct Shown {
    pub ask: Ask,
    pub draft: Draft,
    /// The draft as the review screen reads a proposal.
    pub proposal: Proposal,
    /// What Accept writes; `None` takes a file out. Never the grades: Accept gives them anew.
    pub files: Vec<(String, Option<String>)>,
    /// What Accept has to be sent back: the draft's tip and these files.
    pub seen: String,
    /// Why it can't be accepted as it is: main changed the same thing.
    pub clash: Option<String>,
    /// What lining it up with main did besides: a guardrail's new number, a comment left out.
    pub said: Vec<String>,
}

/// The draft `ask` is about, as it is now; `Ok(None)` when it is gone.
pub fn shown(root: &Path, repo: &Repo, ask: &Ask) -> Result<Option<Shown>, String> {
    let Some(draft) = branch::draft(repo, &ask.draft)?.filter(|d| about(repo, ask, &d.tip)) else { return Ok(None) };
    let who = crate::trust::who_said(&ask.by);
    let (lined, said, clash) = match branch::lined_up(repo, &draft) {
        // told to its author by Update, and here to whoever reads it
        Ok(l) => (l.files, l.said.iter().map(|s| s.replacen("Your ", &format!("{}'s ", who), 1).replacen(" of yours ", &format!(" of {}'s ", who), 1)).collect(), None),
        Err(e) if crate::edit::is_silent(&e) => return Err(e),
        Err(e) => (draft.files.clone(), vec![], Some(format!("{} (This is {}'s draft: they line it up, then you can accept it.)", e, who))),
    };
    let files: Vec<(String, Option<String>)> = lined.into_iter().filter(|(f, _)| !crate::edit::is_trust_file(f)).collect();
    let parts: Vec<ProposedFile> = files.iter().map(|(f, t)| ProposedFile { file: f.clone(), content: t.clone().unwrap_or_default(), before: std::fs::read_to_string(root.join(f)).unwrap_or_default(), summary: String::new() }).collect();
    let texts: Vec<(String, String)> = parts.iter().map(|p| (p.file.clone(), p.content.clone())).collect();
    let seen = format!("{}:{}", draft.tip, crate::review::fingerprint(&texts));
    let first = parts.first().cloned().unwrap_or_default();
    let no = ask.not_now.clone().unwrap_or_default();
    let proposal = Proposal {
        id: id_of(&ask.draft),
        file: first.file,
        content: first.content,
        before: first.before,
        files: if parts.len() > 1 { parts } else { vec![] },
        reason: ask.says.clone(),
        via: ask.by.clone(),
        created_at: ask.at.clone(),
        status: if ask.not_now.is_some() { "set_aside" } else { "pending" }.into(),
        ok: true,
        kind: DRAFT.into(),
        name: who,
        branch: Some(draft.branch.clone()),
        branch_commit: Some(draft.tip.clone()),
        decided_by: ask.not_now.as_ref().map(|n| n.by.clone()),
        resolved_at: no.at,
        why: Some(no.why).filter(|w| !w.is_empty()),
        ..Default::default()
    };
    Ok(Some(Shown { ask: ask.clone(), draft, proposal, files, seen, clash, said }))
}

/// Every draft somebody asked a review of and that is still there, newest first.
pub fn every(root: &Path, repo: &Repo) -> Vec<Shown> {
    let mut out: Vec<Shown> = all(root).iter().filter_map(|a| shown(root, repo, a).ok().flatten()).collect();
    out.sort_by(|a, b| b.ask.at.cmp(&a.ask.at));
    out
}
