//! Editing the ontology from the page and from MCP while the YAML files stay
//! the only source of truth. Every change goes the same way: the folder is
//! loaded with the change laid over it (nothing touches the disk), the full
//! validator runs, and the file is written only when there are no errors.
//!
//! History is git, the one on the machine. A new space starts its own
//! repository, and every accepted change in a repository that belongs to the
//! ontology becomes one commit, the summary in words as its message and the
//! caller ("agent via MCP", "person via page") as its author. A space nested
//! inside some other project's repository is left uncommitted unless the
//! server runs with `--commit-edits`. Without git everything still works;
//! history is simply off.

use crate::loader::{self, Overrides};
use crate::ontology::{snake, Ontology};
use crate::schema::{Grade, Severity, TrustBook, TrustRecord};
use crate::trust::{self, Kind as TKind, Who};
use crate::validate::{self, Diag, Level, Report};
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;
use std::path::{Component, Path, PathBuf};
#[cfg(test)]
use std::process::{Command, Stdio};

use crate::history::{self, DiffAsk, How, LogAsk, Unanswered};
pub use crate::history::shell::{git_silent_save, is_silent, GIT_SILENT};
pub(crate) use crate::history::shell::{git_retry, git_wait, secs_words};
// what the tests below reach by name, moved with the git program's code into `history::shell`
#[cfg(test)]
use crate::history::shell::{git_silent_about, guard_from, in_words, mark_silent, parse_scoped, run_limited, runs_here, status_paths, NetEnv, NetGuard, Scoped, BATCH_SSH, FAKE_GIT};

/// When accepted changes become commits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CommitPolicy {
    /// Commit when the repository belongs to the ontology (the default).
    #[default]
    Auto,
    /// `--commit-edits`: commit even inside some other project's repository.
    Always,
    /// `--no-commit-edits`: never commit.
    Never,
}

/// How `serve` and `mcp` were started, and, after `for_space`, what that
/// means for one space.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditConfig {
    /// `--allow-edit`: writes are accepted. Off by default so a deployment stays read-only.
    pub allow: bool,
    /// Commit each accepted write. The servers decide it per space with `for_space`.
    pub commit: bool,
    /// What the flags asked for.
    pub policy: CommitPolicy,
    /// git did not answer about this space's folder (`for_space`), so whether a save would be
    /// committed is unknown: the save gate refuses it up front and nothing is written. Never set
    /// with `--no-commit-edits`, whose saves need no git.
    pub git_silent: bool,
    /// The space's history is its own repository (its top is the space folder or the folder of
    /// spaces), so drafts and proposals can be branches there (`crate::branch`). Set by `for_space`.
    pub own: bool,
    /// The server requires a review (#108): what somebody's AI app sends, another person accepts.
    pub reviewed: bool,
}

impl EditConfig {
    /// The config for one space: commits are on when edits are and the
    /// repository holding `dir` is the ontology's own (its top is the space
    /// folder or the folder of spaces), or always / never as the flags say.
    /// When git does not answer, `commit` is off and `git_silent` on: history is unknown.
    pub fn for_space(self, dir: &Path, spaces_root: &Path) -> EditConfig {
        if !self.allow {
            return EditConfig { commit: false, git_silent: false, own: false, ..self };
        }
        let (commit, git_silent, own) = match self.policy {
            CommitPolicy::Never => (false, false, false),
            CommitPolicy::Always => match owns_history(dir, spaces_root) {
                Some(own) => (true, false, own),
                None => (true, true, false),
            },
            CommitPolicy::Auto => match owns_history(dir, spaces_root) {
                Some(own) => (own, false, own),
                None => (false, true, false),
            },
        };
        EditConfig { commit, git_silent, own, ..self }
    }
}

/// Who a change is by and what it says, for its commit.
#[derive(Debug, Clone, Copy, Default)]
pub struct Note<'a> {
    /// "person via page", "agent via MCP": the commit's author, with the email `<via>@localhost`.
    pub via: &'a str,
    /// The summary in words: the commit's first line. Empty means it is said from what changed ("Edited types/order.yaml").
    pub summary: &'a str,
    /// Why, in the words of whoever asked: the commit body.
    pub reason: &'a str,
    /// The person who accepted an agent's proposal: the committer, while the agent stays the author.
    pub accepted_by: Option<&'a str>,
    /// Who approved it under the space's policy (preview `origin-policy@1`, #76): "Approved by Sam
    /// and Priya (…)", kept as the `note:` of each grade this save makes accepted.
    pub approved: Option<&'a str>,
    /// Leave `trust.yaml` as the files have it instead of stamping grades: Undo,
    /// where the file goes back with the facts it graded.
    pub keep_grades: bool,
    /// A rename or merge of a person: grades follow `trust::restamp_keep`, and `people.yaml` may be
    /// written (it is Lorefile's file, like trust.yaml).
    pub rename: bool,
    /// A People-screen action: `people.yaml` may be written.
    pub people: bool,
    /// The space as the caller has it loaded, read from the files just before this save: the
    /// save compares grades against it instead of reading every file again. `None` reads them.
    pub loaded: Option<&'a Ontology>,
    /// The commit is a merge of this branch (its name and the tip merged) into the branch the
    /// folder has checked out: Accept of a proposal branch, Publish of a draft. The files are
    /// written as by any save; the commit gets the branch's tip as its second parent.
    pub merge: Option<(&'a str, &'a str)>,
    /// The commit's author as another commit recorded it (name, email, and its date as seconds and
    /// an offset in minutes) instead of `via`: what a change sync replays keeps (#66). `None`: `via`, now.
    pub author: Option<Author<'a>>,
    /// Lines the commit's message ends with (`Corrects: s-…`, `crate::mine`): what the branch's list of
    /// saves reads. Empty: none.
    pub trailers: &'a str,
}

/// A commit's author as another commit recorded it: name, email, and its date as seconds and an
/// offset in minutes (`None`: now).
pub type Author<'a> = (&'a str, &'a str, Option<(i64, i32)>);

impl<'a> Note<'a> {
    pub fn via(via: &'a str) -> Note<'a> {
        Note { via, ..Default::default() }
    }

    /// Who the save gate stamps the grade for, and the words it writes as `by`:
    /// the person who accepted a proposal, else whoever saved.
    pub fn grader(&self) -> (Who, &'a str) {
        match self.accepted_by {
            Some(by) => (Who::Person, by),
            None => (Who::of(self.via), if self.via.trim().is_empty() { PAGE } else { self.via }),
        }
    }
}

/// The page's name in history: a person using the web page.
pub const PAGE: &str = "person via page";

/// "described Order.basket" → "Described Order.basket": a history line starts with a capital.
pub fn sentence(s: &str) -> String {
    let s = s.trim();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The history line for something an agent settled: "An agent learned: added metric success".
pub fn agent_line(via: &str, summary: &str) -> String {
    if summary.trim().is_empty() {
        String::new()
    } else if via.to_ascii_lowercase().contains("agent") {
        format!("An agent learned: {}", summary.trim())
    } else {
        sentence(summary)
    }
}

/// What a request wants to do with one file.
#[derive(Debug, Clone)]
pub enum Change {
    /// Replace (or create) the file with this text.
    Write(String),
    /// Remove the file.
    Delete,
}

/// The result of checking (and maybe applying) a change.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Path relative to the ontology folder.
    pub file: String,
    /// What was changed, for commit messages and the page ("type", "Supplier").
    pub kind: String,
    pub name: String,
    /// True when the ontology with the change applied has no errors.
    pub ok: bool,
    /// True when the file was written or deleted.
    pub written: bool,
    /// Diagnostics worth showing: every error, everything on this file, and anything the change introduced.
    pub diagnostics: Vec<Diag>,
    /// Set when the request itself was wrong (bad path, missing file, unwritable).
    pub refused: Option<String>,
    /// Short hash of the commit this change became, when it was committed.
    pub commit: Option<String>,
    /// Git trouble that did not stop the write.
    pub git_error: Option<String>,
    /// Every file of a batch, in order; `file` is the first of them.
    pub files: Vec<String>,
    /// Why an agent's change was queued instead of written: it would change something a person stands behind.
    pub held: Option<String>,
    /// The grades this save stamped in trust.yaml: "metric blended_roas: proposed".
    pub stamped: Vec<String>,
    /// The space after a written save, already compiled and checked: the caller keeps it instead
    /// of reading every file again. `None` when a fresh read could differ (see `keep`).
    pub state: Option<Kept>,
    /// Saved on this draft branch (`drafts/<name>`), not in the folder: only its author sees it until Publish.
    pub draft: Option<String>,
    /// Accept this area: what it accepted, by kind, and what it left, as its preview says it.
    pub area: Option<Json>,
    /// The manifest this save raised to the format the space then needs (format freeze spec, 5c):
    /// its text, which a queued proposal carries too, and the sentence the answer says it in.
    pub raised: Option<Raised>,
    /// Warnings that were there before, in what this change touched, and are still there (0.4.15): kept
    /// apart from `diagnostics`, so an agent that rewrites a definition hears what is still wrong in it.
    pub still_open: Vec<Diag>,
    /// The same kind of warnings in definitions this change didn't touch, said in one line (`elsewhere`).
    pub elsewhere: Vec<Diag>,
    /// The codes of the warnings the space had that are gone after this change (0.4.19), one per warning:
    /// said in the answer (`fixes`), so an agent knows what its change fixed.
    pub fixes: Vec<&'static str>,
    /// The space's warnings once this change is in (chat cards, `warnings_after`): the review's "After this: N".
    pub warnings_after: Option<usize>,
    /// The inline rows this change writes, masked, five at most (chat cards, `new_rows`), and how many more.
    pub new_rows: Vec<Json>,
    pub new_rows_more: usize,
    /// The open questions this change asks (`decided:` with `status: open`), three at most (`open_questions`).
    pub open_questions: Vec<Json>,
    /// How many more it asks than `open_questions` lists (`open_questions_more`).
    pub open_questions_more: usize,
    /// The commit a save on a branch made (`apply_draft`), never said in the answer: what a save's id comes from.
    pub branch_commit: Option<String>,
    /// What this save stops that went through before, against what its caller read (0.4.34, `review::stops_more`):
    /// each action that now stops on more, and the rules that stop it. Said in the answer (`stops_more`), never warned.
    pub stops_more: Vec<String>,
    /// What this save may contradict, as its caller may read it (0.4.35, `clash::check`): what the parents of the kinds
    /// it changes say (`parent_says`) and the rules elsewhere about the fields it writes about (`see_also`). Said in the
    /// answer, never warned.
    pub clash: crate::clash::Said,
    /// What this save changes, as a list a person can read (0.4.38, `changelist::of`): the answer's `changelist`, and
    /// `show_user`, the same in Markdown. `null` when nothing is worked out.
    pub changelist: Json,
    /// What is worth doing next in this space (0.4.38, `advice::after_save`): three at most, each with why, what to ask
    /// the person and what to send.
    pub next_steps: Vec<Json>,
}

/// How many of a save's `stops_more` its answer lists: the rest are counted on one more line.
pub const SHOWN_STOPS: usize = 12;

/// `stops_more` as an answer lists it: the first `SHOWN_STOPS`, then how many more.
pub fn stops_shown(all: &[String]) -> Vec<String> {
    let mut out: Vec<String> = all.iter().take(SHOWN_STOPS).cloned().collect();
    if all.len() > SHOWN_STOPS {
        out.push(format!("… and {} more.", all.len() - SHOWN_STOPS));
    }
    out
}

/// The warnings `before` has that `after` doesn't, by code (0.4.19), one per warning, matched by code and the
/// item each is about (`validate::warning_key`): a warning partly fixed on the same item is still there.
pub fn fixed_codes(before: &Report, after: &Report) -> Vec<&'static str> {
    crate::validate::warnings_fixed_and_left(before, after).0
}

/// The answer's words for what a change fixes (0.4.19): "Fixes 2 warnings the space had (W175, W176)."
/// Codes only: a warning's own words may name what the agent can't read.
pub fn fixes_words(codes: &[&str]) -> Option<String> {
    if codes.is_empty() {
        return None;
    }
    let mut each: Vec<&str> = codes.to_vec();
    each.sort_unstable();
    each.dedup();
    Some(format!("Fixes {} the space had ({}).", if codes.len() == 1 { "1 warning".to_string() } else { format!("{} warnings", codes.len()) }, each.join(", ")))
}

/// What a suggestion touched, to find the warnings still open in it (0.4.15): the whole files it sent
/// (`propose_change`, `propose_bundle`), or the definitions its ops changed, each with its file (`propose_patch`).
pub enum Touched {
    Files(Vec<String>),
    /// (the op's kind, the definition's name, its file), as `patch::Patch` says them.
    Defs(Vec<(String, String, String)>),
}

impl Touched {
    /// Whether a diagnostic is about something this suggestion touched.
    pub fn has(&self, d: &Diag) -> bool {
        match self {
            Touched::Files(fs) => fs.iter().any(|f| f == &d.file),
            Touched::Defs(defs) => defs.iter().any(|(kind, name, file)| {
                let about = |k: &[&str]| d.subject.as_ref().is_some_and(|s| k.contains(&s.kind) && s.name.eq_ignore_ascii_case(name));
                match kind.as_str() {
                    // a link's warning names it first: "link `Order.placed_by` …"
                    "relationship" | "link" => d.message.starts_with(&format!("link `{}`", name)),
                    "type" | "entity" => d.file == *file && about(&["entity"]),
                    "constraint" | "guardrail" => about(&["guardrail"]),
                    "term" | "word" => about(&["term", "word"]),
                    "metric" | "source" | "action" | "function" => about(&[kind.as_str()]),
                    _ => false,
                }
            }),
        }
    }
}

/// How many still-open warnings an answer lists in words; the rest are counted (`more_still_open`).
pub const SHOWN_STILL_OPEN: usize = 20;

/// The sentence a propose answer gives with the warnings still there in what it touched (0.4.15).
pub fn still_open_words(n: usize) -> String {
    format!(
        "{} already in what you changed and still there (`still_open`). Fix each one you can from what you were told (each one's `fix` says how), never by inventing a table, a field, a key or a name, and tell the user which you left, and why. Don't tell the user it is done while any is left.",
        match n {
            1 => "1 warning was".to_string(),
            n if n <= SHOWN_STILL_OPEN => format!("{} warnings were", n),
            n => format!("{} warnings (the first {} listed) were", n, SHOWN_STILL_OPEN),
        }
    )
}

/// The warnings still there in what a suggestion didn't touch (0.4.15), in one line: how many, and the
/// first three by name, so an agent never says "all fixed" while one waits elsewhere, nor rewrites what
/// it wasn't asked to.
pub fn elsewhere_line(diags: &[Diag]) -> Option<String> {
    if diags.is_empty() {
        return None;
    }
    let mut seen: Vec<String> = Vec::new();
    for d in diags {
        let n = d.subject.as_ref().map(|s| format!("{} ({})", s.name, d.code)).unwrap_or_else(|| d.code.to_string());
        if !seen.contains(&n) && seen.len() < 3 {
            seen.push(n);
        }
    }
    let more = if diags.len() > seen.len() { ", …" } else { "" };
    Some(format!("{} more in definitions you didn't change: {}{}. Fix {} only if the user asked you to change {}.", diags.len(), seen.join(", "), more, if diags.len() == 1 { "it" } else { "them" }, if diags.len() == 1 { "it" } else { "them" }))
}

/// A diagnostic as an agent reads it in an answer: its words and, where there is one, the op that fixes it.
pub fn with_fix(d: &Diag) -> Json {
    let mut j = serde_json::to_value(d).unwrap_or(Json::Null);
    if let Some(f) = crate::validate::fix_for(d) {
        j["fix"] = json!(f);
    }
    j
}

/// `ontology.yaml` (or `ontology.yml`) given a higher `format:` by a save, in the same save.
#[derive(Debug, Clone)]
pub struct Raised {
    pub file: String,
    pub text: String,
    /// "ontology.yaml says `format: 4` with this change: the space then uses the rule function
    /// `today()`, so Lorefile 0.3.3 and earlier refuse it in one sentence until upgraded."
    pub words: String,
}

/// The space a save left: the ontology and the report its check made.
pub struct Kept(pub Box<(Ontology, Report)>);

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kept(the space after the save)")
    }
}

/// The checked space as the state after a save, when reading the files again would give the
/// same: every file the save wrote was there before (a new file would be read in another place
/// in the order), and the grades it wrote read back from trust.yaml as they were stamped, into
/// a trust.yaml that was there before. Otherwise `None`, and the caller reads the files again.
fn keep(ont: Ontology, report: Report, all_existed: bool, stamp: &Stamp, trust_was_there: bool) -> Option<Kept> {
    if !all_existed {
        return None;
    }
    if let Some((text, book, _, _)) = stamp {
        if !trust_was_there || trust::parse(text).ok().as_ref() != Some(book) {
            return None;
        }
    }
    Some(Kept(Box::new((ont, report))))
}

/// trust.yaml has something in it (the loader skips an empty file, so it is not among the files read).
fn trust_is_there(root: &Path) -> bool {
    crate::store::read(root, trust::FILE).map(|t| !t.trim().is_empty()).unwrap_or(false)
}

impl Outcome {
    pub(crate) fn refuse(file: &str, why: impl Into<String>) -> Outcome {
        Outcome { file: file.to_string(), refused: Some(why.into()), ..Default::default() }
    }

    pub fn errors(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.level == Level::Error).count()
    }

    /// Moves the warnings that were there before and are about what this change touched from
    /// `diagnostics` to `still_open` (0.4.15): what the change adds stays where it was.
    pub fn split_still_open(&mut self, before: &Report, touched: &Touched) {
        let had = |d: &Diag| before.diags.iter().any(|b| crate::validate::same(b, d));
        let (mut open, rest): (Vec<Diag>, Vec<Diag>) = std::mem::take(&mut self.diagnostics).into_iter().partition(|d| d.level == Level::Warning && crate::validate::agent_fixes(d) && had(d) && touched.has(d));
        open.sort_by(|a, b| a.code.cmp(b.code));
        // one already there about a definition in the same file it didn't touch is not what it adds: it is
        // said in `elsewhere` (0.4.15 review)
        self.diagnostics = rest.into_iter().filter(|d| !(d.level == Level::Warning && crate::validate::agent_fixes(d) && had(d))).collect();
        self.still_open = open;
    }

    pub fn to_json(&self) -> Json {
        let errors = self.errors();
        let mut j = json!({
            "ok": self.ok,
            "written": self.written,
            "file": self.file,
            "kind": self.kind,
            "name": self.name,
            "errors": errors,
            "warnings": self.diagnostics.len() - errors,
            "diagnostics": self.diagnostics.iter().map(with_fix).collect::<Vec<_>>(),
        });
        // what was already wrong in what it changed, apart from what it adds (0.4.15)
        if !self.still_open.is_empty() {
            j["still_open"] = json!(self.still_open.iter().take(SHOWN_STILL_OPEN).map(with_fix).collect::<Vec<_>>());
            if self.still_open.len() > SHOWN_STILL_OPEN {
                j["more_still_open"] = json!(self.still_open.len() - SHOWN_STILL_OPEN);
            }
            j["fix_first"] = json!(still_open_words(self.still_open.len()));
        }
        if let Some(w) = elsewhere_line(&self.elsewhere) {
            j["elsewhere"] = json!(w);
        }
        // what it fixes of the warnings the space had (0.4.19)
        if let Some(w) = fixes_words(&self.fixes) {
            j["fixes"] = json!(w);
        }
        // what it stops that went through before (0.4.34, experimental): only when there is any
        if self.ok && !self.stops_more.is_empty() {
            j["stops_more"] = json!(stops_shown(&self.stops_more));
        }
        // what the shapes it builds on say, and the rules elsewhere about the fields it writes about (0.4.35,
        // experimental): only when there is any
        if self.ok {
            self.clash.put(&mut j);
            // what it changes as a list, for the card, the page and an app with neither, and what is worth doing next
            // (0.4.38, experimental)
            if !self.changelist.is_null() {
                j["changelist"] = crate::changelist::with_to_fix(&self.changelist, self.diagnostics.iter());
                j["show_user"] = json!(crate::changelist::markdown(&j["changelist"]));
            }
            if !self.next_steps.is_empty() {
                j["next_steps"] = json!(self.next_steps);
            }
        }
        // what a chat card draws (0.4.20): every value of it is here, in the text
        if let (Some(n), true) = (self.warnings_after, self.ok) {
            j["warnings_after"] = json!(n);
        }
        if !self.new_rows.is_empty() {
            j["new_rows"] = json!(self.new_rows);
            if self.new_rows_more > 0 {
                j["new_rows_more"] = json!(self.new_rows_more);
            }
        }
        if !self.open_questions.is_empty() {
            j["open_questions"] = json!(self.open_questions);
            if self.open_questions_more > 0 {
                j["open_questions_more"] = json!(self.open_questions_more);
            }
        }
        if !self.files.is_empty() {
            j["files"] = json!(self.files);
        }
        if let Some(r) = &self.refused {
            j["error"] = json!(r);
        }
        if let Some(c) = &self.commit {
            j["commit"] = json!(c);
        }
        if let Some(e) = &self.git_error {
            j["git_error"] = json!(e);
        }
        // only what was really stamped: a change that was queued or refused graded nothing
        if self.written && !self.stamped.is_empty() {
            j["grades"] = json!(self.stamped);
        }
        if let Some(h) = &self.held {
            j["held"] = json!(h);
        }
        if let Some(d) = &self.draft {
            j["draft"] = json!(d);
        }
        if let (true, Some(a)) = (self.written, &self.area) {
            j["area"] = a.clone();
        }
        if let Some(r) = &self.raised {
            j["format"] = json!(r.words);
        }
        j
    }

    /// HTTP status for this outcome: 400 bad request, 422 refused by the validator, 200 otherwise.
    pub fn status(&self) -> u16 {
        if self.refused.is_some() {
            400
        } else if !self.ok {
            422
        } else {
            200
        }
    }
}

// ---------------------------------------------------------------------------
// Path safety
// ---------------------------------------------------------------------------

/// Top-level folders the loader never reads; writing there would silently do nothing.
const IGNORED_TOP: [&str; 2] = ["data", "target"];

/// Normalise a user-supplied path and refuse anything that is not a YAML file
/// strictly inside the ontology folder. Pure: looks at the string only.
pub fn safe_rel_path(file: &str) -> Result<String, String> {
    let trimmed = file.trim();
    if trimmed.is_empty() {
        return Err("file is required, e.g. types/supplier.yaml".into());
    }
    if trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("file path may not contain backslashes or NUL".into());
    }
    if trimmed.starts_with('~') {
        return Err("file path must be relative to the ontology folder".into());
    }
    let p = Path::new(trimmed);
    let mut parts: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::Normal(s) => {
                let s = s.to_string_lossy().to_string();
                if s.starts_with('.') {
                    return Err(format!("`{}` is hidden; the loader skips hidden files and folders", s));
                }
                parts.push(s);
            }
            Component::ParentDir => {
                return Err("file path may not contain `..`; it must stay inside the ontology folder".into());
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err("file path must be relative to the ontology folder".into());
            }
        }
    }
    let Some(last) = parts.last() else {
        return Err("file is required, e.g. types/supplier.yaml".into());
    };
    let lp = Path::new(last);
    let ext = lp.extension().and_then(|e| e.to_str()).unwrap_or("");
    let stem = lp.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if !(ext == "yaml" || ext == "yml") || stem.is_empty() {
        return Err(format!("`{}` must be a YAML file (.yaml)", last));
    }
    if parts.len() > 1 && IGNORED_TOP.contains(&parts[0].as_str()) {
        return Err(format!("the loader does not read files under {}/", parts[0]));
    }
    crate::bucket::can_be_kept(&parts.join("/"))?;
    Ok(parts.join("/"))
}

/// Turn a safe relative path into an absolute one and make sure it really is
/// under the root, symlinks included: the deepest existing ancestor is
/// canonicalised and must still be inside the (canonical) root.
pub fn resolve_in_root(root: &Path, rel: &str) -> Result<PathBuf, String> {
    // a space kept in a store (#72) has no folder and no link: its paths are fenced by
    // `safe_rel_path` alone, and what is joined here is read through the store (`store::read_at`)
    if crate::store::is_bound(root) {
        return Ok(root.join(rel));
    }
    let root_c = root.canonicalize().map_err(|e| format!("ontology folder {}: {}", root.display(), e))?;
    let full = root_c.join(rel);
    let mut probe: &Path = full.as_path();
    loop {
        if probe.exists() {
            let c = probe.canonicalize().map_err(|e| e.to_string())?;
            if !c.starts_with(&root_c) {
                return Err(format!("`{}` resolves outside the ontology folder", rel));
            }
            break;
        }
        match probe.parent() {
            Some(p) => probe = p,
            None => break,
        }
    }
    Ok(full)
}

// ---------------------------------------------------------------------------
// What a file declares
// ---------------------------------------------------------------------------

fn scalar(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Names of the items in a `key:` list, joined ("SC-001, SC-002, +3 more").
fn list_names(v: &Yaml, list: &str, key: &str) -> Option<String> {
    let seq = v.get(list)?.as_sequence()?;
    let names: Vec<String> = seq.iter().filter_map(|i| i.get(key).and_then(scalar)).collect();
    if names.is_empty() {
        return None;
    }
    let mut s = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 3 {
        s.push_str(&format!(", +{} more", names.len() - 3));
    }
    Some(s)
}

/// What a YAML text declares, for commit messages and the page: ("type", "Supplier").
pub fn describe_content(rel: &str, content: &str) -> (String, String) {
    let fallback = || ("file".to_string(), rel.to_string());
    let v: Yaml = match serde_yaml::from_str(content) {
        Ok(v) => v,
        Err(_) => return fallback(),
    };
    let one = |key: &str, kind: &str| v.get(key).and_then(scalar).map(|n| (kind.to_string(), n));
    let many = |list: &str, key: &str, kind: &str| list_names(&v, list, key).map(|n| (kind.to_string(), n));
    one("entity", "type")
        .or_else(|| many("entities", "entity", "type"))
        .or_else(|| one("relationship", "relationship"))
        .or_else(|| many("relationships", "relationship", "relationship"))
        .or_else(|| many("constraints", "id", "rule"))
        .or_else(|| one("action", "action"))
        .or_else(|| many("actions", "action", "action"))
        .or_else(|| one("connection", "source"))
        .or_else(|| many("sources", "connection", "source"))
        .or_else(|| one("metric", "metric"))
        .or_else(|| many("metrics", "metric", "metric"))
        .or_else(|| one("function", "function"))
        .or_else(|| many("functions", "function", "function"))
        .or_else(|| v.get("terms").map(|_| ("glossary".to_string(), rel.to_string())))
        .or_else(|| {
            let is_manifest = v.get("areas").is_some() || Path::new(rel).file_name().and_then(|f| f.to_str()).map(|f| f.starts_with("ontology.")).unwrap_or(false);
            if is_manifest {
                Some(("manifest".to_string(), v.get("name").and_then(scalar).unwrap_or_else(|| rel.to_string())))
            } else {
                None
            }
        })
        .unwrap_or_else(fallback)
}

// ---------------------------------------------------------------------------
// Check and apply
// ---------------------------------------------------------------------------

/// Load the folder with the change laid over it and run the validator.
/// Returns the would-be ontology and its full report. Nothing is written.
pub fn check(root: &Path, rel: &str, change: &Change) -> anyhow::Result<(Ontology, Report)> {
    // a save of one file (`apply`) comes through here, not `compile_save_raised`: the same question about a space
    // its saver can't open (access per space)
    if let Change::Write(text) = change {
        if let Some(sentence) = crate::rules::names_unopened(root, &[(rel.to_string(), Some(text.clone()))]) {
            anyhow::bail!("{}", sentence);
        }
    }
    let mut ov = Overrides::new();
    ov.insert(
        rel.to_string(),
        match change {
            Change::Write(text) => Some(text.clone()),
            Change::Delete => None,
        },
    );
    check_many(root, &ov)
}

/// The ontology as it would be with every override applied, compiled and checked.
pub fn check_many(root: &Path, ov: &Overrides) -> anyhow::Result<(Ontology, Report)> {
    let ont = compile_many(root, ov)?;
    let report = validate::validate(&ont);
    Ok((ont, report))
}

/// `check_many` without the checks, for a caller that only reads the ontology (the next op of a
/// plan, what a save would overwrite): the same ontology, without validating it.
pub fn compile_many(root: &Path, ov: &Overrides) -> anyhow::Result<Ontology> {
    Ok(Ontology::from_raw(loader::load_with(root, ov)?))
}

/// `ontology.yaml`'s text with its top-level `format:` key set to `n`, keeping every comment: the
/// line that is the key replaced, or a line added after `version:` (or `name:`). Each try is
/// parsed back, and kept only when it reads as the same manifest with `format: n`, so a line that
/// only looks like the key (inside a description that runs over several lines) is never written
/// into. A manifest neither try sets (flow style, a quoted key) is written again from its parse,
/// without its comments; one that doesn't parse comes back unchanged, and the save says so.
pub fn format_text(text: &str, n: u32) -> String {
    keep_line_ends(Some(text), &format_text_lf(text, n))
}

/// `new` with the line ends of `old`, the text it replaces (0.3.6): a file whose lines end in CRLF
/// (written on Windows) keeps CRLF when Lorefile writes it again, and one whose lines end in LF
/// keeps LF, whichever a save's text came with. Read from `old`'s first line end; a new file, or
/// one with no line end yet, is written as given. A YAML file reads the same with either. And the
/// last line end (0.4.4, #63): a file whose last line ends without one still does, and one whose
/// last line ends in one still does, so a save that changes one line elsewhere doesn't also show
/// the last line changed; a new file is written as given.
pub fn keep_line_ends(old: Option<&str>, new: &str) -> String {
    let Some(old) = old.filter(|o| !o.is_empty()) else { return new.to_string() };
    let crlf = old.find('\n').map(|i| old[..i].ends_with('\r'));
    let mut out = match crlf {
        Some(true) => new.replace("\r\n", "\n").replace('\n', "\r\n"),
        Some(false) => new.replace("\r\n", "\n"),
        None => new.to_string(),
    };
    if !old.ends_with('\n') {
        let end = if out.ends_with("\r\n") { 2 } else { usize::from(out.ends_with('\n')) };
        out.truncate(out.len() - end);
    } else if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(if crlf == Some(true) { "\r\n" } else { "\n" });
    }
    out
}

/// `format_text` with every line ending in LF.
fn format_text_lf(text: &str, n: u32) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let joined = |ls: &[String]| {
        let mut out = ls.join("\n");
        out.push('\n');
        out
    };
    let Ok(Yaml::Mapping(was)) = serde_yaml::from_str::<Yaml>(text) else { return text.to_string() };
    let key = Yaml::String("format".into());
    let mut want = was.clone();
    want.insert(key.clone(), Yaml::Number(n.into()));
    let right = |t: &str| matches!(serde_yaml::from_str::<Yaml>(t), Ok(Yaml::Mapping(m)) if m == want);
    // the line that is the key
    for i in (0..lines.len()).filter(|i| lines[*i].starts_with("format:")) {
        let mut ls: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        ls[i] = format!("format: {}", n);
        let t = joined(&ls);
        if right(&t) {
            return t;
        }
    }
    // a line of its own, when the manifest has no such key yet
    if !was.contains_key(&key) {
        let at = lines.iter().position(|l| l.starts_with("version:")).or_else(|| lines.iter().position(|l| l.starts_with("name:"))).map(|i| i + 1).unwrap_or(lines.len());
        let mut ls: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        ls.insert(at, format!("format: {}", n));
        let t = joined(&ls);
        if right(&t) {
            return t;
        }
    }
    crate::patch::write_yaml(text, &Yaml::Mapping(want)).unwrap_or_else(|_| text.to_string())
}

/// W157's sentence when the space on disk (with `base`, a draft's files, laid over it) says an
/// older format than this binary writes: every save, import, accept, grade and undo answers with it
/// and writes nothing, until a person runs `lorefile migrate` (format freeze spec, step 2: read,
/// don't write). Asked of the files as they are, never of the change being saved, so a change can't
/// lift the space to format 5 by writing the number alone. A folder with no YAML file yet is a new
/// space, not an old one.
pub fn older_on_disk(root: &Path, base: &Overrides) -> Option<String> {
    let name = loader::manifest_rel(root, base);
    let text = match base.get(name) {
        Some(t) => t.clone(),
        None => crate::store::read(root, name).ok(),
    };
    let said = match text.as_deref().map(serde_yaml::from_str::<Yaml>) {
        Some(Ok(v)) => match loader::format_of(&v) {
            Ok(f) => f,
            // no whole number: refused as E019 by the newer-format gate, not here
            Err(_) => return None,
        },
        // a manifest that doesn't parse: the save's own compile says why
        Some(Err(_)) => return None,
        None => {
            let any_yaml = walkdir::WalkDir::new(root).max_depth(3).into_iter().flatten().any(|e| {
                let n = e.file_name().to_string_lossy();
                e.file_type().is_file() && (n.ends_with(".yaml") || n.ends_with(".yml"))
            });
            if !any_yaml {
                return None;
            }
            None
        }
    };
    let f = said.unwrap_or(1);
    (f < crate::schema::FORMAT).then(|| crate::schema::older_sentence(f))
}

/// `ontology.yaml`'s text with `format:` set to what the space needs, when it says less (format
/// freeze spec, step 5c). `ont` is the space compiled with a save's files laid over it, and
/// `manifest` the text of the `ontology.yaml` that compile read. `None` when the space says enough,
/// says a format newer than this build, or has no `ontology.yaml`. Asked after the compile, so a
/// need only the whole space can see is written in the same save: whether `applies_to: validity`
/// names a field set or an entity, the guardrail's own file can't tell.
pub fn raised_manifest(ont: &Ontology, manifest: Option<&str>) -> Option<String> {
    if !needs_raise(ont) {
        return None;
    }
    manifest.map(|t| format_text(t, ont.format_needed().0))
}

/// Does the space need a higher `format:` than its manifest says (and can this build write it)?
pub fn needs_raise(ont: &Ontology) -> bool {
    if ont.newer_refusal().is_some() {
        return false;
    }
    let need = ont.format_needed().0;
    need >= 2 && need > ont.format
}

/// A save's files compiled over the space (with `base`, a draft's files, laid under them), and
/// `ontology.yaml` added to them, or changed, to say the format the space then needs when it says
/// less; compiled once more with it. The one place a save works out the format number: every save
/// (`apply_files`, `apply`, `apply_draft`, `bundle::queue`, the sheets, Ossie and RDF imports) comes
/// through here, so an older Lorefile refuses the space in words instead of misreading it.
pub fn compile_save(root: &Path, base: &Overrides, files: &mut Vec<(String, Option<String>)>) -> anyhow::Result<(Ontology, Report)> {
    compile_save_raised(root, base, files, &mut None)
}

/// `compile_save`, saying in `raised` when it gave the manifest a higher `format:`.
pub fn compile_save_raised(root: &Path, base: &Overrides, files: &mut Vec<(String, Option<String>)>, raised: &mut Option<Raised>) -> anyhow::Result<(Ontology, Report)> {
    let overlay = |files: &[(String, Option<String>)]| -> Overrides {
        let mut ov = base.clone();
        for (f, t) in files {
            ov.insert(f.clone(), t.clone());
        }
        ov
    };
    // a space in an older format is read, never written, until a person migrates it (W157)
    if let Some(sentence) = older_on_disk(root, base) {
        anyhow::bail!("{}", sentence);
    }
    // nor does a save name a space its saver can't open, through `uses:` or a reference (access per space)
    if let Some(sentence) = crate::rules::names_unopened(root, files) {
        anyhow::bail!("{}", sentence);
    }
    // each text keeps the line ends of the file it replaces (a draft's, or the folder's), so what is
    // checked, proposed, written and committed is the same text
    for (f, t) in files.iter_mut() {
        let Some(text) = t.as_mut() else { continue };
        let was = match base.get(f.as_str()) {
            Some(b) => b.clone(),
            None => safe_rel_path(f).ok().and_then(|rel| crate::store::read(root, &rel).ok()),
        };
        *text = keep_line_ends(was.as_deref(), text);
    }
    let (ont, report) = check_many(root, &overlay(files))?;
    // a space (or a base it uses) in a newer format is never written by this one (E019)
    if let Some(sentence) = ont.newer_refusal() {
        anyhow::bail!("{}", sentence);
    }
    // ontology.yaml, or ontology.yml where that is the space's manifest
    let name = loader::manifest_rel(root, &overlay(files));
    let manifest = match files.iter().find(|(f, _)| f == name) {
        Some((_, t)) => t.clone(),
        None => match base.get(name) {
            Some(t) => t.clone(),
            None => crate::store::read(root, name).ok(),
        },
    };
    // an empty manifest (or one of comments only) is read as none: there is no manifest to raise,
    // as for a space without one, and the save goes on (W118 still asks)
    let manifest = manifest.filter(|t| !matches!(serde_yaml::from_str::<Yaml>(t), Ok(Yaml::Null)));
    let Some(text) = raised_manifest(&ont, manifest.as_deref()) else { return Ok((ont, report)) };
    let (need, why) = ont.format_needed();
    let older = match need {
        4 => "Lorefile 0.3.3 and earlier",
        3 => "Lorefile 0.2.0",
        _ => "Lorefile 0.1.0",
    };
    let why: Vec<&str> = why.iter().map(|w| w.as_str()).collect();
    *raised = Some(Raised { file: name.to_string(), text: text.clone(), words: format!("{} says `format: {}` with this change: the space then uses {}, so {} refuse it in one sentence until upgraded", name, need, crate::validate::and_words(&why), older) });
    match files.iter_mut().find(|(f, _)| f == name) {
        Some(e) => e.1 = Some(text),
        None => files.push((name.into(), Some(text))),
    }
    let (ont, report) = check_many(root, &overlay(files))?;
    // the number has to have landed in the manifest's own `format:` key, or the save says why not
    if ont.format < need {
        anyhow::bail!("this save needs `format: {}` in {}, and Lorefile could not write it there (its `format:` key is written in a way Lorefile doesn't change): set it by hand, then save again", need, name);
    }
    Ok((ont, report))
}

/// `compile_save` for an import's files, which are all written (none deleted).
pub fn compile_import(root: &Path, files: &mut Vec<(String, String)>) -> anyhow::Result<(Ontology, Report)> {
    compile_import_raised(root, files, &mut None)
}

/// `compile_import`, saying in `raised` when it gave the manifest a higher `format:`.
pub fn compile_import_raised(root: &Path, files: &mut Vec<(String, String)>, raised: &mut Option<Raised>) -> anyhow::Result<(Ontology, Report)> {
    let mut set: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
    let out = compile_save_raised(root, &Overrides::new(), &mut set, raised)?;
    *files = set.into_iter().filter_map(|(f, t)| t.map(|t| (f, t))).collect();
    Ok(out)
}

/// Several files as one change: compiled together, judged by the diagnostics
/// that are new or about one of these files, written together, committed as
/// one commit. The way a batch of `propose_patch` ops lands.
pub fn apply_many(root: &Path, cfg: EditConfig, before: &Report, files: &[(String, String)], note: &Note, label: Option<(&str, &str)>) -> Outcome {
    let set: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
    apply_files(root, cfg, before, &set, note, label)
}

/// `apply_many` where a file can also go: `None` deletes it. Undo uses this,
/// so putting a change back passes the same gate as making it.
pub fn apply_files(root: &Path, cfg: EditConfig, before: &Report, files: &[(String, Option<String>)], note: &Note, label: Option<(&str, &str)>) -> Outcome {
    if files.is_empty() {
        return Outcome::refuse("", "nothing to change");
    }
    if cfg.allow && cfg.git_silent {
        return Outcome::refuse(&files[0].0, git_silent_save());
    }
    if let Some(sentence) = older_on_disk(root, &Overrides::new()) {
        return Outcome::refuse(&files[0].0, sentence);
    }
    // a space kept in a store (#72): its version before anything is read, to commit against
    let start = match store_start(root).filter(|_| cfg.allow) {
        Some(Ok(rev)) => Some(rev),
        Some(Err(e)) => return Outcome::refuse(&files[0].0, e),
        None => None,
    };
    let bound = crate::store::is_bound(root);
    let mut rels: Vec<String> = Vec::new();
    let mut fulls: Vec<PathBuf> = Vec::new();
    for (file, text) in files {
        let rel = match safe_rel_path(file) {
            Ok(r) => r,
            Err(e) => return Outcome::refuse(file, e),
        };
        if is_trust_file(&rel) && !note.keep_grades {
            return Outcome::refuse(&rel, trust::REFUSED);
        }
        if is_people_file(&rel) && !(note.keep_grades || note.rename || note.people) {
            return Outcome::refuse(&rel, PEOPLE_REFUSED);
        }
        let full = match resolve_in_root(root, &rel) {
            Ok(p) => p,
            Err(e) => return Outcome::refuse(&rel, e),
        };
        match text {
            Some(t) if t.trim().is_empty() => return Outcome::refuse(&rel, "content is empty; to remove a file use delete"),
            None if !(if bound { crate::store::is_file(root, &rel) } else { full.is_file() }) => return Outcome::refuse(&rel, format!("{} does not exist", rel)),
            _ => {}
        }
        rels.push(rel);
        fulls.push(full);
    }
    if let Err(e) = crate::onename::check(root, &Overrides::new(), rels.iter().map(String::as_str)) {
        return Outcome::refuse(&rels[0], e);
    }
    let (kind, name) = match label {
        Some((k, n)) if !k.is_empty() && !n.is_empty() => (k.to_string(), n.to_string()),
        _ => ("batch".to_string(), format!("{} files", rels.len())),
    };
    let mut out = Outcome { file: rels[0].clone(), files: rels.clone(), kind, name, ..Default::default() };
    // one writer at a time for the read-modify-write of trust.yaml, across processes
    let _lock = if cfg.allow {
        match TrustLock::take(root) {
            Ok(l) => Some(l),
            Err(e) => return Outcome::refuse(&rels[0], e),
        }
    } else {
        None
    };
    let mut set: Vec<(String, Option<String>)> = rels.iter().zip(files.iter()).map(|(rel, (_, text))| (rel.clone(), text.clone())).collect();
    let (mut after_ont, after) = match compile_save_raised(root, &Overrides::new(), &mut set, &mut out.raised) {
        Ok(x) => x,
        Err(e) => {
            out.refused = Some(format!("{:#}", e));
            return out;
        }
    };
    // the space needs a newer format than it says: the manifest is written with the number, in this save
    if set.len() > rels.len() {
        let name = set[set.len() - 1].0.clone();
        match resolve_in_root(root, &name) {
            Ok(p) => fulls.push(p),
            Err(e) => return Outcome::refuse(&name, e),
        }
        rels.push(name);
        out.files = rels.clone();
    }
    let files: &[(String, Option<String>)] = &set;
    let stamp = match stamp_for(root, note, &after_ont) {
        Ok(s) => s,
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    let after = match &stamp {
        Some((_, book, said, _)) => {
            after_ont.set_trust(Some(book.clone()));
            out.stamped = said.clone();
            validate::validate(&after_ont)
        }
        None => after,
    };
    let existed = |d: &Diag| before.diags.iter().any(|b| crate::validate::same(b, d) && b.file == d.file);
    out.diagnostics = after.diags.iter().filter(|d| rels.contains(&d.file) || !existed(d)).cloned().collect();
    out.diagnostics.sort_by_key(|d| if d.level == Level::Error { 0 } else { 1 });
    out.fixes = fixed_codes(before, &after);
    out.ok = !out.diagnostics.iter().any(|d| d.level == Level::Error);
    if !out.ok || !cfg.allow {
        return out;
    }
    let all_existed = if bound { rels.iter().all(|r| crate::store::is_file(root, r)) } else { fulls.iter().all(|f| f.is_file()) };
    // a space kept in a store (#72): the files and the grades, handed to it as one commit
    if let Some(expect) = start {
        let trust_was_there = stamp.is_some() && trust_is_there(root);
        let fallback = match (label, rels.len()) {
            (Some((k, n)), _) if !k.is_empty() && !n.is_empty() => format!("Changed the {} {}", k, n),
            (_, 1) if files[0].1.is_none() => format!("Deleted {}", rels[0]),
            (_, 1) => format!("Edited {}", rels[0]),
            (_, n) => format!("Changed {} files: {}", n, rels.join(", ")),
        };
        let set: Vec<(String, Option<String>)> = rels.iter().zip(files.iter()).map(|(r, (_, t))| (r.clone(), t.clone())).collect();
        match store_commit(root, expect, &set, &stamp, note, &fallback) {
            Ok(rev) => out.commit = Some(rev),
            Err(e) => {
                out.ok = false;
                out.refused = Some(e);
                return out;
            }
        }
        out.written = true;
        let saved_files: Vec<(String, Option<String>)> = set.into_iter().chain(stamp.is_some().then(|| (trust::FILE.to_string(), None))).collect();
        // event: no activity line here; every save tells the host (#74), its caller writes the line
        crate::events::emit(root, crate::events::saved(note.grader().1, &saved_files, &subject(note, &fallback), out.commit.clone(), &note.loaded.into_iter().chain([&after_ont]).collect::<Vec<_>>()));
        out.state = keep(after_ont, after, all_existed, &stamp, trust_was_there);
        return out;
    }
    let trust_was_there = stamp.is_some() && trust_is_there(root);
    // a save that will be committed asks the history first, so a file it can't commit (a filtered
    // one) is refused before anything is written (0.4.6 lane F)
    if cfg.commit {
        let mut will: Vec<PathBuf> = fulls.iter().zip(files.iter()).filter(|(_, (_, t))| t.is_some()).map(|(f, _)| f.clone()).collect();
        if stamp.is_some() {
            will.push(root.join(trust::FILE));
        }
        if let Some(e) = commit_refused(root, &will, note.merge.is_some()) {
            out.ok = false;
            out.refused = Some(e);
            return out;
        }
    }
    // another process reading the space waits until every file is written (`being_written`)
    let writing = Writing::start(root);
    // trust.yaml first: a crash between the two leaves a harmless orphan grade (W114), never an unflagged fact
    let trust_full = match write_stamp(root, &stamp) {
        Ok(p) => p,
        Err(e) => {
            out.ok = false;
            out.refused = Some(e);
            return out;
        }
    };
    for (full, (_, text)) in fulls.iter().zip(files.iter()) {
        let done = match text {
            Some(t) => write_atomic(full, t),
            None => std::fs::remove_file(full).map_err(|e| e.to_string()),
        };
        if let Err(e) = done {
            out.ok = false;
            out.refused = Some(format!("could not write {}: {}", full.display(), e));
            return out;
        }
    }
    drop(writing);
    out.written = true;
    let fallback = match (label, rels.len()) {
        (Some((k, n)), _) if !k.is_empty() && !n.is_empty() => format!("Changed the {} {}", k, n),
        (_, 1) if files[0].1.is_none() => format!("Deleted {}", rels[0]),
        (_, 1) => format!("Edited {}", rels[0]),
        (_, n) => format!("Changed {} files: {}", n, rels.join(", ")),
    };
    let saved_files: Vec<(String, Option<String>)> = rels.iter().zip(files.iter()).map(|(r, (_, t))| (r.clone(), t.clone())).chain(trust_full.is_some().then(|| (trust::FILE.to_string(), None))).collect();
    if cfg.commit {
        let mut paths = fulls.clone();
        paths.extend(trust_full);
        match commit_many(root, &paths, &message(note, &fallback), note) {
            Ok(h) => out.commit = h,
            Err(e) => out.git_error = Some(e),
        }
    }
    // event: no activity line here; every save tells the host (#74), its caller writes the line
    crate::events::emit(root, crate::events::saved(note.grader().1, &saved_files, &subject(note, &fallback), out.commit.clone(), &note.loaded.into_iter().chain([&after_ont]).collect::<Vec<_>>()));
    out.state = keep(after_ont, after, all_existed, &stamp, trust_was_there);
    out
}

/// The files a save writes, each with its new text (`None` removes it).
type SaveFiles = Vec<(String, Option<String>)>;

/// A person's save from the page while the space's history is its own: checked as the space with
/// their draft laid over it plus this change, and committed to their draft branch
/// (`drafts/<name>`, made from `main` by the first save). Neither the folder nor `main` changes, so
/// agents and everyone else go on reading `main`; the person sees the draft laid over it until
/// Publish (`crate::branch`). `before` is the report of the space as the person sees it (the draft
/// laid over main), and `note.loaded` that space. The answer's `state` is that space after the save.
/// `apply_draft_in`, reading each base beside the space with this person's branch of it (0.4.33).
#[allow(clippy::too_many_arguments)] // the space, the person's branch and the save; a struct would only rename them
pub fn apply_draft(root: &Path, cfg: EditConfig, repo: &crate::branch::Repo, id: &str, draft: Option<&crate::branch::Draft>, before: &Report, files: &[(String, Option<String>)], note: &Note, label: Option<(&str, &str)>) -> Outcome {
    crate::compose::on_branch(id, || apply_draft_in(root, cfg, repo, id, draft, before, files, note, label))
}

#[allow(clippy::too_many_arguments)]
fn apply_draft_in(root: &Path, cfg: EditConfig, repo: &crate::branch::Repo, id: &str, draft: Option<&crate::branch::Draft>, before: &Report, files: &[(String, Option<String>)], note: &Note, label: Option<(&str, &str)>) -> Outcome {
    if files.is_empty() {
        return Outcome::refuse("", "nothing to change");
    }
    if cfg.git_silent {
        return Outcome::refuse(&files[0].0, git_silent_save());
    }
    let base: Overrides = draft.map(|d| d.overrides()).unwrap_or_default();
    if let Some(sentence) = older_on_disk(root, &base) {
        return Outcome::refuse(&files[0].0, sentence);
    }
    let view = |rel: &str| -> Option<String> {
        match base.get(rel) {
            Some(t) => t.clone(),
            None => std::fs::read_to_string(root.join(rel)).ok(),
        }
    };
    let mut rels: Vec<String> = Vec::new();
    let mut existed = true;
    for (file, text) in files {
        let rel = match safe_rel_path(file) {
            Ok(r) => r,
            Err(e) => return Outcome::refuse(file, e),
        };
        if is_trust_file(&rel) && !note.keep_grades {
            return Outcome::refuse(&rel, trust::REFUSED);
        }
        if is_people_file(&rel) && !(note.keep_grades || note.rename || note.people) {
            return Outcome::refuse(&rel, PEOPLE_REFUSED);
        }
        if let Err(e) = resolve_in_root(root, &rel) {
            return Outcome::refuse(&rel, e);
        }
        let there = view(&rel).is_some();
        match text {
            Some(t) if t.trim().is_empty() => return Outcome::refuse(&rel, "content is empty; to remove a file use delete"),
            None if !there => return Outcome::refuse(&rel, format!("{} does not exist", rel)),
            _ => {}
        }
        existed &= there;
        rels.push(rel);
    }
    if let Err(e) = crate::onename::check(root, &base, rels.iter().map(String::as_str)) {
        return Outcome::refuse(&rels[0], e);
    }
    let (kind, name) = match label {
        Some((k, n)) if !k.is_empty() && !n.is_empty() => (k.to_string(), n.to_string()),
        _ if rels.len() == 1 => describe_content(&rels[0], &files[0].1.clone().or_else(|| view(&rels[0])).unwrap_or_default()),
        _ => ("batch".to_string(), format!("{} files", rels.len())),
    };
    let mut out = Outcome { file: rels[0].clone(), files: if rels.len() > 1 { rels.clone() } else { vec![] }, kind, name, ..Default::default() };
    let mut set: Vec<(String, Option<String>)> = rels.iter().zip(files.iter()).map(|(rel, (_, text))| (rel.clone(), text.clone())).collect();
    let (mut after_ont, after) = match compile_save_raised(root, &base, &mut set, &mut out.raised) {
        Ok(x) => x,
        Err(e) => {
            out.refused = Some(format!("{:#}", e));
            return out;
        }
    };
    // the space needs a newer format than it says: the draft's manifest gets the number, in this save
    if set.len() > rels.len() {
        let name = set[set.len() - 1].0.clone();
        existed &= view(&name).is_some();
        rels.push(name);
        out.files = rels.clone();
    }
    let files: &[(String, Option<String>)] = &set;
    let stamp = match stamp_over(root, note, &after_ont, || view(trust::FILE).unwrap_or_default()) {
        Ok(s) => s,
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    let after = match &stamp {
        Some((_, book, said, _)) => {
            after_ont.set_trust(Some(book.clone()));
            out.stamped = said.clone();
            validate::validate(&after_ont)
        }
        None => after,
    };
    let was = |d: &Diag| before.diags.iter().any(|b| crate::validate::same(b, d) && b.file == d.file);
    out.diagnostics = after.diags.iter().filter(|d| rels.contains(&d.file) || !was(d)).cloned().collect();
    out.diagnostics.sort_by_key(|d| if d.level == Level::Error { 0 } else { 1 });
    out.fixes = fixed_codes(before, &after);
    out.ok = !out.diagnostics.iter().any(|d| d.level == Level::Error);
    if !out.ok || !cfg.allow {
        return out;
    }
    let fallback = match (label, rels.len()) {
        (Some((k, n)), 1) if !k.is_empty() && !n.is_empty() && existed => format!("Changed the {} {}", k, n),
        (Some((k, n)), 1) if !k.is_empty() && !n.is_empty() => format!("Added the {} {}", k, n),
        (_, 1) if files[0].1.is_none() => format!("Deleted {}", rels[0]),
        (_, 1) if existed => format!("Edited {}", rels[0]),
        (_, 1) => format!("Created {}", rels[0]),
        (_, n) => format!("Changed {} files: {}", n, rels.join(", ")),
    };
    // a file under the space's private/ folder has no history: written to the folder, never into
    // the draft branch, which Publish merges into main (the 0.4.4 review's item 6), as a save on
    // main and Move to private/ keep it out
    let (kept_here, mut commit_files): (SaveFiles, SaveFiles) = rels.iter().cloned().zip(files.iter().map(|(_, t)| t.clone())).partition(|(rel, _)| crate::private::under_private(rel));
    if let Some((text, _, _, private)) = &stamp {
        commit_files.push((trust::FILE.to_string(), Some(text.clone())));
        // the grades of private definitions have no history: written beside the draft, never in it
        if let Some(p) = private {
            if let Ok(full) = resolve_in_root(root, trust::PRIVATE_FILE) {
                let _ = full.parent().map(std::fs::create_dir_all);
                let _ = write_atomic(&full, p);
            }
        }
    }
    let refname = match repo.refname(crate::branch::Kind::Draft, id) {
        Ok(r) => r,
        Err(e) => return Outcome::refuse(&rels[0], e),
    };
    for (rel, text) in &kept_here {
        let full = match resolve_in_root(root, rel) {
            Ok(f) => f,
            Err(e) => return Outcome::refuse(rel, e),
        };
        let wrote = match text {
            Some(t) => write_atomic(&full, t),
            None => std::fs::remove_file(&full).map_err(|e| e.to_string()),
        };
        if let Err(e) = wrote {
            return Outcome::refuse(rel, format!("could not write {}: {}", rel, e));
        }
    }
    if !kept_here.is_empty() {
        // event: no activity line here; files under private/ were written to the folder, not to the draft (#74)
        crate::events::emit(root, crate::events::saved(note.grader().1, &kept_here, note.summary, None, &[&after_ont]));
    }
    // every file the person edited is under private/: no draft commit at all, not even for the
    // grade file riding along, since its message would name the file and Push sends messages (the
    // re-check's new problem 3); the shared grade file waits for the next shared edit
    if commit_files.is_empty() || (!kept_here.is_empty() && kept_here.len() == rels.len()) {
        out.written = true;
        out.draft = draft.map(|_| crate::branch::Repo::short(&refname));
        out.state = Some(Kept(Box::new((after_ont, after))));
        return out;
    }
    let lock = repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let parent = match draft {
        Some(d) => Ok(d.tip.clone()),
        None => repo.head(),
    };
    // a save that also wrote files under private/: its message names only the shared files (a
    // summary in words could name a private definition)
    let said = if kept_here.is_empty() {
        message(note, &fallback)
    } else {
        let shared: Vec<&String> = rels.iter().filter(|r| !crate::private::under_private(r)).collect();
        format!("Changed {} (and {} under private/, kept on this computer)", shared.iter().map(|r| r.as_str()).collect::<Vec<_>>().join(", "), count_of(kept_here.len(), "file"))
    };
    let made = parent.and_then(|p| repo.commit(&p, &[&p], &commit_files, note.via, None, &said).map(|c| (p, c)));
    let made_commit = made.as_ref().ok().map(|(_, c)| c.clone());
    let saved = made.and_then(|(_, c)| repo.set(&refname, &c, draft.map(|d| d.tip.as_str())));
    if let Err(e) = saved {
        out.ok = false;
        out.refused = Some(if is_silent(&e) { git_silent_save() } else if history::is_filtered(&e) { e } else if draft.is_some() || e.contains("reference already exists") || e.contains("but expected") { "your branch changed while this was saved (another tab?); look again and save once more".to_string() } else { format!("could not save to your branch: {}", e) });
        return out;
    }
    out.written = true;
    out.draft = Some(crate::branch::Repo::short(&refname));
    out.branch_commit = made_commit;
    out.state = Some(Kept(Box::new((after_ont, after))));
    out
}

/// Publish: the person's draft into `main` through the same gate as any save, as one merge
/// commit ("Publish 3 saves", by them); then the draft branch goes. Refused, with the files
/// named, when someone else changed one of them on `main` since the draft began: Update my draft
/// lines them up first. `before` is main's report, `loaded` main's space.
/// `saves`: how many saves it brings (0 when they can't be read: its changes are counted then); `said`: what the
/// commit says of them (`mine::said_of`), its body.
#[allow(clippy::too_many_arguments)] // one call per kind of publish; a struct would only rename them
pub fn publish_draft(root: &Path, cfg: EditConfig, repo: &crate::branch::Repo, d: &crate::branch::Draft, before: &Report, by: &str, loaded: &Ontology, saves: usize, said: &str) -> Outcome {
    if cfg.git_silent {
        return Outcome::refuse("", git_silent_save());
    }
    if let Some(sentence) = older_on_disk(root, &Overrides::new()) {
        return Outcome::refuse("", sentence);
    }
    match crate::branch::conflicts(repo, d) {
        Ok(c) if !c.is_empty() => {
            let list = c.join(" and ");
            return Outcome::refuse(&c[0], format!("{} changed on {} since your branch began, so publishing would overwrite that change. Press Update my branch to line the two up, then Publish.", list, repo.main));
        }
        Err(e) if is_silent(&e) => return Outcome::refuse("", git_silent_save()),
        Err(e) => return Outcome::refuse("", e),
        Ok(_) => {}
    }
    let files = match crate::branch::publish_files(repo, d, std::fs::read_to_string(root.join(trust::FILE)).ok()) {
        Ok(f) => f,
        Err(e) if is_silent(&e) => return Outcome::refuse("", git_silent_save()),
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    if files.is_empty() {
        // everything in it is on main already: the draft only needs to go
        let _ = crate::branch::discard(repo, d);
        return Outcome::refuse("", "nothing to publish: main already has everything in your branch, so the draft was closed");
    }
    let (n, what) = if saves > 0 { (saves, "save") } else { (d.changes.max(1), "change") };
    let summary = format!("Publish {} {}{}", n, what, if n == 1 { "" } else { "s" });
    let words = format!("{} {}{}", n, what, if n == 1 { "" } else { "s" });
    let note = Note { via: by, summary: &summary, reason: said, accepted_by: Some(by), keep_grades: true, merge: Some((&d.branch, &d.tip)), loaded: Some(loaded), ..Default::default() };
    let mut out = apply_files(root, cfg, before, &files, &note, Some(("publish", &words)));
    if out.written {
        let lock = repo_lock(&repo.top);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = repo.delete(&d.refname, &d.tip) {
            out.git_error = Some(format!("published, but the draft branch {} stays: {}", d.branch, e));
        }
    }
    out
}

/// Publish of a branch that holds an AI's saves (My branch, Part 4): one merge commit on `main`, "Publish 3
/// saves", by the person, with the branch's tip as its second parent so each save's commit stays in History;
/// what it adds is graded accepted by them, as an Accept grades a proposal (the branch's own grades are
/// not carried: they are given anew). The branch goes after.
/// `said`: what the commit says of the saves it brings (`mine::said_of`), its body.
#[allow(clippy::too_many_arguments)] // the space, the branch, who, how many and what is said of them; a struct would only rename them
pub fn publish_branch(root: &Path, cfg: EditConfig, repo: &crate::branch::Repo, d: &crate::branch::Draft, before: &Report, by: &str, loaded: &Ontology, saves: usize, said: &str) -> Outcome {
    if cfg.git_silent {
        return Outcome::refuse("", git_silent_save());
    }
    if let Some(sentence) = older_on_disk(root, &Overrides::new()) {
        return Outcome::refuse("", sentence);
    }
    match crate::branch::conflicts(repo, d) {
        Ok(c) if !c.is_empty() => return Outcome::refuse(&c[0], format!("{} changed on {} since your branch began, so publishing would overwrite that change. Press Update my branch to line the two up, then Publish.", c.join(" and "), repo.main)),
        Err(e) if is_silent(&e) => return Outcome::refuse("", git_silent_save()),
        Err(e) => return Outcome::refuse("", e),
        Ok(_) => {}
    }
    let files: Vec<(String, Option<String>)> = d.files.iter().filter(|(f, _)| !is_trust_file(f)).cloned().collect();
    if files.is_empty() {
        let _ = crate::branch::discard(repo, d);
        return Outcome::refuse("", "nothing to publish: main already has everything in your branch, so the branch was closed");
    }
    let n = saves.max(1);
    let summary = format!("Publish {} save{}", n, if n == 1 { "" } else { "s" });
    let words = format!("{} save{}", n, if n == 1 { "" } else { "s" });
    let note = Note { via: by, summary: &summary, reason: said, accepted_by: Some(by), merge: Some((&d.branch, &d.tip)), loaded: Some(loaded), ..Default::default() };
    let mut out = apply_files(root, cfg, before, &files, &note, Some(("publish", &words)));
    if out.written {
        let lock = repo_lock(&repo.top);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = repo.delete(&d.refname, &d.tip) {
            out.git_error = Some(format!("published, but the branch {} stays: {}", d.branch, e));
        }
    }
    out
}

/// The commit message: the summary (or what changed, said plainly) and the reason as its body.
/// A save's commit subject: what it changed in one sentence (an event's summary, #74).
fn subject(note: &Note, fallback: &str) -> String {
    one_line(&if note.summary.trim().is_empty() { fallback.to_string() } else { sentence(note.summary) })
}

/// A line of somebody's words that reads like one of the lines Lorefile alone writes at the end of a commit
/// (`Takes out: s-…`, `crate::mine`), written another way: nobody marks a save taken out, or folds one into
/// another, by what they say.
pub fn defang(text: &str) -> String {
    text.lines().map(|l| if crate::mine::is_marker(l) { format!("· {}", l.trim_start()) } else { l.to_string() }).collect::<Vec<_>>().join("\n")
}

/// A commit's first line on one line (0.4.36 review): a definition's name with line breaks in it never spills into
/// the body, where a save's `Title:` is read.
pub(crate) fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || crate::ontology::invisible(c)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn message(note: &Note, fallback: &str) -> String {
    let mut m = defang(&one_line(&if note.summary.trim().is_empty() { fallback.to_string() } else { sentence(note.summary) }));
    let reason = note.reason.trim();
    if !reason.is_empty() && reason != note.summary.trim() {
        m.push_str("\n\n");
        m.push_str(&defang(reason));
    }
    if !note.trailers.trim().is_empty() {
        m.push_str("\n\n");
        m.push_str(note.trailers.trim());
    }
    m
}

/// Which diagnostics to show for a change: every error, everything on the
/// changed file, and anything that was not there before the change.
/// The diagnostics a change is judged by: anything new, plus anything about
/// the file itself. A problem that was already there and lives elsewhere (an
/// empty space's "no types yet", a broken file you have not touched) is not
/// this change's fault and must not stop it; it stays visible in the footer.
pub fn relevant(before: &Report, after: &Report, rel: &str) -> Vec<Diag> {
    let existed = |d: &Diag| before.diags.iter().any(|b| crate::validate::same(b, d) && b.file == d.file);
    let mut out: Vec<Diag> = after
        .diags
        .iter()
        .filter(|d| d.file == rel || !existed(d))
        .cloned()
        .collect();
    out.sort_by_key(|d| if d.level == Level::Error { 0 } else { 1 });
    out
}

/// For a space kept in a store (#72): the version a save commits against, the one its caller read
/// the space at (an accept, under its decision lock) or else the store's now, read before the change
/// is compiled; the refusal when the store can't say. `None` for a folder.
fn store_start(root: &Path) -> Option<Result<crate::Rev, String>> {
    let b = crate::store::binding(root)?;
    Some(match crate::store::expected(root) {
        Some(rev) => Ok(rev),
        None => b.version(),
    })
}

/// A save into a space kept in a store (#72): what the folder's save writes (`trust.yaml`'s new
/// grades and `private/trust.yaml`'s first, then the files), handed to the store as one commit,
/// written only if the store is still at `expect`. The new version, or the refusal in words.
fn store_commit(root: &Path, expect: crate::Rev, files: &[(String, Option<String>)], stamp: &Stamp, note: &Note, fallback: &str) -> Result<String, String> {
    let b = crate::store::binding(root).ok_or_else(|| "the space's store is gone".to_string())?;
    let mut all: Vec<(String, Option<String>)> = Vec::new();
    if let Some((text, _, _, private)) = stamp {
        if let Some(p) = private {
            all.push((trust::PRIVATE_FILE.to_string(), Some(p.clone())));
        }
        all.push((trust::FILE.to_string(), Some(text.clone())));
    }
    for (f, t) in files {
        all.retain(|(g, _)| g != f);
        all.push((f.clone(), t.clone()));
    }
    let author = if note.via.trim().is_empty() { PAGE } else { note.via };
    let change = crate::Commit::made(all, author, note.accepted_by, subject(note, fallback), message(note, fallback), expect);
    match crate::store::commit(&b, change) {
        crate::store::Committed::Done(rev) => Ok(rev.as_str().to_string()),
        crate::store::Committed::Moved => Err(crate::store::MOVED.to_string()),
        crate::store::Committed::Failed(e) => Err(format!("the store did not confirm the change: {}. Read the space again before trying once more.", e.trim_end_matches('.'))),
    }
}

fn write_atomic(full: &Path, text: &str) -> Result<(), String> {
    // a file written again keeps its line ends (CRLF stays CRLF), whatever text came to write it
    let text = &keep_line_ends(std::fs::read_to_string(full).ok().as_deref(), text);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("creating {}: {}", parent.display(), e))?;
    }
    write_beside(full, text.as_bytes(), Perms::New).map_err(|e| e.to_string())
}

/// Who may read and run a file `write_beside` puts in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Perms {
    /// As any new file here.
    New,
    /// As the file it replaces, when there is one.
    AsItWas,
    /// This user alone (mode 0600 on Unix), and on the disk before it takes the old one's place.
    #[cfg_attr(not(feature = "serve"), allow(dead_code))] // the sign-in's files
    OwnerOnly,
    /// As any new file here, and on the disk before it takes its name.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))] // a space in one file (#99)
    OnDisk,
}

/// Write a file whole: into a new file beside it, which then takes its name. Every file Lorefile
/// replaces in a space's folder by way of a temporary one is written here. The temporary file is
/// always one made just now, under a name nobody can guess: whatever is at a name already, a link
/// included, is neither written through nor removed.
pub(crate) fn write_beside(full: &Path, bytes: &[u8], perms: Perms) -> std::io::Result<()> {
    write_by_way_of(full, bytes, perms, names_beside(full), |tmp, full| std::fs::rename(tmp, full))
}

/// `write_beside` with the temporary file in `by`, a folder on the same disk: where another Lorefile may
/// be looking through the file's own folder for what doesn't belong there (`spaces::put_out`).
pub(crate) fn write_by(by: &Path, full: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_by_way_of(full, bytes, Perms::New, names_beside(&by.join("x")).collect::<Vec<_>>().into_iter(), |tmp, full| std::fs::rename(tmp, full))
}

/// `write_beside` for a file that must not be there yet (#99): it appears under its name whole, or not
/// at all, so a program stopped part way leaves nothing that looks like it. What has the name already,
/// or took it meanwhile, stays as it is, and the error is `AlreadyExists`.
#[cfg(feature = "cli")]
pub(crate) fn write_new(full: &Path, bytes: &[u8], perms: Perms) -> std::io::Result<()> {
    write_by_way_of(full, bytes, perms, names_beside(full), |tmp, full| match std::fs::hard_link(tmp, full) {
        Ok(()) => {
            let _ = std::fs::remove_file(tmp);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => take_the_name(tmp, full),
    })
}

/// `tmp` under the name `full` on a disk without hard links (a USB stick's): the name is taken first,
/// by an empty file only made if nothing has it, and `tmp` then goes over that.
#[cfg(feature = "cli")]
fn take_the_name(tmp: &Path, full: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(full)?;
    std::fs::rename(tmp, full).inspect_err(|_| {
        let _ = std::fs::remove_file(full);
    })
}

/// Names for a temporary file beside `full` that nobody can guess.
fn names_beside(full: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    use std::hash::BuildHasher as _;
    (0..8).map(|i| full.with_file_name(format!(".lorefile-{:016x}.tmp", std::collections::hash_map::RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now(), i)))))
}

/// Write by way of the first of `names` that nothing is at; `place` gives that file its own name.
fn write_by_way_of(full: &Path, bytes: &[u8], perms: Perms, names: impl Iterator<Item = PathBuf>, place: impl Fn(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    if perms == Perms::OwnerOnly {
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    }
    for tmp in names {
        let mut f = match opts.open(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let written = f.write_all(bytes).and_then(|_| match perms {
            Perms::New => Ok(()),
            Perms::AsItWas => match std::fs::symlink_metadata(full) {
                Ok(m) if m.is_file() => f.set_permissions(m.permissions()),
                _ => Ok(()),
            },
            Perms::OwnerOnly | Perms::OnDisk => f.sync_all(),
        });
        drop(f);
        return written.and_then(|_| place(&tmp, full)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        });
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name for a temporary file"))
}

/// Check a change and, when `cfg.allow` is on and there are no errors, write
/// it and, when `cfg.commit` is on, commit it. `before` is the report of the
/// ontology as it is now, used to tell new diagnostics from old ones. `note`
/// says who asked and what the change is, for the commit; `label` overrides
/// the kind/name derived from the content.
pub fn apply(root: &Path, cfg: EditConfig, before: &Report, file: &str, change: Change, note: &Note, label: Option<(&str, &str)>) -> Outcome {
    // git did not answer, so whether this save would be committed is unknown: nothing is written
    if cfg.allow && cfg.git_silent {
        return Outcome::refuse(file, git_silent_save());
    }
    let rel = match safe_rel_path(file) {
        Ok(r) => r,
        Err(e) => return Outcome::refuse(file, e),
    };
    if let Some(sentence) = older_on_disk(root, &Overrides::new()) {
        return Outcome::refuse(&rel, sentence);
    }
    if is_trust_file(&rel) && !note.keep_grades {
        return Outcome::refuse(&rel, trust::REFUSED);
    }
    if is_people_file(&rel) && !(note.keep_grades || note.rename || note.people) {
        return Outcome::refuse(&rel, PEOPLE_REFUSED);
    }
    let full = match resolve_in_root(root, &rel).and_then(|p| crate::onename::check(root, &Overrides::new(), [rel.as_str()]).map(|_| p)) {
        Ok(p) => p,
        Err(e) => return Outcome::refuse(&rel, e),
    };
    let bound = crate::store::is_bound(root);
    let existed = if bound { crate::store::is_file(root, &rel) } else { full.is_file() };
    let (kind, name) = match &change {
        Change::Write(text) => {
            if text.trim().is_empty() {
                return Outcome::refuse(&rel, "content is empty; to remove a file use delete");
            }
            // nested past the parser's comfort: refused before anything parses it (S7)
            if let Some(sentence) = crate::plainyaml::too_deep(&rel, text) {
                return Outcome::refuse(&rel, sentence);
            }
            describe_content(&rel, text)
        }
        Change::Delete => {
            if !existed {
                return Outcome::refuse(&rel, format!("{} does not exist", rel));
            }
            let text = if bound { crate::store::read(root, &rel).unwrap_or_default() } else { std::fs::read_to_string(&full).unwrap_or_default() };
            describe_content(&rel, &text)
        }
    };
    let (kind, name) = match label {
        Some((k, n)) if !k.is_empty() && !n.is_empty() => (k.to_string(), n.to_string()),
        _ => (kind, name),
    };
    let mut out = Outcome { file: rel.clone(), kind, name, ..Default::default() };
    // a space kept in a store (#72): its version before anything is read, to commit against
    let start = match store_start(root).filter(|_| cfg.allow) {
        Some(Ok(rev)) => Some(rev),
        Some(Err(e)) => return Outcome::refuse(&rel, e),
        None => None,
    };

    let _lock = if cfg.allow {
        match TrustLock::take(root) {
            Ok(l) => Some(l),
            Err(e) => return Outcome::refuse(&rel, e),
        }
    } else {
        None
    };
    let (mut after_ont, after) = match check(root, &rel, &change) {
        Ok(x) => x,
        Err(e) => {
            out.refused = Some(format!("{:#}", e));
            return out;
        }
    };
    // a space (or a base it uses) in a newer format is never written by this one (E019)
    if let Some(sentence) = after_ont.newer_refusal() {
        out.refused = Some(sentence);
        return out;
    }
    // the space then needs a newer format than it says (format freeze spec, step 5c): this file and
    // the manifest with the number go together, through the gate a save of several files passes
    if needs_raise(&after_ont) {
        drop(_lock);
        let one = vec![(rel.clone(), match &change { Change::Write(t) => Some(t.clone()), Change::Delete => None })];
        // still this one change, named as it is: the manifest rides along
        let named = (out.kind.clone(), out.name.clone());
        return apply_files(root, cfg, before, &one, note, Some((named.0.as_str(), named.1.as_str())));
    }
    let stamp = match stamp_for(root, note, &after_ont) {
        Ok(s) => s,
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    let after = match &stamp {
        Some((_, book, said, _)) => {
            after_ont.set_trust(Some(book.clone()));
            out.stamped = said.clone();
            validate::validate(&after_ont)
        }
        None => after,
    };
    out.diagnostics = relevant(before, &after, &rel);
    out.fixes = fixed_codes(before, &after);
    // clean means: this change adds no error of its own (see `relevant`)
    out.ok = !out.diagnostics.iter().any(|d| d.level == Level::Error);
    if !out.ok || !cfg.allow {
        return out;
    }

    // a space kept in a store (#72): the file and the grades, handed to it as one commit
    if let Some(expect) = start {
        let trust_was_there = stamp.is_some() && trust_is_there(root);
        let fallback = match &change {
            Change::Delete => format!("Deleted {}", rel),
            Change::Write(_) if existed && label.is_some() => format!("Added the {} {} to {}", out.kind, out.name, rel),
            Change::Write(_) if existed => format!("Edited {}", rel),
            Change::Write(_) if label.is_some() => format!("Added the {} {}", out.kind, out.name),
            Change::Write(_) => format!("Created {}", rel),
        };
        let one = vec![(rel.clone(), match &change { Change::Write(t) => Some(t.clone()), Change::Delete => None })];
        match store_commit(root, expect, &one, &stamp, note, &fallback) {
            Ok(rev) => out.commit = Some(rev),
            Err(e) => {
                out.ok = false;
                out.refused = Some(e);
                return out;
            }
        }
        out.written = true;
        let saved_files: Vec<(String, Option<String>)> = one.into_iter().chain(stamp.is_some().then(|| (trust::FILE.to_string(), None))).collect();
        // event: no activity line here; every save tells the host (#74), its caller writes the line
        crate::events::emit(root, crate::events::saved(note.grader().1, &saved_files, &subject(note, &fallback), out.commit.clone(), &note.loaded.into_iter().chain([&after_ont]).collect::<Vec<_>>()));
        out.state = keep(after_ont, after, existed, &stamp, trust_was_there);
        return out;
    }
    let trust_was_there = stamp.is_some() && trust_is_there(root);
    // a save that will be committed asks the history first (0.4.6 lane F): nothing is written yet
    if cfg.commit {
        let mut will: Vec<PathBuf> = if matches!(change, Change::Write(_)) { vec![full.clone()] } else { vec![] };
        if stamp.is_some() {
            will.push(root.join(trust::FILE));
        }
        if let Some(e) = commit_refused(root, &will, note.merge.is_some()) {
            out.ok = false;
            out.refused = Some(e);
            return out;
        }
    }
    let trust_full = match write_stamp(root, &stamp) {
        Ok(p) => p,
        Err(e) => {
            out.ok = false;
            out.refused = Some(e);
            return out;
        }
    };
    let written = match &change {
        Change::Write(text) => write_atomic(&full, text),
        Change::Delete => std::fs::remove_file(&full).map_err(|e| e.to_string()),
    };
    if let Err(e) = written {
        out.ok = false;
        out.refused = Some(format!("could not write {}: {}", rel, e));
        return out;
    }
    out.written = true;
    let fallback = match &change {
        Change::Delete => format!("Deleted {}", rel),
        // a create that lands in an existing list file (a rule appended to constraints/x.yaml)
        Change::Write(_) if existed && label.is_some() => format!("Added the {} {} to {}", out.kind, out.name, rel),
        Change::Write(_) if existed => format!("Edited {}", rel),
        Change::Write(_) if label.is_some() => format!("Added the {} {}", out.kind, out.name),
        Change::Write(_) => format!("Created {}", rel),
    };
    let saved_files: Vec<(String, Option<String>)> = std::iter::once((rel.clone(), match &change { Change::Write(t) => Some(t.clone()), Change::Delete => None })).chain(trust_full.is_some().then(|| (trust::FILE.to_string(), None))).collect();

    if cfg.commit {
        let mut paths = vec![full.clone()];
        paths.extend(trust_full);
        match commit_many(root, &paths, &message(note, &fallback), note) {
            Ok(h) => out.commit = h,
            Err(e) => out.git_error = Some(e),
        }
    }
    // event: no activity line here; every save tells the host (#74), its caller writes the line
    crate::events::emit(root, crate::events::saved(note.grader().1, &saved_files, &subject(note, &fallback), out.commit.clone(), &note.loaded.into_iter().chain([&after_ont]).collect::<Vec<_>>()));
    out.state = keep(after_ont, after, existed, &stamp, trust_was_there);
    out
}

// ---------------------------------------------------------------------------
// Grades
// ---------------------------------------------------------------------------

/// `trust.yaml` at the root of the space, however it is spelled: `Trust.yaml`
/// is the same file on a disk that ignores case, and `trust.yml` is refused so
/// nobody can put a second grades file beside the real one.
pub fn is_trust_file(rel: &str) -> bool {
    let r = rel.to_ascii_lowercase();
    r == trust::FILE || r == "trust.yml" || r == trust::PRIVATE_FILE
}

/// `people.yaml` at the root, however it is spelled: Lorefile's own file, written from the People
/// screen only. Agents can't edit it, and neither can a raw file edit.
pub fn is_people_file(rel: &str) -> bool {
    let r = rel.to_ascii_lowercase();
    r == crate::people::FILE || r == "people.yml"
}

pub const PEOPLE_REFUSED: &str = "people.yaml is written by Lorefile from the People screen (rename, team, left, not the same person); it can't be edited directly";

/// A lock file under `.lorefile/`: `trust.lock` around the read-modify-write of
/// `trust.yaml`, `decide.lock` around a person's decision on a proposal (Accept,
/// Not now, Look again, Take it back, and the replace rule). `mcp` on stdio and
/// `serve` are separate processes that may work on the same space at once. A
/// lock older than 30 seconds is stale.
/// For a space kept in a store (#72), the store's own lock: held for its drop.
pub struct SpaceLock(PathBuf, #[allow(dead_code)] Option<crate::LockGuard>);

/// The lock around a decision on a proposal; it is held outside the save gate's own lock.
pub const DECIDE_LOCK: &str = "decide.lock";

struct TrustLock;

impl TrustLock {
    fn take(root: &Path) -> Result<SpaceLock, String> {
        SpaceLock::take(root, "trust.lock")
    }
}

impl SpaceLock {
    pub fn take(root: &Path, name: &str) -> Result<SpaceLock, String> {
        // a space kept in a store (#72): the store's own lock of that name (`decide`, `trust`)
        if let Some(held) = crate::store::lock(root, name.trim_end_matches(".lock")) {
            return held.map(|g| SpaceLock(PathBuf::new(), Some(g)));
        }
        let dir = crate::spaces::lorefile_dir(root).map_err(|e| e.to_string())?;
        let path = dir.join(name);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let _ = std::io::Write::write_all(&mut f, std::process::id().to_string().as_bytes());
                    return Ok(SpaceLock(path, None));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|age| age.as_secs() > 30).unwrap_or(false);
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if std::time::Instant::now() > deadline {
                        return Err("another save into this space is still running; try again in a moment".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                // a folder we cannot write into: the write itself will say so
                Err(_) if !dir.is_dir() => return Ok(SpaceLock(PathBuf::new(), None)),
                Err(e) => return Err(format!("could not take the save lock {}: {}", path.display(), e)),
            }
        }
    }
}

impl SpaceLock {
    /// `take`, once: `None` when somebody holds the lock now (this thread too), a store's space, or a folder the lock
    /// can't be made in. For work that can wait for another time (`proposals::settled::tidy`, 0.4.24).
    pub(crate) fn try_take(root: &Path, name: &str) -> Option<SpaceLock> {
        if crate::store::is_bound(root) {
            return None;
        }
        let path = crate::spaces::lorefile_dir(root).ok()?.join(name);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).ok()?;
        let _ = std::io::Write::write_all(&mut f, std::process::id().to_string().as_bytes());
        Some(SpaceLock(path, None))
    }
}

/// How often a lock held through a long step says it is still held: well within the 30 seconds after
/// which one counts as left behind.
const FRESH_EVERY: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 50 } else { 5000 });

/// Says these locks are still held until it is dropped, so a step that takes longer than 30 seconds (a
/// sync's network calls, a large space) isn't taken for one that died.
pub(crate) struct Fresh(#[allow(dead_code)] std::sync::mpsc::Sender<()>); // dropped: the thread ends

impl Fresh {
    pub(crate) fn keep(locks: &[SpaceLock]) -> Fresh {
        let paths: Vec<PathBuf> = locks.iter().map(|l| l.0.clone()).collect();
        let (held, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while ended.recv_timeout(FRESH_EVERY) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                for p in &paths {
                    let _ = std::fs::File::options().write(true).open(p).and_then(|f| f.set_modified(std::time::SystemTime::now()));
                }
            }
        });
        Fresh(held)
    }
}

impl Drop for SpaceLock {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// The file a save holds in `.lorefile/` while it writes a space's files: a reader in another
/// process (an agent's `lorefile mcp`) waits for it to go, so it reads every file from before the
/// save or every file from after it, never half of each (readiness WP 10).
const WRITING: &str = "writing";

pub(crate) struct Writing(PathBuf);

impl Writing {
    pub(crate) fn start(root: &Path) -> Writing {
        let marked = crate::spaces::own_path(root, WRITING).and_then(|p| std::fs::write(&p, std::process::id().to_string()).map(|_| p));
        Writing(marked.unwrap_or_default())
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// A save is writing this space's files right now (one that stopped half way, over 30 seconds
/// ago, counts as done).
pub fn being_written(root: &Path) -> bool {
    std::fs::symlink_metadata(root.join(".lorefile").join(WRITING)).ok().filter(|m| m.is_file()).ok_or(()).and_then(|m| m.modified().map_err(|_| ())).ok().and_then(|t| t.elapsed().ok()).map(|age| age.as_secs() < 30).unwrap_or(false)
}

/// Wait, up to 10 seconds, until no save is writing this space's files.
pub fn wait_for_writes(root: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while being_written(root) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The new `trust.yaml` a save makes, if any: the grades of everything the
/// change touched, stamped for whoever saved (see `trust::restamp`), laid over
/// the file as it is on disk now, so only this save's entries change.
/// The fourth part is `private/trust.yaml`'s new text, when the save grades a private definition
/// (format 5 spec, B2): those grades never go into `trust.yaml`.
type Stamp = Option<(String, TrustBook, Vec<String>, Option<String>)>;

fn stamp_for(root: &Path, note: &Note, after: &Ontology) -> Result<Stamp, String> {
    stamp_over(root, note, after, || crate::store::read(root, trust::FILE).unwrap_or_default())
}

/// `stamp_for` with `trust.yaml` as `trust_text` gives it: the file on disk, or a draft's.
fn stamp_over(root: &Path, note: &Note, after: &Ontology, trust_text: impl FnOnce() -> String) -> Result<Stamp, String> {
    if note.keep_grades {
        return Ok(None);
    }
    let read;
    let before = match note.loaded {
        Some(o) => o,
        None => {
            read = Ontology::from_raw(loader::load(root).map_err(|e| format!("{:#}", e))?);
            &read
        }
    };
    let (who, by) = note.grader();
    let mut entries = if note.rename { trust::restamp_keep(before, after) } else { trust::restamp(before, after, who, by) };
    // every approver's name, beside the person whose Accept wrote it (0.4.4 review, S5)
    if let Some(w) = note.approved {
        for e in entries.iter_mut() {
            if let trust::Entry::Set(_, _, r) = e {
                if r.grade == Grade::Accepted {
                    r.note = Some(w.to_string());
                }
            }
        }
    }
    if entries.is_empty() {
        return Ok(None);
    }
    let text = trust_text();
    let mut book = trust::parse(&text).map_err(|e| format!("{}; fix or remove it by hand, then save again", e))?;
    trust::merge_private(root, &mut book).map_err(|e| format!("{}; fix or remove it by hand, then save again", e))?;
    if !trust::apply(&mut book, &entries) {
        return Ok(None);
    }
    let said: Vec<String> = entries
        .iter()
        .map(|e| match e {
            trust::Entry::Set(k, n, r) => format!("{}: {}", k.name_words(n), r.grade.word()),
            trust::Entry::Remove(k, n) => format!("{}: grade removed", k.name_words(n)),
        })
        .collect();
    // the grades of private definitions go to private/trust.yaml, the rest to trust.yaml
    let (shared, private) = trust::split_private(after, &book);
    let private_was = crate::store::read(root, trust::PRIVATE_FILE).ok();
    let private_text = (!trust::is_empty(&private) || private_was.is_some()).then(|| trust::render(&private)).filter(|t| private_was.as_deref() != Some(t.as_str()));
    Ok(Some((trust::render(&shared), book, said, private_text)))
}

/// Write the stamped `trust.yaml`; its path, for the commit.
fn write_stamp(root: &Path, stamp: &Stamp) -> Result<Option<PathBuf>, String> {
    let Some((text, _, _, private)) = stamp else { return Ok(None) };
    if let Some(p) = private {
        let full = resolve_in_root(root, trust::PRIVATE_FILE)?;
        if let Some(dir) = full.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("could not write {}: {}", trust::PRIVATE_FILE, e))?;
        }
        write_atomic(&full, p).map_err(|e| format!("could not write {}: {}", trust::PRIVATE_FILE, e))?;
    }
    let full = resolve_in_root(root, trust::FILE)?;
    write_atomic(&full, text).map_err(|e| format!("could not write {}: {}", trust::FILE, e))?;
    Ok(Some(full))
}

/// Why an agent's change to these files waits for a person, whatever the server's edit mode, each
/// reason as a sentence; none: the mode decides. Decided by what the files change, so `propose_patch`'s
/// ops, `propose_change` with the whole file and every other route are held alike:
/// * it changes or removes what a person accepted or checked (decision 5, `trust::would_overwrite_graded`);
/// * it changes which guardrails an action skips (B2, `skips_changed`);
/// * it changes what only a person may (`person_only`), here or in a space built on this one.
///
/// `before` is the space as the caller has it loaded, read from the files just before. A person's own
/// page edits do not come through here.
pub fn held_for_a_person(root: &Path, before: &Ontology, files: &[(String, String)]) -> Vec<String> {
    let ov: Overrides = files.iter().filter_map(|(f, t)| safe_rel_path(f).ok().map(|r| (r, Some(t.clone())))).collect();
    // it does not compile, so it is refused anyway; never written as it stands
    let Ok(after) = compile_many(root, &ov) else { return vec!["it may change what only a person may".into()] };
    let mut out = if before.graded.has_file { trust::would_overwrite_graded(before, &after) } else { vec![] };
    out.extend(skips_changed(before, &after));
    out.extend(person_only(before, &after));
    // an open question leaves To settle only when a person sees it go (0.4.18 review): a `supersedes` an agent
    // writes, by id or by day, waits for a person even with edits on
    let key = |r: &crate::decisions::Row| format!("{}|{}|{}|{:?}|{}|{}|{}", r.on, r.open, r.name, r.id, r.by, r.at, r.statement);
    let still: std::collections::HashSet<String> = crate::decisions::to_settle(&after).iter().map(key).collect();
    if crate::decisions::to_settle(before).iter().any(|q| !still.contains(&key(q))) {
        out.push("it answers an open question, which then leaves To settle (a person sees that go)".into());
    }
    // a space built on this one may keep the guardrail for an action that is written here. Neither that
    // space nor the guardrail is named: this caller may have no access to it. Whatever the change is: a
    // word can give the name a guardrail is on another meaning
    if !out.is_empty() {
        return out;
    }
    let weaker_there = |dir: PathBuf| -> bool {
        let Ok(was) = compile_many(&dir, &Overrides::new()) else { return false };
        was.constraints.values().any(blocks) && crate::compose::as_if(root, &ov, || compile_many(&dir, &Overrides::new())).map_or(true, |now| !let_through(&was, &now, &str::to_string).is_empty())
    };
    if crate::compose::built_on(&before.named).into_iter().any(weaker_there) {
        out.push("it may make a blocking guardrail stop less in a space beside this one that is built on it (only a person does that)".into());
    }
    out
}

/// What in a change only a person may do (0.3.6 review, M2; format 5, amendment M3): who approves an
/// existing action (any change to its `approvals:`), who may call an action or a function
/// (`may_be_called_by`), the previews a space turns on, the version a person said they have seen
/// (`checked_with:`), a website source's address, account, pages or notes (what agents are told about a
/// site), and what a blocking guardrail stops (`let_through`). Empty when none.
pub fn person_only(before: &Ontology, after: &Ontology) -> Vec<String> {
    let mut out = Vec::new();
    // a source taken out with a decided entry on it (`remove_source`, 0.4.31 reviews): a decision is the record of a
    // choice, so only a person drops it
    let decided = |d: &crate::schema::Decision| d.status.as_deref().is_none_or(|s| !matches!(s.trim(), "open" | "conflict"));
    if before.sources.iter().any(|(c, s)| !after.sources.contains_key(c) && before.layer_of(&s.file).is_none() && s.decided.iter().any(decided)) {
        out.push("it takes out a source that keeps a decision (only a person drops a decision)".into());
    }
    // turning a preview on means older copies stop reading the space: a person's decision (3a)
    if before.previews_on != after.previews_on {
        out.push("it changes which previews the space turns on (only a person turns one on or off)".into());
    }
    // a review date says a person looked at it again (preview `review-by@1`, #77): only a person sets one
    let dates = |o: &Ontology| -> Vec<(String, String, String)> { crate::review_dates::all(o).into_iter().map(|d| (d.kind.to_string(), d.name, d.date)).collect() };
    if dates(before) != dates(after) {
        out.push("it changes a review date (only a person says a definition was looked at again)".into());
    }
    // the space's policy says which changes need more than one click (preview `origin-policy@1`,
    // #76): an agent that could take an entry out could then make the change it guarded, so any
    // change to `policy:` (an entry added, changed, removed or reordered) is a person's
    if before.manifest.policy != after.manifest.policy {
        out.push("it changes the space's policy (only a person changes which changes need more than one click)".into());
    }
    // a template (experimental): 10 to 20 definitions at once, which every AI then reads; every way of
    // adding one writes `extra.started_from`, so a change to it waits for a person on every route
    if before.manifest.extra.get("started_from") != after.manifest.extra.get("started_from") {
        out.push("it starts the space from a template (a person sees what a template adds before AIs read it)".into());
    }
    // `checked_with:` silences W156: an agent must not say a person has seen a change (format 5, M3)
    if before.manifest.checked_with != after.manifest.checked_with {
        out.push("it changes `checked_with:` in the manifest (only a person says which announced check changes they have seen)".into());
    }
    for (name, was) in &before.actions {
        let approver = was.requires_approval_from.trim();
        let names_one = was.approvals.iter().any(|e| !e.names().is_empty());
        match after.actions.get(name) {
            // any change to the list: an entry added, removed, reordered, or its `when` or `by` changed (format 5, M3)
            Some(now) if now.approvals != was.approvals => out.push(if now.approvals.iter().all(|e| e.names().is_empty()) && names_one { format!("it removes who approves `{}` (only a person changes an approval)", name) } else { format!("it changes who approves `{}` (only a person changes an approval)", name) }),
            Some(_) => {}
            // an action that needs approval and is gone: a rename, then the old name added back with no
            // approver, would otherwise remove an approval in two saves (0.3.6 re-check, P1)
            None if names_one => out.push(format!("it removes the action `{}`, which needs approval from {} (only a person removes or renames it)", name, approver)),
            None => {}
        }
        // who may ask for it (format 5, M3): any change, or the action gone with its list
        match after.actions.get(name) {
            Some(now) if now.may_be_called_by != was.may_be_called_by => out.push(format!("it changes who may call `{}` (only a person changes `may_be_called_by`)", name)),
            None if !was.may_be_called_by.is_empty() => out.push(format!("it removes the action `{}`, which limits who may call it (only a person removes or renames it)", name)),
            _ => {}
        }
    }
    for (name, was) in &before.functions {
        match after.functions.get(name) {
            Some(now) if now.may_be_called_by != was.may_be_called_by => out.push(format!("it changes who may call the function `{}` (only a person changes `may_be_called_by`)", name)),
            None if !was.may_be_called_by.is_empty() => out.push(format!("it removes the function `{}`, which limits who may call it (only a person removes or renames it)", name)),
            _ => {}
        }
    }
    // everything a website source says reaches agents, its other settings too (`where_is`'s `config`):
    // any change to one, or to its kind, waits for a person (0.3.6 re-check, P1)
    let said = |s: &crate::schema::SourceDef| -> Json {
        let mut j = serde_json::to_value(s).unwrap_or(Json::Null);
        if let Some(o) = j.as_object_mut() {
            o.remove("file");
        }
        j
    };
    let names: std::collections::BTreeSet<&String> = before.sources.keys().chain(after.sources.keys()).collect();
    for conn in names {
        let (was, now) = (before.sources.get(conn), after.sources.get(conn));
        let website = was.is_some_and(crate::site::is_website) || now.is_some_and(crate::site::is_website);
        // a place for files (0.4.17): where agents are told to save the user's files, so adding one,
        // changing it or making a source one waits for a person, as a website's settings do
        let place = was.is_some_and(crate::references::is_store) || now.is_some_and(crate::references::is_store);
        if place && !website && was.map(said) != now.map(said) {
            out.push(match (was, now) {
                (None, _) => format!("it adds `{}` as a place for files (a person decides where agents save the user's files)", conn),
                (_, None) => format!("it removes `{}`, a place for files (a person decides where agents save the user's files)", conn),
                _ => format!("it changes `{}`, a place for files (a person decides where agents save the user's files)", conn),
            });
            continue;
        }
        if !website || was.map(said) == now.map(said) {
            continue;
        }
        out.push(match (was, now) {
            (None, _) => format!("it adds the website source `{}` (a person reads what agents are told about a site first)", conn),
            (_, None) => format!("it removes the website source `{}` (a person decides what agents are told about a site)", conn),
            _ => format!("it changes the website source `{}` (a person reads what agents are told about a site first)", conn),
        });
    }
    // turning private off: a definition losing `private: true`, a file moving out of private/, a
    // `uses:` line losing `private: true` (format 5 spec, B7 and M3)
    for i in crate::private::made_public(before, after) {
        out.push(format!("it shows {} to agents and exports again (only a person turns private off)", i.words()));
    }
    // removing a private definition (or renaming it away): else the next save could add it back
    // without the key, and private would go off in two clean saves (0.4.0 review, S4)
    for i in crate::private::removed_private(before, after) {
        out.push(format!("it removes the private {} (only a person removes or renames a private definition)", i.words()));
    }
    out.extend(let_through(before, after, &str::to_string).into_iter().map(|l| l.words));
    out
}

/// One thing a blocking guardrail may stop no longer: the sentence for whoever sent the change, and what
/// the review's box makes of it.
pub(crate) struct Loosened {
    pub words: String,
    pub what: Loose,
}

pub(crate) enum Loose {
    /// Which rows are of a kind changes, and this guardrail is on them.
    Rows(String, String),
    /// What this guardrail is on is another entity now.
    On(String),
    /// The day `today()` gives.
    Day,
    /// Removed, softer, another condition, run on less, waived: the review has words of its own.
    Said,
}

fn blocks(c: &crate::schema::Constraint) -> bool {
    c.severity == Severity::Block
}

/// What a blocking guardrail stopped and may stop no longer, each as a sentence (the 0.3.0 review's open
/// question, decided 2026-12-10): one removed, made softer, or changed in what it checks, on which rows
/// or by which day; an action that runs one on less than before, or is gone; a row let past one
/// (`waivers:`). Whether another condition is weaker can't be told from its text, so any other condition
/// counts. A new guardrail, one made `block`, a name, a reason or an owner are not held. What is private
/// is not named: the caller may not be shown it. `now_called`: an entity's new name, where a rename is
/// known (the review); the gate knows none, and holds every one.
pub(crate) fn let_through(before: &Ontology, after: &Ontology, now_called: &dyn Fn(&str) -> String) -> Vec<Loosened> {
    use crate::private::Kind as P;
    let held = |words: String| Loosened { words, what: Loose::Said };
    use crate::schema::{Constraint, Waiver};
    if !before.constraints.values().any(blocks) {
        return vec![];
    }
    let hidden = crate::private::PrivateSet::of(before);
    let named = |kind: P, name: &str, shown: String, private: &str| if hidden.is_private(kind, name) { private.to_string() } else { shown };
    let one = |c: &Constraint| named(P::Guardrail, &c.id, format!("the blocking guardrail {}", c.id), "a private blocking guardrail");
    let ids = |list: &[&Constraint]| -> String { list.iter().map(|c| named(P::Guardrail, &c.id, c.id.clone(), "a private guardrail")).collect::<Vec<_>>().join(", ") };
    let action = |name: &str| named(P::Action, name, format!("`{}`", name), "a private action");
    let mut out = Vec::new();
    let mut said: std::collections::HashSet<&str> = Default::default();
    for was in before.constraints.values().filter(|c| blocks(c)) {
        let same = |a: &str, b: &str| a.trim() == b.trim();
        // which rows are of the kind it is on
        let kind = |o: &Ontology, on: &str| o.type_(on).map(|t| t.name.clone());
        let rows = |o: &Ontology, on: &str| o.type_(on).map(|t| (t.where_all.clone(), t.rows_of.clone()));
        out.push(match after.constraint(&was.id) {
            Some(now) if now.id == was.id => {
                let on = now_called(&was.applies_to);
                let was_kind = kind(before, &was.applies_to);
                if !blocks(now) {
                    held(format!("it turns {} to {} (only a person makes one softer)", one(was), now.severity))
                } else if !same(&now.rule, &was.rule) || !same(&now.applies_to, &on) || !same(now.sql.as_deref().unwrap_or(""), was.sql.as_deref().unwrap_or("")) {
                    held(format!("it changes what {} checks (only a person does)", one(was)))
                } else if was_kind.as_deref().map(now_called) != kind(after, &on) {
                    Loosened { words: format!("it changes what {} is on (only a person does)", one(was)), what: Loose::On(was.id.clone()) }
                } else if rows(before, &was.applies_to).map(|(w, of)| (w, of.as_deref().map(now_called))) != rows(after, &on) {
                    let kind = was_kind.unwrap_or_default();
                    Loosened { words: format!("it changes which rows are {}, which {} is on (only a person does)", named(P::Entity, &kind, format!("of the kind {}", kind), "of a private kind"), one(was)), what: Loose::Rows(now_called(&kind), was.id.clone()) }
                } else {
                    continue;
                }
            }
            _ => held(format!("it removes {} (only a person removes or renames one)", one(was))),
        });
        said.insert(&was.id);
    }
    // the day `today()` gives
    if before.manifest.time_zone != after.manifest.time_zone {
        out.push(Loosened { words: "it changes the space's time zone, which decides what day a blocking guardrail reads (only a person does)".into(), what: Loose::Day });
    }
    let waived = |list: &[Waiver], old: &[Waiver], on: &str| -> Vec<Loosened> {
        list.iter().filter(|w| !old.contains(w)).filter_map(|w| before.constraint(w.rule.trim()).filter(|c| blocks(c)).map(|c| held(format!("it lets {} `{}` past {} (only a person waives one)", on, w.row.trim(), one(c))))).collect()
    };
    for (name, a) in &before.actions {
        let runs: Vec<_> = before.check_plan(a).runs.into_iter().filter(|p| blocks(p.rule) && !said.contains(p.rule.id.as_str())).collect();
        let Some(now) = after.actions.get(name) else {
            // else the next save could add it back without what guarded it. One that needs approval is said above
            if !runs.is_empty() && a.approvals.iter().all(|e| e.names().is_empty()) && a.may_be_called_by.is_empty() {
                out.push(held(format!("it removes the action {}, which {} can block (only a person removes or renames it)", action(name), ids(&runs.iter().map(|p| p.rule).collect::<Vec<_>>()))));
            }
            continue;
        };
        let plan = after.check_plan(now);
        let skips = |a: &crate::schema::ActionDef, id: &str| a.skips.iter().any(|s| s.id.trim().eq_ignore_ascii_case(id));
        let less: Vec<&Constraint> = runs
            .iter()
            .filter(|p| plan.planned(&p.rule.id).is_none_or(|n| p.runs_less_as(n, |i| now.input(i).is_some())))
            .map(|p| p.rule)
            // a new skip is said by `skips_changed`
            .filter(|c| skips(a, &c.id) || !skips(now, &c.id))
            .collect();
        if !less.is_empty() {
            out.push(held(format!("it checks {} against {} less than before (only a person changes what a blocking guardrail stops)", action(name), ids(&less))));
        }
    }
    for (name, a) in &after.actions {
        out.extend(waived(&a.waivers, before.actions.get(name).map(|a| a.waivers.as_slice()).unwrap_or_default(), &format!("{} take", action(name))));
    }
    for (name, t) in &after.types {
        out.extend(waived(&t.waivers, before.types.get(name).map(|t| t.waivers.as_slice()).unwrap_or_default(), &named(P::Entity, name, name.clone(), "the row")));
    }
    out
}

/// The actions whose `skips:` a change would change, each as a sentence: a skip added, its reason
/// changed, or one taken away. A skip switches a guardrail off for an action, and an agent never does
/// that by itself (B2).
pub fn skips_changed(before: &Ontology, after: &Ontology) -> Vec<String> {
    use std::collections::BTreeSet;
    let of = |a: Option<&crate::schema::ActionDef>| -> BTreeSet<(String, String)> { a.map(|a| a.skips.iter().map(|k| (k.id.trim().to_ascii_uppercase(), k.reason.trim().to_string())).collect()).unwrap_or_default() };
    let mut out = Vec::new();
    for (name, a) in &after.actions {
        let (was, now) = (of(before.actions.get(name)), of(Some(a)));
        if was == now {
            continue;
        }
        let added: Vec<&str> = now.iter().filter(|x| !was.iter().any(|w| w.0 == x.0)).map(|x| x.0.as_str()).collect();
        let removed: Vec<&str> = was.iter().filter(|x| !now.iter().any(|n| n.0 == x.0)).map(|x| x.0.as_str()).collect();
        let what = match (added.is_empty(), removed.is_empty()) {
            (false, true) => format!("it makes `{}` skip {}", name, added.join(", ")),
            (true, false) => format!("it makes `{}` run {} again", name, removed.join(", ")),
            (true, true) => format!("it changes why `{}` skips a guardrail", name),
            (false, false) => format!("it changes which guardrails `{}` skips", name),
        };
        out.push(format!("{} (only a person switches a guardrail off or on for an action)", what));
    }
    out
}

/// What a person does to a grade from the page or the CLI.
#[derive(Debug, Clone)]
pub enum GradeOp {
    /// "Looks right": a proposed or changed thing becomes accepted.
    Accept { kind: TKind, name: String },
    /// "Mark as checked": a person ran it against `against` and compared it as `note` says.
    Check { kind: TKind, name: String, against: String, note: String },
    /// "Vouch for all": every ungraded (or changed) thing becomes accepted.
    VouchAll,
    /// "Accept this area": a named person read one area (or sub-area) and stands behind it: what
    /// is proposed or ungraded there becomes accepted, in one write (`trust::area_plan`).
    AcceptArea { area: String },
    /// "Put your name on it": grades saved with no name (`person via …`) get the name; the
    /// grade, date, fingerprint, source and note stay. A named, changed or missing record is
    /// refused: a name only fills in a missing one, on the version a person saw.
    Sign { items: Vec<(TKind, String)> },
    /// "Different on purpose": a pair W115–W117 named (`metric:x`, `entity:X`, `term:w=X`),
    /// with why, so the warning stays quiet until either side changes in meaning.
    Distinct { a: String, b: String, why: String },
}

/// Why a grade can't take a name, or `None` when it can: it was saved with no name.
pub fn sign_refusal(ont: &Ontology, kind: TKind, name: &str) -> Option<String> {
    let st = ont.grade_of(kind, name);
    let Some(r) = &st.record else { return Some(format!("{} has no grade to put a name on", kind.name_words(name))) };
    if st.changed {
        return Some(format!("{} changed since it was {}; look again instead", kind.name_words(name), r.grade.word()));
    }
    match trust::who_said(&r.by).as_str() {
        "a person" => None,
        "an agent" => Some(format!("{} was graded by an agent, not a person; only a person's record can take a name", kind.name_words(name))),
        who => Some(format!("{} is already recorded as {}'s; it can't be renamed", kind.name_words(name), who)),
    }
}

/// The name of a thing as the space spells it ("order" finds the binding of `Order`). With no
/// kind, the four first kinds are looked in first, so a name that found a metric, a binding, a
/// word or a guardrail before format 5 finds the same one now; only when none of them has it are
/// entities, links (`From.name`), actions, functions and sources looked in.
pub fn find_graded(ont: &Ontology, kind: Option<TKind>, name: &str) -> Result<(TKind, String), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("say which definition: a metric, an entity (for its data binding, or kind entity for the entity), a glossary word, a guardrail id, a link (From.name), an action, a function or a source".into());
    }
    let find = |kinds: &[TKind]| -> Vec<(TKind, String)> {
        let all: Vec<(TKind, String)> = kinds.iter().flat_map(|k| trust::things(ont, *k).into_keys().map(move |n| (*k, n))).collect();
        let exact: Vec<(TKind, String)> = all.iter().filter(|(_, n)| n == name).cloned().collect();
        if exact.is_empty() {
            all.into_iter().filter(|(_, n)| n.eq_ignore_ascii_case(name)).collect()
        } else {
            exact
        }
    };
    let mut found = match kind {
        Some(k) => find(&[k]),
        None => {
            let first = find(&TKind::FIRST);
            if first.is_empty() {
                find(&TKind::ALL.into_iter().filter(|k| !k.is_first()).collect::<Vec<_>>())
            } else {
                first
            }
        }
    };
    match found.len() {
        0 => {
            let why = match kind {
                Some(k) if k != TKind::Binding => format!("there is no {} named `{}`", k.word(), name),
                _ if ont.type_(name).is_some() => format!("`{}` is an entity with no data binding; grade the entity itself with kind entity", name),
                Some(k) => format!("there is no {} named `{}`", k.word(), name),
                None => format!("nothing gradable is named `{}`: grades go on metrics, data bindings (by entity name), glossary words, guardrails, entities, links (From.name), actions, functions and sources", name),
            };
            Err(why)
        }
        1 => Ok(found.remove(0)),
        _ => Err(format!("`{}` names {}; say which with kind", name, found.iter().map(|(k, n)| format!("the {}", k.name_words(n))).collect::<Vec<_>>().join(" and "))),
    }
}

/// Accept this area wants a name: what it records is that this person read the area.
pub const AREA_NEEDS_NAME: &str = "Say who you are first: type your name; accepting an area records that you read it";

/// Set a grade by a person's click (or `lorefile trust`): Looks right, Mark
/// as checked, Vouch for all, Accept this area. `trust.yaml` only, through the same gate and
/// lock as any save, committed as one change in words.
pub fn grade(root: &Path, cfg: EditConfig, before: &Report, op: &GradeOp, by: &str) -> Outcome {
    let label = |k: TKind, n: &str| (k.word().to_string(), n.to_string());
    let mut out = Outcome { file: trust::FILE.into(), files: vec![trust::FILE.into()], ..Default::default() };
    if !cfg.allow {
        out.refused = Some("edit mode is off; start the server with --allow-edit".into());
        return out;
    }
    if cfg.git_silent {
        return Outcome::refuse(trust::FILE, git_silent_save());
    }
    if let Some(sentence) = older_on_disk(root, &Overrides::new()) {
        return Outcome::refuse(trust::FILE, sentence);
    }
    // a space kept in a store (#72): its version before anything is read, to commit against
    let start = match store_start(root) {
        Some(Ok(rev)) => Some(rev),
        Some(Err(e)) => return Outcome::refuse(trust::FILE, e),
        None => None,
    };
    let _lock = match TrustLock::take(root) {
        Ok(l) => l,
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    let ont = match loader::load(root) {
        Ok(r) => Ontology::from_raw(r),
        Err(e) => return Outcome::refuse(trust::FILE, format!("{:#}", e)),
    };
    let text = crate::store::read(root, trust::FILE).unwrap_or_default();
    let mut book = match trust::parse(&text) {
        Ok(b) => b,
        Err(e) => return Outcome::refuse(trust::FILE, format!("{}; fix or remove it by hand first", e)),
    };
    // the grades of private definitions, kept in private/trust.yaml (format 5 spec, B2)
    if let Err(e) = trust::merge_private(root, &mut book) {
        return Outcome::refuse(trust::PRIVATE_FILE, format!("{}; fix or remove it by hand first", e));
    }
    let at = trust::today();
    let by = if by.trim().is_empty() { PAGE } else { by.trim() };
    // every kind's things, compiled once: an area's accept stamps hundreds of them
    let all: std::collections::HashMap<TKind, indexmap::IndexMap<String, Json>> = match op {
        GradeOp::AcceptArea { .. } | GradeOp::VouchAll => TKind::ALL.iter().map(|k| (*k, trust::things(&ont, *k))).collect(),
        _ => Default::default(),
    };
    let record = |k: TKind, n: &str, grade: Grade, against: Option<String>, note: Option<String>| -> Option<TrustRecord> {
        let v = match all.get(&k) {
            Some(m) => m.get(n).cloned()?,
            None => trust::things(&ont, k).get(n).cloned()?,
        };
        Some(TrustRecord { grade, by: by.to_string(), at: at.clone(), of: trust::fingerprint(&v), against, note, accepted_by: None, accepted_at: None })
    };
    // the commit's body, when the op has more to say than its first line
    let mut area_body = String::new();
    let summary = match op {
        GradeOp::Accept { kind, name } => {
            let st = ont.grade_of(*kind, name);
            match st.grade {
                Some(Grade::Checked) => return Outcome::refuse(trust::FILE, format!("{} is already checked", kind.name_words(name))),
                Some(Grade::Accepted) => return Outcome::refuse(trust::FILE, format!("{} is already accepted", kind.name_words(name))),
                _ => {}
            }
            let Some(r) = record(*kind, name, Grade::Accepted, None, None) else { return Outcome::refuse(trust::FILE, format!("there is no {}", kind.name_words(name))) };
            trust::entries_mut(&mut book, *kind).insert(name.clone(), r);
            (out.kind, out.name) = label(*kind, name);
            format!("Accepted {}", kind.name_words(name))
        }
        GradeOp::Check { kind, name, against, note } => {
            if !kind.can_be_checked() {
                return Outcome::refuse(trust::FILE, "a word has no rows to check against; accept it instead");
            }
            let note = trust::clean_note(note);
            let (against, note) = (against.trim(), note.as_str());
            if against.is_empty() || note.is_empty() {
                return Outcome::refuse(trust::FILE, "say which source's rows you used and what you compared them with; both are needed to mark something as checked");
            }
            if !ont.sources.contains_key(against) {
                return Outcome::refuse(trust::FILE, format!("`{}` is not a source under sources/", against));
            }
            let st = ont.grade_of(*kind, name);
            if (st.grade.is_none() || st.grade == Some(Grade::Proposed)) && !st.lapsed_question(*kind) {
                return Outcome::refuse(trust::FILE, format!("{} is {}; a person accepts it first (Looks right), then marks it as checked", kind.name_words(name), if st.changed { "changed since it was graded" } else { st.word() }));
            }
            let Some(mut r) = record(*kind, name, Grade::Checked, Some(against.to_string()), Some(note.to_string())) else { return Outcome::refuse(trust::FILE, format!("there is no {}", kind.name_words(name))) };
            // the record keeps who first accepted it, and when (format 5): from the accepted
            // record it replaces, or carried on from the check before when it is checked again
            (r.accepted_by, r.accepted_at) = trust::first_accepted(st.record.as_ref());
            trust::entries_mut(&mut book, *kind).insert(name.clone(), r);
            (out.kind, out.name) = label(*kind, name);
            format!("Checked {} against {}", kind.name_words(name), against)
        }
        GradeOp::VouchAll => {
            let mut n = 0;
            // only what nobody has ever graded: a proposed thing, and one that
            // changed since a person graded it, each need their own look
            for (k, name) in &ont.graded.all {
                if ont.grade_of(*k, name).record.is_none() {
                    if let Some(r) = record(*k, name, Grade::Accepted, None, None) {
                        trust::entries_mut(&mut book, *k).insert(name.clone(), r);
                        n += 1;
                    }
                }
            }
            if n == 0 {
                return Outcome::refuse(trust::FILE, "nothing is left to vouch for: every definition has a grade, or was proposed (by an agent, or in an import) or changed since it was graded, and those need a look each (Looks right)");
            }
            out.kind = "definitions".into();
            out.name = n.to_string();
            format!("Vouched for {} definition{}", n, if n == 1 { "" } else { "s" })
        }
        GradeOp::AcceptArea { area } => {
            // the airport spec's decision 11: an area is accepted when a named person has read it
            if matches!(trust::who_said(by).as_str(), "a person" | "an agent") {
                return Outcome::refuse(trust::FILE, AREA_NEEDS_NAME);
            }
            let plan = match trust::area_plan(&ont, area) {
                Ok(p) => p,
                Err(e) => return Outcome::refuse(trust::FILE, e),
            };
            if let Some(why) = plan.refusal() {
                return Outcome::refuse(trust::FILE, why);
            }
            for (k, name) in &plan.take {
                if let Some(r) = record(*k, name, Grade::Accepted, None, None) {
                    trust::entries_mut(&mut book, *k).insert(name.clone(), r);
                }
            }
            out.kind = "area".into();
            out.name = plan.area.clone();
            out.area = Some(plan.to_json());
            area_body = plan.body();
            plan.summary()
        }
        GradeOp::Distinct { a, b, why } => {
            let (fa, fb) = match (trust::pair_fingerprint(&ont, a), trust::pair_fingerprint(&ont, b)) {
                (Some(x), Some(y)) => (x, y),
                (None, _) => return Outcome::refuse(trust::FILE, format!("there is no {} here", a.replace(':', " "))),
                (_, None) => return Outcome::refuse(trust::FILE, format!("there is no {} here", b.replace(':', " "))),
            };
            if let Some(d) = trust::distinct_of(&book, a, b) {
                if d.of_a == fa || d.of_a == fb {
                    return Outcome::refuse(trust::FILE, format!("{} said these were different on {}", trust::who_said(&d.by), trust::short_date(&d.at)));
                }
                book.distinct.retain(|x| !((x.a == *a && x.b == *b) || (x.a == *b && x.b == *a)));
            }
            book.distinct.push(crate::schema::Distinct { a: a.clone(), b: b.clone(), by: by.to_string(), at: at.clone(), of_a: fa, of_b: fb, why: trust::clean_note(why) });
            out.kind = "distinct".into();
            out.name = format!("{} and {}", a, b);
            let side = trust::side_words;
            format!("{} said {} and {} are different on purpose{}", trust::who_said(by), side(a), side(b), if why.trim().is_empty() { String::new() } else { format!(": {}", why.trim()) })
        }
        GradeOp::Sign { items } => {
            let who = trust::who_said(by);
            if who == "a person" || who == "an agent" {
                return Outcome::refuse(trust::FILE, "type your name first: putting your name on a grade needs one");
            }
            if items.is_empty() {
                return Outcome::refuse(trust::FILE, "say which grade to put your name on");
            }
            let mut said = Vec::new();
            for (k, n) in items {
                if let Some(why) = sign_refusal(&ont, *k, n) {
                    return Outcome::refuse(trust::FILE, why);
                }
                let Some(r) = trust::entries_mut(&mut book, *k).get_mut(n.as_str()) else {
                    return Outcome::refuse(trust::FILE, format!("{} has no line in trust.yaml to put a name on", k.name_words(n)));
                };
                said.push(format!("{} ({} {} with no name)", k.name_words(n), r.grade.word(), trust::short_date(&r.at)));
                r.by = by.to_string();
                // a check that replaced an acceptance saved with no name: that name is missing too
                if r.accepted_by.as_deref().map(|a| trust::who_said(a) == "a person").unwrap_or(false) {
                    r.accepted_by = Some(by.to_string());
                }
            }
            out.kind = "signed".into();
            out.name = items.len().to_string();
            out.stamped = said.clone();
            let list = match said.len() {
                1 => said[0].clone(),
                n => format!("{} and {}", said[..n - 1].join(", "), said[n - 1]),
            };
            format!("{} put their name on {}", who, list)
        }
    };
    trust::prune_distinct(&mut book, &ont);
    // a private definition's grade goes to private/trust.yaml, never to trust.yaml (format 5 spec, B2)
    let (shared, private) = trust::split_private(&ont, &book);
    let new_text = trust::render(&shared);
    let private_was = crate::store::read(root, trust::PRIVATE_FILE).ok();
    let private_text = (!trust::is_empty(&private) || private_was.is_some()).then(|| trust::render(&private));
    // `distinct:` is format 2: ontology.yaml says what the space needs in the same save
    let mut set: Vec<(String, Option<String>)> = vec![(trust::FILE.to_string(), Some(new_text.clone()))];
    if let Some(p) = &private_text {
        set.push((trust::PRIVATE_FILE.to_string(), Some(p.clone())));
    }
    let (_, after) = match compile_save(root, &Overrides::new(), &mut set) {
        Ok(x) => x,
        Err(e) => return Outcome::refuse(trust::FILE, format!("{:#}", e)),
    };
    let manifest_text = set.iter().find(|(f, _)| f == "ontology.yaml").and_then(|(_, t)| t.clone());
    out.diagnostics = relevant(before, &after, "");
    out.ok = !out.diagnostics.iter().any(|d| d.level == Level::Error);
    if !out.ok {
        return out;
    }
    // a space kept in a store (#72): the grades (and the manifest a `distinct:` raised), one commit
    if let Some(expect) = start {
        let note = Note { via: by, summary: &summary, reason: &area_body, ..Default::default() };
        match store_commit(root, expect, &set, &None, &note, &summary) {
            Ok(rev) => out.commit = Some(rev),
            Err(e) => {
                out.ok = false;
                out.refused = Some(e);
                return out;
            }
        }
        if manifest_text.is_some() {
            out.files.push("ontology.yaml".into());
        }
        out.written = true;
        let graded: Vec<(String, Option<String>)> = out.files.iter().map(|f| (f.clone(), None)).chain(private_text.is_some().then(|| (trust::PRIVATE_FILE.to_string(), None))).collect();
        // event: no activity line here; every save tells the host (#74), its caller writes the line
        crate::events::emit(root, crate::events::saved(by, &graded, &summary, out.commit.clone(), &[&ont]));
        return out;
    }
    let full = match resolve_in_root(root, trust::FILE) {
        Ok(p) => p,
        Err(e) => return Outcome::refuse(trust::FILE, e),
    };
    // a grade that will be committed asks the history first (0.4.6 lane F): nothing is written yet
    if cfg.commit {
        let mut will = vec![full.clone()];
        if manifest_text.is_some() {
            will.push(root.join("ontology.yaml"));
        }
        if let Some(e) = commit_refused(root, &will, false) {
            return Outcome::refuse(trust::FILE, e);
        }
    }
    if let Some(p) = &private_text {
        let written = resolve_in_root(root, trust::PRIVATE_FILE).and_then(|pf| {
            if let Some(dir) = pf.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            write_atomic(&pf, p).map_err(|e| e.to_string())
        });
        if let Err(e) = written {
            out.ok = false;
            out.refused = Some(format!("could not write {}: {}", trust::PRIVATE_FILE, e));
            return out;
        }
    }
    if let Err(e) = write_atomic(&full, &new_text) {
        out.ok = false;
        out.refused = Some(format!("could not write {}: {}", trust::FILE, e));
        return out;
    }
    let mut fulls = vec![full.clone()];
    if let Some(m) = &manifest_text {
        if let Ok(mf) = resolve_in_root(root, "ontology.yaml") {
            if write_atomic(&mf, m).is_ok() {
                out.files.push("ontology.yaml".into());
                fulls.push(mf);
            }
        }
    }
    out.written = true;
    if cfg.commit {
        let note = Note { via: by, summary: &summary, reason: &area_body, ..Default::default() };
        match commit_many(root, &fulls, &message(&note, &summary), &note) {
            Ok(h) => out.commit = h,
            Err(e) => out.git_error = Some(e),
        }
    }
    let graded: Vec<(String, Option<String>)> = out.files.iter().map(|f| (f.clone(), None)).chain(private_text.is_some().then(|| (trust::PRIVATE_FILE.to_string(), None))).collect();
    // event: no activity line here; every save tells the host (#74), its caller writes the line
    crate::events::emit(root, crate::events::saved(by, &graded, &summary, out.commit.clone(), &[&ont]));
    out
}

// ---------------------------------------------------------------------------
// Creating new objects
// ---------------------------------------------------------------------------

/// `PurchaseOrder` → `purchase_order`, `SC-099` → `sc_099`: a file name.
pub fn file_slug(name: &str) -> String {
    snake(name.trim())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

fn top_level(content: &str) -> Result<Yaml, String> {
    let v: Yaml = serde_yaml::from_str(content).map_err(|e| format!("content is not valid YAML: {}", e))?;
    if !v.is_mapping() {
        return Err("content must be a YAML mapping (key: value lines)".into());
    }
    Ok(v)
}

fn expect_key(v: &Yaml, keys: &[&str], kind: &str) -> Result<(), String> {
    if keys.iter().any(|k| v.get(*k).is_some()) {
        Ok(())
    } else {
        Err(format!("a {} file needs a top-level `{}:` key", kind, keys[0]))
    }
}

/// Re-indent a mapping so it becomes one item of a YAML list:
/// `id: X\nname: Y` → `  - id: X\n    name: Y` (with `dash_indent` = 2).
/// Comments and multi-line scalars survive because every line moves by the same amount.
fn indent_item(content: &str, dash_indent: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let common = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let dash = format!("{}- ", " ".repeat(dash_indent));
    let body = " ".repeat(dash_indent + 2);
    let mut out = String::new();
    let mut first = true;
    for line in lines {
        if line.trim().is_empty() {
            if !first {
                out.push('\n');
            }
            continue;
        }
        let stripped = if line.len() >= common { &line[common..] } else { line.trim_start() };
        if first {
            out.push_str(&dash);
            first = false;
        } else {
            out.push_str(&body);
        }
        out.push_str(stripped);
        out.push('\n');
    }
    out
}

/// The items a rule submission contains: either a `constraints:` list file
/// (items re-serialised) or one rule mapping (kept as written).
fn constraint_items(content: &str) -> Result<Vec<String>, String> {
    let v = top_level(content)?;
    if let Some(seq) = v.get("constraints").and_then(|c| c.as_sequence()) {
        if seq.is_empty() {
            return Err("the `constraints:` list is empty".into());
        }
        // each item in the house style, so a list inside one sits in under its key (#63)
        return seq.iter().map(|i| crate::patch::write_yaml("", i)).collect();
    }
    expect_key(&v, &["id"], "rule")?;
    for k in ["applies_to", "rule"] {
        if v.get(k).is_none() {
            return Err(format!("a rule needs `{}`", k));
        }
    }
    Ok(vec![content.to_string()])
}

/// A fresh `constraints:` file holding these items.
fn wrap_constraints(items: &[String]) -> String {
    let mut s = String::from("constraints:\n");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            s.push('\n');
        }
        s.push_str(&indent_item(item, 2));
    }
    s
}

/// Append rules to an existing `constraints:` file, keeping its text as it is.
fn append_constraints(existing: &str, items: &[String]) -> Result<String, String> {
    let v: Yaml = serde_yaml::from_str(existing).map_err(|e| format!("the existing file does not parse: {}", e))?;
    let seq = v.get("constraints").and_then(|c| c.as_sequence()).ok_or_else(|| "the existing file has no `constraints:` list".to_string())?;
    // indentation of the existing list items, if they are written block-style
    let dash_indent = existing.lines().skip_while(|l| !l.trim_start().starts_with("constraints:")).skip(1).find_map(|l| {
        let t = l.trim_start();
        if t.starts_with("- ") { Some(l.len() - t.len()) } else { None }
    });
    let out = match dash_indent {
        Some(ind) if !seq.is_empty() => {
            let mut s = existing.trim_end().to_string();
            s.push_str("\n\n");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    s.push('\n');
                }
                s.push_str(&indent_item(item, ind));
            }
            s
        }
        _ => {
            // flow style or empty list: rewrite the whole list
            let mut all: Vec<String> = seq.iter().map(|i| crate::patch::write_yaml("", i)).collect::<Result<_, _>>()?;
            all.extend(items.iter().cloned());
            wrap_constraints(&all)
        }
    };
    serde_yaml::from_str::<Yaml>(&out).map_err(|e| format!("the combined file would not parse: {}", e))?;
    Ok(out)
}

/// Work out where a new object goes and what the file should contain.
/// Returns (relative path, full file text). Nothing is written.
pub fn plan_create(root: &Path, kind: &str, name: &str, content: &str, file: Option<&str>) -> Result<(String, String), String> {
    plan_create_over(root, &std::collections::HashMap::new(), kind, name, content, file)
}

/// `plan_create` on top of files not written yet (a person's draft): `pending` is read before the folder.
pub fn plan_create_over(root: &Path, pending: &std::collections::HashMap<String, String>, kind: &str, name: &str, content: &str, file: Option<&str>) -> Result<(String, String), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("name is required".into());
    }
    let slug = file_slug(name);
    if slug.is_empty() {
        return Err(format!("`{}` has no characters usable in a file name", name));
    }
    let file = file.map(str::trim).filter(|f| !f.is_empty());
    let made = |folder: &str| crate::onename::there(root, pending.keys(), &format!("{}/{}.yaml", folder, slug));
    let (folder, keys): (&str, &[&str]) = match kind {
        "type" => ("types", &["entity", "entities"]),
        "action" => ("actions", &["action", "actions"]),
        "relationship" => ("relationships", &["relationship", "relationships"]),
        "source" => ("sources", &["connection", "sources"]),
        "metric" => ("logic", &["metric", "metrics"]),
        "function" => ("logic", &["function", "functions"]),
        "field_set" => ("fields", &["field_set", "field_sets"]),
        "constraint" | "rule" => {
            let rel = safe_rel_path(&file.map(str::to_string).unwrap_or_else(|| made("constraints")))?;
            let full = resolve_in_root(root, &rel)?;
            let items = constraint_items(content)?;
            let text = if let Some(existing) = pending.get(&rel).filter(|t| !t.is_empty()) {
                append_constraints(existing, &items)?
            } else if !pending.contains_key(&rel) && crate::store::is_file_at(&full) {
                let existing = crate::store::read_at(&full).map_err(|e| format!("reading {}: {}", rel, e))?;
                append_constraints(&existing, &items)?
            } else {
                wrap_constraints(&items)
            };
            return Ok((rel, text));
        }
        other => return Err(format!("unknown kind `{}`; use type, constraint, action, relationship, source, metric or function", other)),
    };
    let v = top_level(content)?;
    expect_key(&v, keys, kind)?;
    let rel = safe_rel_path(&file.map(str::to_string).unwrap_or_else(|| made(folder)))?;
    let full = resolve_in_root(root, &rel)?;
    // one the branch deleted (an empty text) is not there
    if pending.get(&rel).map(|t| !t.is_empty()).unwrap_or_else(|| full.exists() || crate::store::is_file_at(&full)) {
        return Err(format!("{} already exists; edit it instead", rel));
    }
    Ok((rel, content.to_string()))
}

/// Templates for new objects, with `{{name}}`, `{{snake}}`, `{{applies_to}}`
/// and `{{input}}` placeholders the page fills in.
pub fn templates() -> Json {
    json!({
        "type": include_str!("starter/skeletons/type.yaml"),
        "constraint": include_str!("starter/skeletons/constraint.yaml"),
        "action": include_str!("starter/skeletons/action.yaml"),
        "relationship": include_str!("starter/skeletons/relationship.yaml"),
        "source": include_str!("starter/skeletons/source.yaml"),
        "metric": include_str!("starter/skeletons/metric.yaml"),
        "function": include_str!("starter/skeletons/function.yaml"),
    })
}

// ---------------------------------------------------------------------------
// Git
// ---------------------------------------------------------------------------

/// Is there a git on this machine (and did it answer)? For tests that need one.
#[cfg(test)]
pub fn git_available() -> bool {
    crate::history::shell::git_present() == Some(true)
}

/// One git write at a time per repository. Spaces that share one (the folder of spaces) are saved
/// by requests that no longer wait for each other, and two commits at once would trip over git's
/// own index.lock.
pub(crate) fn repo_lock(repo: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    static LOCKS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<std::sync::Mutex<()>>>>> = std::sync::LazyLock::new(Default::default);
    LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(canon(repo)).or_default().clone()
}

pub(crate) fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// The git repository containing `dir`: `Ok(Some(top))`, `Ok(None)` when there is none (or no
/// git), and `Err(GIT_SILENT)` when git did not answer, which is never taken for "no repository".
pub fn git_root(dir: &Path) -> Result<Option<PathBuf>, String> {
    // a space kept in a store (#72) has no repository: git is never asked about it
    if crate::store::is_bound(dir) {
        return Ok(None);
    }
    history::root(dir)
}

/// Where a space's history lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Home {
    /// No git on this machine.
    NoGit,
    /// No repository yet (or only one that ignores this folder, such as a
    /// project whose `.gitignore` lists `spaces/`).
    Nowhere,
    /// The ontology's own repository: its top is the space folder or the folder of spaces.
    Own(PathBuf),
    /// Some other project's repository, with the space somewhere inside it.
    Other(PathBuf),
    /// git did not answer in time (now, or less than 30 s ago): there may be a repository or not.
    Unknown,
    /// A `.git` on the folder's path holds a repository the built-in can't open (a SHA-256 one),
    /// with the sentence that says so ("History is off: …"). Never started over, never committed
    /// to (0.4.6 lane F).
    Unreadable(String),
}

/// The `history` word while git does not answer. The page says "History: unknown right now".
pub const HISTORY_UNKNOWN: &str = "unknown (git did not answer)";

impl Home {
    /// The `history` word the page and the API show.
    pub fn word(&self) -> &'static str {
        match self {
            Home::NoGit => "off (git not found)",
            Home::Nowhere => "off (no repository yet)",
            Home::Own(_) => "on",
            Home::Other(_) => "off (inside another repository)",
            Home::Unknown => HISTORY_UNKNOWN,
            Home::Unreadable(_) => HISTORY_UNREADABLE,
        }
    }
}

/// The `history` word for a repository the built-in can't open; `/api/git` says why in `unreadable`.
pub const HISTORY_UNREADABLE: &str = "off (the repository can't be read)";

/// `git_root`'s error in words: git not answering as `silent` says it, and a repository the built-in
/// can't open in its own sentence (0.4.6 lane F).
fn root_error(e: String, silent: impl FnOnce() -> String) -> String {
    if is_silent(&e) {
        silent()
    } else {
        e
    }
}

pub fn home(dir: &Path, spaces_root: &Path) -> Home {
    match history::available() {
        Some(false) => return Home::NoGit,
        None => return Home::Unknown,
        Some(true) => {}
    }
    match git_root(dir) {
        Err(e) if is_silent(&e) => Home::Unknown,
        Err(e) => Home::Unreadable(e),
        Ok(None) => Home::Nowhere,
        Ok(Some(r)) if r == canon(dir) || r == canon(spaces_root) => Home::Own(r),
        Ok(Some(r)) => match ignored_by(&r, dir) {
            None => Home::Unknown,
            Some(true) => Home::Nowhere,
            Some(false) => Home::Other(r),
        },
    }
}

/// True when the repository at `repo` ignores `dir`, so it will never hold its files; `None` when
/// git did not answer.
fn ignored_by(repo: &Path, dir: &Path) -> Option<bool> {
    history::current().ignored(repo, dir)
}

/// The rule for committing by default: the repository belongs to the ontology. `None` when git
/// did not answer.
pub fn owns_history(dir: &Path, spaces_root: &Path) -> Option<bool> {
    match git_root(dir) {
        Ok(Some(r)) => Some(r == canon(dir) || r == canon(spaces_root)),
        // a repository the built-in can't open is not committed to: its saves stay files
        Ok(None) => Some(false),
        Err(e) if !is_silent(&e) => Some(false),
        Err(_) => None,
    }
}

/// Why a commit did not happen when git did not answer the question before it.
fn silent_commit() -> String {
    format!("git did not answer within {}, so the change was saved but not committed; commit it from Settings once git answers again", secs_words(git_wait()))
}

/// Lorefile's own name in a repository it starts, so a commit never stops at
/// "please tell me who you are" on a server with no git identity.
pub(crate) const LOREFILE_NAME: &str = "Lorefile";
pub(crate) const LOREFILE_EMAIL: &str = "lorefile@localhost";

/// `"agent via MCP"` → `("agent via MCP", "agent-via-mcp@localhost")`. A caller a person bound is
/// in the name only (#68): `agent via MCP as Assistant` is `agent-via-mcp@localhost` too.
pub fn identity(via: &str) -> (String, String) {
    let name = if via.trim().is_empty() { PAGE } else { via.trim() };
    let slug = crate::spaces::slug(crate::mcp::split_via(name).0);
    (name.to_string(), format!("{}@localhost", if slug.is_empty() { "someone" } else { slug.as_str() }))
}

/// `identity` as the history backend takes it.
pub(crate) fn ident(via: &str) -> history::Ident {
    let (name, email) = identity(via);
    history::Ident { name, email, when: None }
}

/// Whether the history can commit these files (absolute) with the text a save is about to write:
/// asked by every save that will be committed before it writes anything, so a file a git filter is
/// meant to change (git-crypt, Git LFS) is refused with the space's files and its history as they
/// were (0.4.6 lane F): by the built-in always, by the git program when the save is a `merge`
/// (Accept, Publish). Files under `private/` are never committed, so never asked about. `None`: go
/// on. No repository is left to the commit, as before.
pub(crate) fn commit_refused(root: &Path, files: &[PathBuf], merge: bool) -> Option<String> {
    let Ok(Some(repo)) = git_root(root) else { return None };
    let private_dir = canon(root).join(crate::private::FOLDER.trim_end_matches('/'));
    let paths: Vec<String> = files.iter().map(|f| canon_or(f)).filter(|f| !f.starts_with(&private_dir)).filter_map(|f| f.strip_prefix(&repo).ok().map(|p| p.to_string_lossy().replace('\\', "/"))).collect();
    if paths.is_empty() {
        return None;
    }
    history::current().can_commit(&repo, &paths, merge).err().map(|e| root_error(e, git_silent_save))
}

/// Commit these files: the author is whoever made the change, the committer
/// whoever accepted it (or the repository's own identity). `Ok(None)` when
/// the files were already committed as they are.
fn commit_many(root: &Path, files: &[PathBuf], message: &str, note: &Note) -> Result<Option<String>, String> {
    let repo = match git_root(root) {
        Ok(Some(r)) => r,
        Ok(None) => return Err("the ontology folder is not inside a git repository, so nothing was committed".to_string()),
        Err(e) => return Err(root_error(e, silent_commit)),
    };
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let private_dir = canon(root).join(crate::private::FOLDER.trim_end_matches('/'));
    // Accept of a proposal branch, Publish of a draft: a merge commit, made without switching the
    // folder, of the files outside private/ (a draft saved before 0.4.4 could hold one)
    if let Some((branch, tip)) = note.merge {
        let shared: Vec<PathBuf> = files.iter().filter(|f| !canon_or(f).starts_with(&private_dir)).cloned().collect();
        return crate::branch::merge_into_head(&repo, &shared, message, note, branch, tip);
    }
    // a file under the space's private/ folder has no history: it never leaves this computer
    // (format 5 spec, B2), and its folder is kept out of the history before anything is added
    ignore_private(root, false);
    let paths: Vec<String> = files.iter().filter(|f| !canon_or(f).starts_with(&private_dir)).map(|f| f.to_string_lossy().to_string()).collect();
    if paths.is_empty() {
        return Ok(None);
    }
    let author = match note.author {
        Some((name, email, when)) => history::Ident { name: name.to_string(), email: email.to_string(), when },
        None => ident(note.via),
    };
    let ask = history::CommitAsk { paths: &paths, author: Some(author), committer: note.accepted_by.map(ident), message, skip_same: true };
    history::current().commit(&repo, &ask)
}

/// A change written into a folder as a store (`FolderStore::commit`, #72): each file whole, through
/// a temporary file and a rename (`None` removes one), while the `writing` mark is up; then one
/// commit when the folder is its own git repository, by `author`, `accepted_by` its committer. The
/// caller ran the save gate; a commit git refused leaves the files written, as a save does.
pub(crate) fn write_change(root: &Path, files: &[(String, Option<String>)], message: &str, author: &str, accepted_by: Option<&str>) -> Result<Option<String>, String> {
    let mut fulls = Vec::new();
    for (rel, _) in files {
        fulls.push(resolve_in_root(root, &safe_rel_path(rel)?)?);
    }
    // as every save that will be committed (0.4.6 lane F): a file the history can't commit is refused
    // before anything is written
    let commits = owns_history(root, root) == Some(true);
    if commits {
        let will: Vec<PathBuf> = fulls.iter().zip(files).filter(|(_, (_, t))| t.is_some()).map(|(f, _)| f.clone()).collect();
        if let Some(e) = commit_refused(root, &will, false) {
            return Err(e);
        }
    }
    {
        let _writing = Writing::start(root);
        for (full, (_, text)) in fulls.iter().zip(files) {
            match text {
                Some(t) => write_atomic(full, t)?,
                None if full.is_file() => std::fs::remove_file(full).map_err(|e| e.to_string())?,
                None => {}
            }
        }
    }
    if !commits {
        return Ok(None);
    }
    commit_many(root, &fulls, message, &Note { via: author, summary: message, accepted_by, ..Default::default() })
}

/// Commit these files (paths inside the space) as one commit by `via`: what `lorefile migrate`
/// writes. `Ok(None)` when nothing changed.
pub fn commit_files(root: &Path, rels: &[String], message: &str, via: &str) -> Result<Option<String>, String> {
    let files: Vec<PathBuf> = rels.iter().map(|r| root.join(r)).collect();
    commit_many(root, &files, message, &Note { via, summary: message, ..Default::default() })
}

/// Start history in a new space: `git init -b main`, Lorefile's identity kept
/// in the repository, and a first commit "Start the space" by `via`. Skipped,
/// never failed, when git is missing or the folder already lies inside a
/// repository; when that repository is the folder of spaces, the new space
/// becomes its next commit instead. Returns the `history` word.
pub fn init_space(dir: &Path, spaces_root: &Path, via: &str) -> String {
    init_space_with(dir, spaces_root, via, "Start the space")
}

/// `init_space` with the first commit's message: "Start history" for a space that was there
/// before its history (the servers start it by themselves at start-up).
pub fn init_space_with(dir: &Path, spaces_root: &Path, via: &str, first: &str) -> String {
    match home(dir, spaces_root) {
        Home::NoGit => return Home::NoGit.word().into(),
        // never a second repository on a folder that may already lie inside one
        Home::Unknown => return Home::Unknown.word().into(),
        // never a new repository over a `.git` that is there but can't be read (0.4.6 lane F)
        Home::Unreadable(_) => return HISTORY_UNREADABLE.into(),
        Home::Other(_) => return Home::Other(PathBuf::new()).word().into(),
        Home::Own(repo) => {
            if repo != canon(dir) {
                let id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let _ = join_history(dir, via, &format!("Start the space {}", id));
            }
            return "on".into();
        }
        Home::Nowhere => {}
    }
    match start_repo(dir, via, first) {
        Ok(_) => "on".into(),
        Err(e) => format!("off (git could not start a repository: {})", e.lines().next().unwrap_or("")),
    }
}

/// A new space inside the folder of spaces' repository: its next commit, with this message. Its rows
/// stay out too.
pub(crate) fn join_history(dir: &Path, via: &str, message: &str) -> Result<Option<String>, String> {
    ignore_data(dir);
    commit_all_as(dir, message, via)
}

fn start_repo(dir: &Path, via: &str, first: &str) -> Result<String, String> {
    let lock = repo_lock(dir);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    // never over a `.git` that is there, readable or not: one git can't open as a repository (an
    // empty folder, a `.git` file naming a folder that is gone) reads as no repository (0.4.6 lane F)
    if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
        return Err("this folder has a .git already that can't be opened as a repository, so no new history was started over it".into());
    }
    // the state folder hides itself before the first `git add`, and so do the rows in data/
    crate::spaces::lorefile_dir(dir).map_err(|e| e.to_string())?;
    ignore_data(dir);
    history::current().init(dir, &ident(via), first)
}

/// What a new history's `.gitignore` says about `private/` (format 5 spec, B2).
pub const PRIVATE_IGNORE: &str = "# Files under private/ never leave this computer: Share pushes the history, and private/\n# is no part of it. Its definitions are hidden from agents and exports unless they ask.\n/private/\n";

/// Keep the space's `private/` folder out of its history, as `data/` is: written into a new
/// history's `.gitignore`, and added to an older one's before any commit of a space that has the
/// folder, so a push never carries its files. A `.gitignore` that names `private/` either way, or
/// can't be read as text, is left alone.
/// Whether a `.gitignore`'s text names the `private/` folder (either way: a `!` line counts too).
fn names_private(text: &str) -> bool {
    text.lines().map(str::trim).any(|l| {
        let l = l.trim_start_matches('!').trim_start_matches('/');
        matches!(l, "private" | "private/" | "private/*" | "private/**")
    })
}

/// Whether the `.gitignore` in `dir` keeps `private/` out (a line naming it that is not a `!`).
fn ignores_private(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".gitignore")).is_ok_and(|t| t.lines().map(str::trim).any(|l| !l.starts_with('!') && matches!(l.trim_start_matches('/'), "private" | "private/" | "private/*" | "private/**")))
}

fn ignore_private(dir: &Path, always: bool) {
    let gi = dir.join(".gitignore");
    let cur = match std::fs::read(&gi) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => return,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let named = names_private(&cur);
    if named || (!always && !dir.join("private").is_dir()) {
        return;
    }
    let mut text = cur.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(PRIVATE_IGNORE);
    let _ = std::fs::write(&gi, keep_line_ends(Some(&cur), &text));
}

/// A path made whole when it exists (or its folder does), else as given.
fn canon_or(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p.to_path_buf(),
    }
}

/// What a new history's `.gitignore` says about `data/`.
pub const DATA_IGNORE: &str = "# Rows stay on this machine: data/ holds this space's local files (csv, parquet, duckdb,\n# samples), and a pushed history would carry them to every remote. To share one file on\n# purpose (a small sample, say), run `git add -f data/<path>`; to share them all, remove the\n# line below. A shared file replaces nobody's own copy: Pull refuses until they move theirs.\n/data/\n";

/// Keep `data/` out of a space's history: its rows (csv, parquet and duckdb files, samples) are
/// the customer's data, not the ontology, and Share would push them to every remote. Written into
/// the space's own folder (`/data/` is that folder's data, not a `data` folder anywhere below).
/// An existing `.gitignore` gets the lines appended, unless it already names `data/` either way
/// (a person who shared it on purpose is left alone). A `.gitignore` that cannot be read as text
/// is never touched: replacing it could drop the person's own lines and commit what they hid.
fn ignore_data(dir: &Path) {
    let gi = dir.join(".gitignore");
    let cur = match std::fs::read(&gi) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => return,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let named = cur.lines().map(str::trim).any(|l| {
        let l = l.trim_start_matches('!').trim_start_matches('/');
        matches!(l, "data" | "data/" | "data/*" | "data/**")
    });
    if named {
        ignore_private(dir, true);
        return;
    }
    let mut text = cur.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(DATA_IGNORE);
    let _ = std::fs::write(&gi, keep_line_ends(Some(&cur), &text));
    ignore_private(dir, true);
}

/// `ignore_private` for a space, or for each space in a folder of spaces, that has a `private/`
/// folder: before a commit of everything under `root`.
fn ignore_private_below(root: &Path) {
    ignore_private(root, false);
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && p.join("private").is_dir() && (p.join("ontology.yaml").is_file() || p.join("ontology.yml").is_file()) {
                ignore_private(&p, false);
            }
        }
    }
}

/// Commit everything under `root` as `via`.
fn commit_all_as(root: &Path, message: &str, via: &str) -> Result<Option<String>, String> {
    let repo = match git_root(root) {
        Ok(Some(r)) => r,
        Ok(None) => return Err("not inside a git repository".to_string()),
        Err(e) => return Err(root_error(e, silent_commit)),
    };
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let scope = canon(root).to_string_lossy().to_string();
    ignore_private_below(root);
    let ask = history::CommitAsk { paths: std::slice::from_ref(&scope), author: Some(ident(via)), committer: None, message, skip_same: true };
    history::current().commit(&repo, &ask)
}

/// Uncommitted changes under the ontology folder, for the page footer.
/// `None` when the folder is not in a git repository, or git did not answer (then `home` says
/// the history is unknown), or its git config names a filter Lorefile can't turn off.
///
/// `git status` runs with every filter turned off (`filters_off`) and without looking inside
/// submodules (`--ignore-submodules=all`): a submodule's `git status` reads that submodule's own
/// config, whose filters the folder's config doesn't list.
pub fn git_status(root: &Path) -> Option<Json> {
    let repo = git_root(root).ok()??;
    let root_c = root.canonicalize().ok()?;
    let branch = history::current().head_name(&repo, How::Asked).unwrap_or_default();
    let files = history::current().status(&repo, &root_c)?;
    Some(json!({ "repo": true, "branch": branch, "uncommitted": files }))
}

/// Where a remote lives, for the Share card: (`"github.com"`, `"github.com/you/brand-two"`).
/// A folder on this machine or a drive is `("this computer", "<path>")`.
pub fn remote_label(url: &str) -> (String, String) {
    let u = url.trim();
    let local = || ("this computer".to_string(), u.trim_start_matches("file://").to_string());
    if let Some((scheme, rest)) = u.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return local();
        }
        let (hostpart, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = hostpart.rsplit('@').next().unwrap_or(hostpart);
        let host = host.split(':').next().unwrap_or(host).to_string();
        let path = path.trim_end_matches('/').trim_end_matches(".git");
        let label = if path.is_empty() { host.clone() } else { format!("{}/{}", host, path) };
        return (host, label);
    }
    let looks_local = u.starts_with('/') || u.starts_with('.') || u.starts_with('~') || u.chars().nth(1) == Some(':') && u.chars().nth(2).map(|c| c == '\\' || c == '/').unwrap_or(false);
    if looks_local {
        return local();
    }
    if let Some((left, path)) = u.split_once(':') {
        let host = left.rsplit('@').next().unwrap_or(left).to_string();
        let path = path.trim_start_matches('/').trim_end_matches('/').trim_end_matches(".git");
        return (host.clone(), format!("{}/{}", host, path));
    }
    local()
}

/// `url` with its user name and password taken out, for showing it: `https://sam:PAT@host/x.git`
/// is `https://host/x.git`, `git@github.com:you/x.git` is `github.com:you/x.git`, and a folder is
/// as written (#54, fix list 3, item 1). The git program's push address comes from its settings,
/// the computer's `~/.gitconfig` too, where a password in a `pushInsteadOf` or `pushurl` is a common
/// way to sign in: the card, `/api/git`, `Space::share_address` and Push's sentence show it without.
pub fn without_sign_in(url: &str) -> String {
    let u = url.trim();
    if let Some((scheme, rest)) = u.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return u.to_string();
        }
        // the authority ends at the path, the query or the fragment; its last `@` ends the sign-in
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let host = authority.rsplit('@').next().unwrap_or(authority);
        return format!("{}://{}{}", scheme, host, tail);
    }
    let looks_local = u.starts_with('/') || u.starts_with('.') || u.starts_with('~') || u.chars().nth(1) == Some(':') && u.chars().nth(2).map(|c| c == '\\' || c == '/').unwrap_or(false);
    if looks_local {
        return u.to_string();
    }
    // `[user@]host:path` (git reads it so only with a `:` before any `/`; else it is a folder):
    // whatever comes before the last `@` ahead of the path's first `/`
    let end = u.find('/').unwrap_or(u.len());
    if !u[..end].contains(':') {
        return u.to_string();
    }
    match u[..end].rfind('@') {
        Some(at) => u[at + 1..].to_string(),
        None => u.to_string(),
    }
}

/// For the Settings page: whether history is on, the repository, its branch
/// and remote, what is uncommitted under `root`, how many changes the history
/// holds, and how far this copy and the shared one have drifted apart.
pub fn git_info(root: &Path, spaces_root: &Path) -> Json {
    let h = home(root, spaces_root);
    // nothing is known while git does not answer: no counts that would read as "0 changes"
    let unknown = || json!({ "history": HISTORY_UNKNOWN, "own": false, "nested": false, "repo": false, "commits": 0, "unknown": true });
    // whether a git program is here: with the built-in and none, Share shows https and a token (#54)
    let mut j = json!({ "history": h.word(), "own": matches!(h, Home::Own(_)), "nested": matches!(h, Home::Other(_)), "engine": if history::backend_name() == "builtin" { "built in" } else { "git" }, "git_program": history::shell::git_present() == Some(true) });
    let repo = match &h {
        Home::Own(r) | Home::Other(r) => r.clone(),
        Home::Unknown => return unknown(),
        // why history is off, for the Share card (0.4.6 lane F)
        Home::Unreadable(why) => {
            j["unreadable"] = json!(why);
            j["repo"] = json!(false);
            j["commits"] = json!(0);
            return j;
        }
        _ => {
            j["repo"] = json!(false);
            j["commits"] = json!(0);
            return j;
        }
    };
    let scope = canon(root);
    let h = history::current();
    let st = git_status(root).unwrap_or_else(|| json!({ "branch": "", "uncommitted": [] }));
    j["repo"] = json!(true);
    j["branch"] = st["branch"].clone();
    j["uncommitted"] = st["uncommitted"].clone();
    j["root"] = json!(repo.display().to_string());
    // scoped: the changes on the folder's own line, so a merged branch counts once, as its merge
    let count = |range: &str, scoped: bool| -> u64 { h.count(&repo, range, scoped, scoped.then_some(scope.as_path()), How::Asked).unwrap_or(0) };
    j["commits"] = json!(count("HEAD", true));
    let remote = h.remote_url(&repo, How::Asked).ok().filter(|s| !s.is_empty());
    j["remote"] = json!(remote);
    if let Some(url) = &remote {
        let (host, label) = remote_label(url);
        j["remote_host"] = json!(host);
        j["remote_label"] = json!(label);
        // where the next Push with no token really goes (#54, the second security review, item
        // 1): through the git program when one is here, which follows the folder's `insteadOf`,
        // `pushInsteadOf` and `pushurl`; the card says so when that is not the address above
        // asked with the read limit, as the card's other questions are: a git program that doesn't
        // answer leaves the address as written (fix list 3, item 2); and shown with no user name or
        // password, which the computer's git settings can put in it (fix list 3, item 1). An address
        // that differs only in its sign-in is the same place: the card says nothing more
        let shown = without_sign_in(url);
        let sends: Vec<String> = history::net(None).push_urls(&repo, url, How::Asked).iter().map(|s| without_sign_in(s)).collect();
        if sends.iter().any(|s| *s != shown) {
            j["push_label"] = json!(sends.iter().map(|s| remote_label(s).1).collect::<Vec<_>>().join(", "));
            j["sends_to"] = json!(sends);
        }
        // Push and Pull take a token for that one press: an https address, the built-in, and no
        // git program of the person's own to sign in with (#54)
        j["token"] = json!(history::TAKES_TOKEN && takes_token(url) && history::shell::git_present() != Some(true));
        let upstream = h.verify(&repo, "@{u}", How::Asked).unwrap_or(false);
        j["pushed"] = json!(upstream);
        if upstream {
            j["ahead"] = json!(count("@{u}..HEAD", false));
            j["behind"] = json!(count("HEAD..@{u}", false));
        } else {
            // never pushed: everything is waiting
            j["ahead"] = json!(count("HEAD", false));
            j["behind"] = json!(0);
        }
    }
    let last = h.log(&repo, &LogAsk { limit: Some(1), scope: Some(&scope), ..Default::default() }, How::Asked).ok().and_then(|l| l.into_iter().next());
    j["last_commit"] = json!(last.map(|e| format!("{} {} ({})", e.short, e.subject, e.committed_ago)).unwrap_or_default());
    // git stopped answering half way: what was gathered is not the whole story
    if history::silent_about(&repo) {
        return unknown();
    }
    j
}

/// Whether Push and Pull may send a token to `url`: https, or plain http on this computer (a local
/// Gitea), as the built-in transport allows.
fn takes_token(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return true;
    }
    let Some(rest) = lower.strip_prefix("http://") else { return false };
    let host = rest.split('/').next().unwrap_or("").rsplit('@').next().unwrap_or("");
    let host = if host.starts_with('[') { host.split_inclusive(']').next().unwrap_or(host) } else { host.split(':').next().unwrap_or(host) };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// An ssh address (`ssh://…`, or `user@host:path` as git reads it): with no git program here, Push
/// and Pull can't use one.
fn is_ssh_address(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    match lower.split_once("://") {
        Some((scheme, _)) => matches!(scheme, "ssh" | "git+ssh" | "ssh+git"),
        None => !url.contains("::") && !history::shell::runs_here(url),
    }
}

/// The History line's words about the page, which a customer key never reads: it is told the line without them
/// (`mcp::Server::for_customer`, the 0.4.30 ontology review).
pub const UNDO_ON_PAGE: &str = "; a person can see and undo them on the History page";
pub const START_ON_PAGE: &str = " (a person can start it in the web page, Settings)";

/// What the reader of `summary` reads, for its History line's last sentence (0.4.34).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    /// `main`, as every agent but a person's own reads it.
    Main,
    /// `main` with a person's branch over it, as their own AI and their page read it: how many of the branch's saves in
    /// this space are not published yet, and whether it reads their unpublished changes in a space it builds on
    /// (0.4.33). Both are told of "your branch", as every other answer to a person's own AI says it (0.4.34 review).
    Branch { saves: usize, bases: bool },
}

impl Reads {
    /// The History line's last sentence: what is in what the reader reads, and what is not.
    pub fn words(self) -> String {
        const NOT: &str = "Other people's branches and suggestions still waiting are not.";
        match self {
            Reads::Main => "Agents read `main`, the branch the folder has checked out: a person's unpublished draft and a proposal still waiting are never in what you read.".into(),
            Reads::Branch { saves: 0, bases: false } => "Your branch has nothing unpublished: you read `main`.".into(),
            Reads::Branch { saves: 0, bases: true } => "Your branch has nothing unpublished in this space: you read `main` here, with its unpublished changes in the spaces this one builds on.".into(),
            Reads::Branch { saves, bases } => format!(
                "You read `main` with your branch over it: its {} unpublished save{} {} in what you read{}. {}",
                saves,
                if saves == 1 { "" } else { "s" },
                if saves == 1 { "is" } else { "are" },
                if bases { ", and so are its unpublished changes in the spaces this one builds on" } else { "" },
                NOT
            ),
        }
    }
}

/// One line for an agent: "History: on, 14 changes, last: Described Order.basket (2 hours ago)." `reads`: what the
/// reader reads, `main` or a person's branch over it, which its last sentence says.
pub fn history_line(root: &Path, spaces_root: &Path, reads: Reads) -> String {
    let unknown = || format!("History: unknown right now: git did not answer within {}, so Lorefile asks it again in {}. Until it answers, a change that would be committed is refused and nothing is written.", secs_words(git_wait()), secs_words(git_retry()));
    match home(root, spaces_root) {
        Home::Own(repo) => {
            let scope = canon(root);
            let h = history::current();
            let n: u64 = h.count(&repo, "HEAD", true, Some(&scope), How::Asked).unwrap_or(0);
            let last = h.log(&repo, &LogAsk { first_parent: true, limit: Some(1), scope: Some(&scope), ..Default::default() }, How::Asked).ok().and_then(|l| l.into_iter().next()).map(|e| format!("{} ({})", e.subject, e.ago)).unwrap_or_default();
            if history::silent_about(&repo) {
                return unknown();
            }
            format!("History: on, {} change{}{}. Every accepted change is a commit{}. {}", n, if n == 1 { "" } else { "s" }, if last.is_empty() { String::new() } else { format!(", last: {}", last) }, UNDO_ON_PAGE, reads.words())
        }
        Home::Other(repo) => format!("History: kept by the repository at {}, outside the ontology; accepted changes stay uncommitted unless the server runs with --commit-edits.", repo.display()),
        Home::Nowhere => format!("History: off, no repository yet{}.", START_ON_PAGE),
        Home::NoGit => "History: off (git not found on this machine).".into(),
        Home::Unknown => unknown(),
        Home::Unreadable(why) => why,
    }
}

/// A commit id as a person or the page sends it: 4 to 64 hex characters, nothing else.
fn valid_hash(h: &str) -> bool {
    (4..=64).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// The full id of a commit, or a sentence saying it is not in this history. `run` is `git`
/// (Undo, which reads before it writes, without a time limit) or `ask` (History's Show).
fn resolve_commit(repo: &Path, hash: &str, how: How) -> Result<String, String> {
    let hash = hash.trim();
    if !valid_hash(hash) {
        return Err("give the change's id as History shows it, e.g. 3f2a1bc".into());
    }
    history::current().resolve(repo, hash, how).map_err(|e| if is_silent(&e) { silent_read() } else { format!("there is no change {} in this history", hash) })
}

/// What a read of history says when git did not answer.
fn silent_read() -> String {
    format!("git did not answer within {}; try again in a moment", secs_words(git_wait()))
}

fn kind_of(author: &str) -> &'static str {
    if author.to_ascii_lowercase().contains("agent") {
        "agent"
    } else {
        "person"
    }
}

/// The authors of the space's last `limit` changes, with when: names only, never the email.
pub fn git_authors(root: &Path, limit: usize) -> Vec<(String, String)> {
    let Ok(Some(repo)) = git_root(root) else { return vec![] };
    let scope = canon(root);
    history::current()
        .log(&repo, &LogAsk { limit: Some(limit.clamp(1, 500)), scope: Some(&scope), ..Default::default() }, How::Asked)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.author.trim().to_string(), e.at.trim().to_string()))
        .filter(|(a, _)| !a.is_empty())
        .collect()
}

/// The space's changes, newest first: id, author (agent or person), when,
/// the message and the files, relative to the space. `file` narrows it to one file.
pub fn git_log(root: &Path, limit: usize, file: Option<&str>) -> Result<Json, String> {
    let repo = git_root(root).map_err(|e| root_error(e, silent_read))?.ok_or_else(|| "this space has no history yet".to_string())?;
    let root_c = canon(root);
    let scope = match file.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => root_c.join(safe_rel_path(f)?),
        None => root_c.clone(),
    };
    let h = history::current();
    // the folder's own line only (`--first-parent`): a merged draft or proposal is one change, its
    // merge, with the files it brought in (`-m`: the merge's diff against that line)
    let ask = LogAsk { first_parent: true, merge_files: true, limit: Some(limit.clamp(1, 500)), scope: Some(&scope), names: true, ..Default::default() };
    let entries = match h.log(&repo, &ask, How::Asked) {
        Ok(r) => r,
        Err(e) if is_silent(&e) => return Err(silent_read()),
        Err(e) if e.contains("does not have any commits") => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut commits = Vec::new();
    for e in entries {
        let files: Vec<String> = e.files.iter().filter_map(|l| repo.join(l).strip_prefix(&root_c).ok().map(|p| p.to_string_lossy().replace('\\', "/"))).collect();
        // a commit of thousands of files lists its first ones and how many there are (readiness WP 10)
        let n_files = files.len();
        let files: Vec<String> = files.into_iter().take(LOG_FILES).collect();
        let mut c = json!({
            "hash": e.id, "short": e.short, "author": e.author, "email": e.email, "kind": kind_of(&e.author),
            "at": e.at, "ago": e.ago, "first": e.parents.is_empty(), "message": e.subject, "files": files, "parents": e.parents,
        });
        if n_files > LOG_FILES {
            c["files_total"] = json!(n_files);
        }
        // a draft another person accepted (#108): written by its author, committed by who accepted it
        if c["kind"] != "agent" && e.committer != e.author && e.author.contains(" via ") && e.committer.contains(" via ") && Who::of(&e.committer) == Who::Person {
            c["accepted_by"] = json!(trust::who_said(&e.committer));
        }
        // the save's own title (0.4.36), which heads its row (0.4.38)
        let title = crate::mine::Said::read(&e.body).title;
        if !title.is_empty() {
            c["title"] = json!(title);
        }
        // a merge says which branch it brought in: "Merged proposals/p-…", "Merged drafts/vinay"
        if e.parents.len() > 1 {
            if let Some(b) = crate::branch::merged_line(&e.body) {
                c["merged"] = json!(b);
            }
        }
        commits.push(c);
    }
    let total: u64 = match h.count(&repo, "HEAD", true, Some(&scope), How::Asked) {
        Err(e) if is_silent(&e) => return Err(silent_read()),
        r => r.unwrap_or(commits.len() as u64),
    };
    Ok(json!({ "commits": commits, "total": total }))
}

/// The files one commit in History lists before cutting the list short (`files_total` says how many).
pub const LOG_FILES: usize = 50;
/// A commit of more files than this is shown file by file: its files first, each file's diff on click.
pub const SHOW_INLINE: usize = 50;
/// Files on one page of a large commit.
pub const SHOW_FILES: usize = 200;
/// git's tree with nothing in it: what the first commit is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What one change did: its message and author, and the unified diff,
/// limited to the space folder with paths relative to it.
#[cfg(test)]
pub fn git_show(root: &Path, hash: &str) -> Result<Json, String> {
    git_show_page(root, hash, 0, None)
}

/// A diff a person reads, from `git diff` or `git show` (`cmd`) in `here`, with `rest` after
/// `PLAIN_DIFF`: the folder's settings start no program, and paths are not quoted.
fn shown_diff(here: &Path, from: Option<&str>, to: &str, spec: &str) -> Result<String, String> {
    history::current().diff(here, &DiffAsk { from, to, relative: Some(""), spec: &[spec.to_string()] }, How::Asked)
}

/// A diff cut to 400 KB at most, saying so.
fn capped(mut diff: String) -> String {
    const MAX: usize = 400 * 1024;
    if diff.len() > MAX {
        let mut cut = MAX;
        while !diff.is_char_boundary(cut) {
            cut -= 1;
        }
        diff.truncate(cut);
        diff.push_str("\n… (the rest is cut off here; run git show in a terminal for all of it)\n");
    }
    diff
}

/// `git_show` for a commit of any size (readiness WP 10, "History of a big commit"). Up to
/// `SHOW_INLINE` files, the whole diff as before. More, and the answer lists the files instead,
/// `SHOW_FILES` at a time from `offset`, each with how many lines it adds and removes; `file`
/// asks for one file's diff. A merge is shown as what it brought into the branch it is on (its
/// diff against its first parent). Never one `git show` of thousands of files.
pub fn git_show_page(root: &Path, hash: &str, offset: usize, file: Option<&str>) -> Result<Json, String> {
    let repo = git_root(root).map_err(|e| root_error(e, silent_read))?.ok_or_else(|| "this space has no history yet".to_string())?;
    let h = history::current();
    let full = resolve_commit(&repo, hash, How::Asked)?;
    let quiet = |e: String| if is_silent(&e) { silent_read() } else { e };
    let meta = h.log(&repo, &LogAsk { rev: &full, limit: Some(1), ..Default::default() }, How::Asked).ok().and_then(|l| l.into_iter().next()).unwrap_or_default();
    let parents = &meta.parents;
    let parent = parents.first().cloned().unwrap_or_else(|| EMPTY_TREE.to_string());
    let here = canon(root);
    let mut j = json!({ "hash": full, "short": meta.short, "author": meta.author, "kind": kind_of(&meta.author), "at": meta.at, "ago": meta.ago, "message": meta.subject });
    if let Some(f) = file.map(str::trim).filter(|f| !f.is_empty()) {
        // any file of the space a commit touched (rows under data/ too), never one outside it
        let f = f.replace('\\', "/");
        if f.starts_with('/') || f.split('/').any(|p| p == ".." || p.is_empty()) {
            return Err(format!("`{}` is not a file of this space", f));
        }
        let spec = format!(":(literal){}", f);
        let diff = shown_diff(&here, Some(&parent), &full, &spec).map_err(quiet)?;
        j["file"] = json!(f);
        j["diff"] = json!(capped(diff));
        return Ok(j);
    }
    let names = h.changed(&here, &parent, &full, ".", true, How::Asked).map_err(quiet)?;
    let listed: Vec<(String, &str)> = names.into_iter().map(|(st, path)| (path, match st { 'A' => "added", 'D' => "removed", _ => "changed" })).collect();
    if listed.len() <= SHOW_INLINE {
        // as before: the whole diff in one answer (a merge: what it brought in)
        let diff = if parents.len() > 1 { shown_diff(&here, Some(&parent), &full, ".") } else { shown_diff(&here, None, &full, ".") }.map_err(quiet)?;
        j["diff"] = json!(capped(diff));
        return Ok(j);
    }
    // a large commit: its files first, a page at a time, with each one's added and removed lines
    let page: Vec<&(String, &str)> = listed.iter().skip(offset).take(SHOW_FILES).collect();
    let counts = if page.is_empty() { Default::default() } else { h.numstat(&here, &parent, &full, &page.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>()) };
    let rows: Vec<Json> = page
        .iter()
        .map(|(p, st)| {
            let (a, d) = counts.get(p).cloned().unwrap_or_default();
            json!({ "file": p, "status": st, "added": a, "removed": d })
        })
        .collect();
    j["paged"] = json!(true);
    j["files_total"] = json!(listed.len());
    j["offset"] = json!(offset);
    j["next"] = if offset + SHOW_FILES < listed.len() { json!(offset + SHOW_FILES) } else { Json::Null };
    j["files"] = json!(rows);
    Ok(j)
}

/// A change of this space's history by its id, and the one before it on its line (`None`: it is the first).
pub(crate) fn commit_and_before(root: &Path, hash: &str) -> Result<(String, Option<String>), String> {
    let repo = git_root(root).map_err(|e| root_error(e, silent_read))?.ok_or_else(|| "this space has no history yet".to_string())?;
    let full = resolve_commit(&repo, hash, How::Asked)?;
    let meta = history::current().log(&repo, &LogAsk { rev: &full, limit: Some(1), ..Default::default() }, How::Asked).map_err(|e| if is_silent(&e) { silent_read() } else { e })?;
    Ok((full, meta.into_iter().next().and_then(|m| m.parents.into_iter().next())))
}

/// Three-way merge of one file: `ours` with the change from `base` to `theirs` laid on top
/// (`git merge-file`, or the built-in's own). `None` when the two clash.
pub(crate) fn merge3(ours: &str, base: &str, theirs: &str) -> Option<String> {
    history::current().merge3(ours, base, theirs)
}

/// Whether `hash` is one of the changes History lists: on main's own line, not a commit of a draft or a
/// proposal, merged or not. A server that requires a review undoes only these (#108): undoing a
/// commit of a draft could write to main what nobody accepted.
pub fn on_main(root: &Path, hash: &str) -> Result<bool, String> {
    let repo = git_root(root).map_err(|e| root_error(e, git_silent_save))?.ok_or_else(|| "this space has no history to undo from".to_string())?;
    let full = resolve_commit(&repo, hash, How::Plain)?;
    let line = history::current().log(&repo, &LogAsk { rev: "HEAD", first_parent: true, ..Default::default() }, How::Plain)?;
    Ok(line.iter().any(|e| e.id == full))
}

/// Undo one change: every file it touched goes back to how it was just
/// before it, through the same gate as a save (compiled with the files in
/// place, refused on errors), committed as "Undo: <message>". A file that
/// changed again since keeps those later edits (`lineup`): merged line by line, or by
/// value when the lines clash; when the edits really overlap, nothing is written
/// and the reason says which file and what in it.
pub fn undo(root: &Path, cfg: EditConfig, before: &Report, hash: &str, via: &str) -> Outcome {
    let repo = match git_root(root) {
        Ok(Some(r)) => r,
        Ok(None) => return Outcome::refuse("", "this space has no history to undo from"),
        Err(e) => return Outcome::refuse("", root_error(e, git_silent_save)),
    };
    let h = history::current();
    let full = match resolve_commit(&repo, hash, How::Plain) {
        Ok(h) => h,
        Err(e) => return Outcome::refuse("", e),
    };
    let subject = h.log(&repo, &LogAsk { rev: &full, limit: Some(1), ..Default::default() }, How::Plain).ok().and_then(|l| l.into_iter().next()).map(|e| e.subject).unwrap_or_default();
    let parent = format!("{}^", full);
    if h.verify(&repo, &parent, How::Plain) != Some(true) {
        return Outcome::refuse("", format!("'{}' is where this history starts; there is nothing before it to go back to", subject));
    }
    let root_c = canon(root);
    let scope = root_c.to_string_lossy().to_string();
    let listed = match h.changed(&repo, &parent, &full, &scope, false, How::Plain) {
        Ok(s) => s,
        Err(e) => return Outcome::refuse("", e),
    };
    let blob = |rev: &str, path: &str| h.blob(&repo, rev, path, How::Plain).ok().flatten().map(|b| String::from_utf8_lossy(&b).to_string());
    let mut changes: Vec<(String, Option<String>)> = Vec::new();
    for (status, path) in &listed {
        let path = path.as_str();
        let rel = match repo.join(path).strip_prefix(&root_c) {
            Ok(r) => r.to_string_lossy().replace('\\', "/"),
            Err(_) => continue,
        };
        if safe_rel_path(&rel).is_err() {
            return Outcome::refuse(&rel, format!("'{}' also changed {}, which the page does not edit; undo it with git revert {} in a terminal", subject, rel, &full[..7.min(full.len())]));
        }
        let then = if *status == 'D' { None } else { blob(&full, path) };
        let was = if *status == 'A' { None } else { blob(&parent, path) };
        let now = std::fs::read_to_string(repo.join(path)).ok();
        // grades go back with the facts they graded, entry by entry; never a reason to refuse
        if is_trust_file(&rel) {
            let target = if now == then { was } else { trust::merge_undo(now.as_deref(), then.as_deref(), was.as_deref()) };
            if target != now {
                changes.push((rel, target));
            }
            continue;
        }
        let target = if now == then {
            was
        } else if now == was {
            continue; // already back as it was
        } else {
            match (&now, &then, &was) {
                (Some(n), Some(t), Some(w)) => match crate::lineup::line_up(n, t, w) {
                    Ok(m) => Some(m),
                    Err(c) => {
                        let what = if c.0.is_empty() { String::new() } else { format!(" ({})", c.0) };
                        return Outcome::refuse(&rel, format!("{} has changed since '{}' in the same lines{}, so it cannot be put back by itself; undo the newer change first, or edit the file", rel, subject, what));
                    }
                },
                _ => return Outcome::refuse(&rel, format!("{} was created or removed again since '{}'; undo the newer change first", rel, subject)),
            }
        };
        if target.is_none() && now.is_none() {
            continue;
        }
        changes.push((rel, target));
    }
    if changes.is_empty() {
        return Outcome::refuse("", format!("nothing to undo: the files already look as they did before '{}'", subject));
    }
    let summary = format!("Undo: {}", subject);
    let name = if subject.is_empty() { full[..7.min(full.len())].to_string() } else { subject.clone() };
    apply_files(root, cfg, before, &changes, &Note { via, summary: &summary, keep_grades: true, ..Default::default() }, Some(("undo", &name)))
}

/// Commit every change under `root` (one space, or the whole spaces folder).
pub fn git_commit_all(root: &Path, message: &str) -> Result<String, String> {
    let repo = git_root(root).map_err(|e| root_error(e, git_silent_save))?.ok_or_else(|| "not inside a git repository".to_string())?;
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let scope = root.canonicalize().map_err(|e| e.to_string())?.to_string_lossy().to_string();
    ignore_private_below(root);
    let msg = if message.trim().is_empty() { "Update the ontology" } else { message.trim() };
    // A machine with no git identity (a fresh server, the Docker image) commits
    // as Lorefile, as the other commit paths do, instead of failing.
    let ask = history::CommitAsk { paths: std::slice::from_ref(&scope), author: None, committer: None, message: msg, skip_same: false };
    history::current().commit(&repo, &ask)?.ok_or_else(|| "nothing to commit".to_string())
}

/// The ontology's own repository, or a sentence on why sharing is not done from here.
pub(crate) fn own_repo(root: &Path, spaces_root: &Path) -> Result<PathBuf, String> {
    match home(root, spaces_root) {
        Home::Own(r) => Ok(r),
        Home::Other(r) => Err(format!("this space lives inside the repository at {}; share that repository with git there", r.display())),
        Home::Nowhere => Err("this space has no history yet: start it first (Settings, Start history)".into()),
        Home::NoGit => Err(NO_GIT_TO_SHARE.into()),
        Home::Unknown => Err(git_silent_save()),
        Home::Unreadable(why) => Err(why),
    }
}

/// With no git program, and a build without the built-in (no release), there is no history: what Share says.
const NO_GIT_TO_SHARE: &str = "git was not found on this computer, so this space has no history to share: install git, or use the Lorefile download, which needs no git program";

/// Point `origin` at `url`, any address git accepts: SSH, HTTPS, or a folder
/// holding a bare repository. Nothing is sent yet and nothing is stored but
/// the address; the person's own git login is used when pushing.
pub fn git_set_remote(root: &Path, spaces_root: &Path, url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("paste the address of an empty repository, e.g. https://github.com/you/brand-two.git".into());
    }
    if url.starts_with('-') || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("that does not look like a git address: no spaces, and it cannot start with a dash".into());
    }
    let repo = own_repo(root, spaces_root)?;
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let h = history::current();
    let was = h.remote_url(&repo, How::Plain).ok();
    h.set_remote(&repo, url)?;
    // what this repository remembers of the old address no longer describes the remote: Push's
    // look (#60) asks the remote itself, and the Share card's counts start again from nothing
    if was.as_deref().is_some_and(|w| w.trim() != url) {
        // each as best it can (a symbolic `origin/HEAD` names no commit of its own): the look never
        // reads them
        for r in h.refs(&repo, &["refs/remotes/origin".to_string()]).unwrap_or_default() {
            let _ = h.delete_ref(&repo, &r.name, &r.id);
        }
    }
    Ok(connected_words(url, history::shell::git_present() == Some(true)))
}

/// What Connect answers. An ssh address with no git program here is said now, not at the first
/// Push (#54, ontology review 5).
fn connected_words(url: &str, git_program: bool) -> String {
    let connected = format!("Connected to {}. Push to send the history there.", remote_label(url).1);
    if history::TAKES_TOKEN && is_ssh_address(url) && !git_program {
        return format!("{} There is no git program on this computer, though, and Push and Pull over ssh need one: use the https address, with a token, instead.", connected);
    }
    connected
}

/// Whether the space's history has a remote to push to (`origin`): what W161 asks. False with no
/// git, no history, or no remote.
///
/// Only a history Lorefile shares counts: the space's own repository, or a folder of spaces'
/// whose top is the space's parent. A space that sits deeper inside some other repository (a
/// project that keeps a space among its files, this repository's test spaces) is shared by that
/// project's own git, not by Share.
pub fn has_remote(root: &Path) -> bool {
    match git_root(root) {
        Ok(Some(repo)) => {
            let here = canon(root);
            (repo == here || here.parent() == Some(repo.as_path())) && history::current().remote_url(&repo, How::Plain).is_ok_and(|u| !u.trim().is_empty())
        }
        _ => false,
    }
}

/// The address a Push with no token sends to (`origin`, after the git program's `insteadOf` and
/// `pushurl` when that program pushes), with no user name or password (`without_sign_in`), for a
/// history Lorefile shares (as `has_remote` counts one); `None` with no history, no remote, or
/// another project's repository. The git program is asked with the read limit, and when it doesn't
/// answer the address is the one as written.
#[cfg(feature = "git-builtin")]
pub fn share_address(root: &Path) -> Option<String> {
    let repo = git_root(root).ok()??;
    let here = canon(root);
    if repo != here && here.parent() != Some(repo.as_path()) {
        return None;
    }
    // the address the next Push with no token sends to, as the history that pushes reads it (#54,
    // the second security review, item 1): the git program follows the folder's `insteadOf` and
    // `pushurl`; the built-in reads the address as written
    let net = history::net(None);
    let url = net.remote_url(&repo, How::Asked).ok().filter(|u| !u.trim().is_empty())?;
    let sends = net.push_urls(&repo, &url, How::Asked).into_iter().next().unwrap_or(url);
    Some(without_sign_in(&sends))
}

/// What git carries of a space's `private/` folder (#34): what W161 names when the space's
/// history has a remote.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Carried {
    /// Files git tracks: a push carries them.
    pub tracked: Vec<String>,
    /// Files git neither tracks nor ignores: the next commit takes them.
    pub untracked: Vec<String>,
}

/// The files under the space's `private/` folder that git tracks or would add, asked in one
/// read-only call in the space's folder, so each path reads `private/…`. Empty, with no process
/// started, when the space has no `private` folder; empty too when git is not there, does not
/// answer, or the folder is in no repository: it never fails a validate. It does not ask about the
/// remote: the caller does (`has_remote`).
pub fn private_carried(root: &Path) -> Carried {
    if !root.join(crate::private::FOLDER.trim_end_matches('/')).is_dir() {
        return Carried::default();
    }
    history::current().carried(root)
}

/// `git ls-files -t -z`'s answer: records split at NUL, each `<tag> <path>`. Tag `?` is a file git
/// would add; any other (`H`, `S`, `M`…) one it tracks. Paths with `/` on every system, sorted,
/// each once.
pub(crate) fn parse_carried(out: &str) -> Carried {
    let mut c = Carried::default();
    for rec in out.split('\0').filter(|r| !r.is_empty()) {
        let Some((tag, path)) = rec.split_once(' ') else { continue };
        let path = path.replace('\\', "/");
        if path.is_empty() {
            continue;
        }
        if tag == "?" {
            c.untracked.push(path);
        } else {
            c.tracked.push(path);
        }
    }
    for list in [&mut c.tracked, &mut c.untracked] {
        list.sort();
        list.dedup();
    }
    c
}

// --- Push refuses to send private definitions (#60) ---
//
// W161 warns in `validate`, which is easy to miss; Push is the moment a definition leaves this
// computer and stays in the remote's history. So Push first asks what it would send: the
// `private: true` definitions in the files at the tip (what anyone who clones reads), those in an
// older version of a file that a commit it sends still carries, and the files under a space's
// `private/` folder in its commits. Any of them refuses the push, unless a person says "Push
// anyway" with their name, which the activity log records with the counts only.

/// How long Push's look at what it would send may take: as long as the push itself (`git_net`).
const PUSH_CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// The most items a refusal names one by one; the rest are counted (the Share card lists them all).
const REFUSAL_LINES: usize = 12;

/// A `private: true` definition a Push would send (#60).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    /// Its space's folder from the repository's top: `""` for a space at the top.
    pub space: String,
    /// It is in the space Push was pressed in.
    pub here: bool,
    /// How a message names it (`private::Item::words`): `Therapist`, `Order.internal_note`.
    pub words: String,
    /// Its kind as a person reads it: `entity`, `field`, `word`…
    pub kind: &'static str,
    /// Its name in the private set: `Order.internal_note`, `Clients / Billing`.
    pub name: String,
    /// The file it is written in, from its space's folder, with `/` between folders.
    pub file: String,
    /// Only in a commit the push sends: the files at the tip no longer show it (it moved to
    /// `private/` or was removed since).
    pub earlier: bool,
    /// The remote has its file, in an older version: this push sends the new one.
    pub changed: bool,
}

/// A file under a space's `private/` folder that a Push would send (#60).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedFile {
    /// Its space's folder from the repository's top: `""` for a space at the top.
    pub space: String,
    /// It is in the space Push was pressed in.
    pub here: bool,
    /// From its space's folder: `private/notes.yaml`.
    pub file: String,
    /// Only in a commit the push sends: the tip no longer holds it.
    pub earlier: bool,
    /// The remote has it, in an older version: this push sends the new one. With `earlier`: git
    /// still tracks the file, and a commit this push sends holds another version of it.
    pub changed: bool,
    /// Its space's `.gitignore` already keeps `private/` out: a commit took the file in anyway (a
    /// page edit before 0.4.4 did), so the fix is not that line.
    pub ignored: bool,
}

/// What a Push would carry that is meant to stay on this computer (#60): what `private_in_push`
/// finds. Empty when nothing private travels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Travel {
    /// The `private: true` definitions in files Share pushes.
    pub keyed: Vec<Keyed>,
    /// The files under `private/`.
    pub files: Vec<CarriedFile>,
    /// Pushed files that may say `private: true` and could not be read (bad YAML, an unknown key):
    /// Push can't tell what in them is private, so it doesn't send them unasked.
    pub unreadable: Vec<CarriedFile>,
    /// The commit the commits not yet pushed can be folded onto (`git reset --soft`): the pushed
    /// branch on the remote (the first address), or, for a new branch, the newest commit this one
    /// shares with what the remote holds.
    pub base: Option<String>,
    /// Every address answered with no ref at all: a first push, where starting the history again is
    /// the only way to fold unpushed commits (the card shows those commands then, and only then).
    pub remote_empty: bool,
    /// Push can't tell what would leave, so it lists nothing and sends nothing: a remote ahead of
    /// this copy ("Pull first, then push"), or one it couldn't reach. Its words.
    pub stop: Option<String>,
}

/// "1 file", "2 files".
fn count_of(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {}", one)
    } else {
        format!("{} {}s", n, one)
    }
}

impl Travel {
    /// Nothing private travels.
    pub fn is_empty(&self) -> bool {
        self.keyed.is_empty() && self.files.is_empty() && self.unreadable.is_empty() && self.stop.is_none()
    }

    /// "1 private definition and 0 files under private/": what an activity line says of a Push
    /// anyway, never a name (more than the owner read that log).
    pub fn counts(&self) -> String {
        if self.unreadable.is_empty() {
            format!("{} and {} under private/", count_of(self.keyed.len(), "private definition"), count_of(self.files.len(), "file"))
        } else {
            format!("{}, {} under private/ and {} that could not be read", count_of(self.keyed.len(), "private definition"), count_of(self.files.len(), "file"), count_of(self.unreadable.len(), "file"))
        }
    }

    /// The refusal: the counts first, then one line per item with its fix in W161's words, then
    /// how to push all the same. Names appear here only, which the owner reads.
    pub fn words(&self) -> String {
        let mut what = Vec::new();
        if !self.keyed.is_empty() {
            what.push(count_of(self.keyed.len(), "private definition"));
        }
        if !self.files.is_empty() {
            what.push(format!("{} under private/", count_of(self.files.len(), "file")));
        }
        if !self.unreadable.is_empty() {
            what.push(format!("{} that could not be read", count_of(self.unreadable.len(), "file")));
        }
        let mut lines = vec![format!("Push refused: {} would leave this computer. Nothing was sent.", what.join(" and "))];
        let items: Vec<String> = self.keyed.iter().map(keyed_line).chain(self.files.iter().map(file_line)).chain(self.unreadable.iter().map(unreadable_line)).collect();
        let n = items.len();
        lines.extend(items.into_iter().take(REFUSAL_LINES));
        if n > REFUSAL_LINES {
            lines.push(format!("…and {} more (Settings › Share lists them all).", n - REFUSAL_LINES));
        }
        lines.push("To send it all the same, press Push anyway on the page (Settings › Share) and give your name: the activity log records who decided.".into());
        lines.join("\n")
    }

    /// The items as the Share card draws them, in the shapes `private::share_json` gives: `travel`
    /// (`words`, `kind`, `name`, `file`; `space` for a definition in another space of the same
    /// repository, `earlier` for one only an older commit has) and `carried` (`tracked` and
    /// `untracked` as Share lists them, `earlier` for a file only an older commit has, and
    /// `elsewhere` for files of the other spaces in a folder of spaces).
    pub fn json(&self) -> Json {
        let travel: Vec<Json> = self
            .keyed
            .iter()
            .map(|k| {
                let mut j = json!({ "words": k.words, "kind": k.kind, "name": k.name, "file": k.file });
                if !k.here {
                    j["space"] = json!(k.space);
                }
                if k.earlier {
                    j["earlier"] = json!(true);
                }
                if k.changed {
                    j["changed"] = json!(true);
                }
                j
            })
            .collect();
        let here = |earlier: bool| self.files.iter().filter(|f| f.here && f.earlier == earlier).map(|f| f.file.clone()).collect::<Vec<_>>();
        let elsewhere: Vec<Json> = self.files.iter().filter(|f| !f.here).map(|f| json!({ "space": f.space, "file": f.file, "earlier": f.earlier })).collect();
        let changed: Vec<String> = self.files.iter().filter(|f| f.here && f.changed).map(|f| f.file.clone()).collect();
        let ignored = self.files.iter().any(|f| f.here && f.ignored);
        let unreadable: Vec<Json> = self
            .unreadable
            .iter()
            .map(|f| {
                let mut j = json!({ "file": f.file });
                if !f.here {
                    j["space"] = json!(f.space);
                }
                if f.earlier {
                    j["earlier"] = json!(true);
                }
                j
            })
            .collect();
        json!({ "travel": travel, "carried": { "tracked": here(false), "untracked": [], "earlier": here(true), "changed": changed, "ignored": ignored, "elsewhere": elsewhere }, "unreadable": unreadable, "base": self.base, "remote_empty": self.remote_empty })
    }
}

/// "In brand-two: " for an item of another space in the same repository; "" for this one's.
fn elsewhere_words(space: &str, here: bool) -> String {
    match (here, space.is_empty()) {
        (true, _) => String::new(),
        (false, true) => "In the repository's top folder: ".into(),
        (false, false) => format!("In {}: ", space),
    }
}

/// One refusal line for a definition: W161's sentence and its fix.
fn keyed_line(k: &Keyed) -> String {
    let at = elsewhere_words(&k.space, k.here);
    if k.earlier {
        format!("{}{} is private, and a commit this push sends has it in {}, so the remote would get it even though the files here no longer do: take it out of those commits with git in a terminal, or push anyway.", at, sentence(&k.words), k.file)
    } else if k.changed {
        format!("{}{} is private, and {} has changed since the remote last got it, so this push would send the new version: move the file to private/, or turn `private` off.", at, sentence(&k.words), k.file)
    } else {
        format!("{}{} is private and {} is a file Push sends: move the file to private/, or turn `private` off.", at, sentence(&k.words), k.file)
    }
}

/// One refusal line for a file under `private/`: W161's fix for a tracked file.
fn file_line(f: &CarriedFile) -> String {
    let at = elsewhere_words(&f.space, f.here);
    let folder = if f.here { "this space's folder".to_string() } else if f.space.is_empty() { "the repository's top folder".to_string() } else { format!("the folder {}", f.space) };
    if f.ignored && !f.earlier {
        return format!("{}git tracks {} even though .gitignore lists /private/: a commit took it in anyway (a page edit before 0.4.4 did). In {}, run `git rm -r --cached private` and commit; the commit that took it in still travels until it is rewritten (git rebase), or push anyway.", at, f.file, folder);
    }
    if f.earlier && f.changed {
        format!("{}A commit this push sends holds a version of {} that the remote doesn't have, even though the files here no longer do: take it out of those commits with git in a terminal, or push anyway.", at, f.file)
    } else if f.earlier {
        format!("{}A commit this push sends adds {}, so the remote would get it even though git no longer tracks it: take it out of those commits with git in a terminal, or push anyway.", at, f.file)
    } else if f.changed {
        format!("{}git tracks {}, and it has changed since the remote last got it, so a push carries the new version: in {}, add the line /private/ to .gitignore, run `git rm -r --cached private`, and commit.", at, f.file, folder)
    } else {
        format!("{}git tracks {}, so a push carries it: in {}, add the line /private/ to .gitignore, run `git rm -r --cached private`, and commit.", at, f.file, folder)
    }
}

/// One refusal line for a pushed file that may say `private: true` and could not be read.
fn unreadable_line(f: &CarriedFile) -> String {
    let at = elsewhere_words(&f.space, f.here);
    if f.earlier {
        format!("{}A commit this push sends has a version of {} that could not be read and may hold a `private: true` definition: take it out of those commits with git in a terminal, or push anyway.", at, f.file)
    } else {
        format!("{}{} could not be read, and it may hold a `private: true` definition, so Push can't tell what in it is private: fix it (`lorefile validate` names the error), move it to private/, or push anyway.", at, f.file)
    }
}

/// What a Push from `root` would send that is meant to stay on this computer (#60). Asked of
/// `git_root(root)`, the repository Push sends, as a whole: every folder at HEAD that holds a
/// manifest is a space, at any depth (a folder of spaces, a project that keeps spaces deep inside
/// it), and each is looked at as the push would send it:
///
/// - each definition that says `private: true` in a file Share pushes, in
///   HEAD's tree compiled through the loader: W161's first list (`private::leaving`), on what
///   the push sends rather than on the folder;
/// - each such definition in an older version of a pushed file that a commit the push sends
///   carries, when HEAD no longer shows it (moved to `private/` or removed since; one made shared
///   since is not listed): the remote would get that commit too;
/// - each file under a space's `private/` folder that HEAD's tree holds (git tracks it), or that a
///   commit the push sends adds or changes, even if a later commit removed it.
///
/// The commits the push sends: those HEAD has that some push address lacks, asked of each address
/// itself (`remote_has`: `git ls-remote` through Push's guarded transport), never of what this
/// repository remembers of it (`refs/remotes/origin/*` go stale when the address changes, the
/// remote is made again, or `remote.origin.pushurl` points elsewhere). An address that can't be
/// asked can't be looked past: Push stops and says why. The questions go through the history
/// (`History::remote_refs`, `commits_held`, `tree_blobs`, `walk_minus`, `added_blobs`,
/// `blob_texts`, `merge_base_any`), so the git program and the built-in (#54) answer the same:
/// read-only, with the git program under `QUIET` (no transport, no fsmonitor, no signature program),
/// literal pathspecs and no replace objects; files are read as git holds them, through no filter.
/// The remote is asked as the push will be: the git program's push addresses, or the built-in's
/// shown address with its token rule. It takes no lock (Push holds the repository's).
/// `Unanswered::TimedOut` after 90 seconds, `Unanswered::Failed` when git could not say; Push sends
/// nothing it could not check.
///
/// `git_push` asks the same (with the repository locked across the look and the push): call
/// `git_push(root, anyway)` or `git_push_with`, the one door, rather than this and a push of your own.
#[cfg(test)]
pub fn private_in_push(root: &Path) -> Result<Travel, Unanswered> {
    let repo = match git_root(root) {
        Ok(Some(r)) => r,
        Ok(None) => return Err(Unanswered::Failed("this space is not inside a git repository".into())),
        // git's 5-second limit, not the look's 90 seconds: said as git's own words
        Err(e) => return Err(Unanswered::Failed(e)),
    };
    let net = history::net(None);
    let url = net.remote_url(&repo, How::Plain).ok();
    private_in_push_in(&repo, root, net, url.as_deref(), None)
}

/// `private_in_push` for the space at `root` in `repo`, asking the remote as the push will: `net`
/// is the history that then pushes to `url` with `token` (`git_push_with` decides both once, so the
/// look and the push can't part ways): the git program's push addresses, or the built-in's `url`.
fn private_in_push_in(repo: &Path, root: &Path, net: &dyn history::History, url: Option<&str>, token: Option<&str>) -> Result<Travel, Unanswered> {
    // no address yet: as an empty remote, every commit is looked at
    let urls = url.map(|u| net.push_urls(repo, u, How::Plain)).unwrap_or_default();
    let until = std::time::Instant::now() + PUSH_CHECK_WAIT;
    let has = remote_has(repo, net, token, &urls, until)?;
    // what Push can't tell, it doesn't guess: nothing is listed, so the card shows no commands
    if let Some(why) = has.iter().find_map(|h| h.unreachable.clone()) {
        // the settings Push left out last, as on every failed Push (the git program's guard)
        let said = format!("{} Push couldn't reach the remote to check what it has, so nothing was sent.", why);
        return Ok(Travel { stop: Some(net.with_left_out(repo, said)), ..Travel::default() });
    }
    if has.iter().any(|h| h.ahead) {
        return Ok(Travel { stop: Some("The shared copy has changes this space does not have yet. Pull first, then push.".into()), ..Travel::default() });
    }
    travel_in(repo, root, &has, until)
}


/// What one address a push sends to already has (#60).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteHas {
    /// The address.
    pub url: String,
    /// The commits its refs name that this repository holds too: what the push need not send.
    pub tips: Vec<String>,
    /// The commit its `refs/heads/<branch>` (the branch Push updates) names, when this repository
    /// holds it: the files anyone who clones it reads.
    pub branch_tip: Option<String>,
    /// Its branch names a commit this repository doesn't hold: someone pushed first, so the push
    /// would be refused, and Push can't tell what the remote has. "Pull first, then push."
    pub ahead: bool,
    /// It answered with no ref at all: an empty repository, a first push.
    pub empty: bool,
    /// It could not be asked: why, in words (`in_words`). Push can't tell what it has.
    pub unreachable: Option<String>,
}

/// Ask each address what it has (#60): `History::remote_refs` through Push's own transport (the git
/// program's `ls-remote` with its guard, for a folder address git's own upload-pack; the built-in's
/// with the token rule and its 90 s limit). Only the commits this repository holds count. Three answers are kept apart (the re-check's new
/// problem 2): an address that answered (empty, or with a branch held here or not), one whose
/// branch is at a commit not held here (`ahead`), and one that could not be asked (`unreachable`:
/// no network, no login, not there yet, or one that starts with a dash).
fn remote_has(repo: &Path, net: &dyn history::History, token: Option<&str>, urls: &[String], until: std::time::Instant) -> Result<Vec<RemoteHas>, Unanswered> {
    let h = history::current();
    let branch = h.symbolic_head(repo).ok().and_then(|r| r.strip_prefix("refs/heads/").map(str::to_string)).unwrap_or_default();
    let mut out = Vec::new();
    for url in urls {
        if url.starts_with('-') {
            out.push(RemoteHas { url: url.clone(), unreachable: Some(format!("The push address under Share ({}) starts with a dash, so Lorefile doesn't ask it.", without_sign_in(url))), ..Default::default() });
            continue;
        }
        let named: Vec<(String, String)> = match net.remote_refs(repo, url, &remote_label(url).0, token) {
            Ok(refs) => refs.into_iter().filter(|(oid, _)| oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit())).collect(),
            Err(words) => {
                out.push(RemoteHas { url: url.clone(), unreachable: Some(words), ..Default::default() });
                continue;
            }
        };
        // which of them this repository holds, as commits (a tag peeled to its commit)
        let mut ids: Vec<&str> = named.iter().map(|(o, _)| o.as_str()).collect();
        ids.sort();
        ids.dedup();
        let ids: Vec<String> = ids.into_iter().map(str::to_string).collect();
        let held = if ids.is_empty() { Default::default() } else { h.commits_held(repo, &ids, until)? };
        let mut tips: Vec<String> = held.values().cloned().collect();
        tips.sort();
        tips.dedup();
        let want = format!("refs/heads/{}", branch);
        let named_tip = if branch.is_empty() { None } else { named.iter().find(|(_, n)| *n == want).map(|(o, _)| o.clone()) };
        let branch_tip = named_tip.as_ref().and_then(|o| held.get(o).cloned());
        let ahead = named_tip.is_some() && branch_tip.is_none();
        out.push(RemoteHas { url: url.clone(), tips, branch_tip, ahead, empty: named.is_empty(), unreachable: None });
    }
    Ok(out)
}

/// A path with `/` between folders, as git writes it.
fn slashed(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/")
}

/// A path git wrote (`types/people.yaml`) as the loader names the file: its overrides' key.
fn loader_key(p: &str) -> String {
    p.split('/').collect::<PathBuf>().to_string_lossy().to_string()
}

/// Whether the loader reads this file of a space (its path from the space's folder): YAML, and no
/// folder or file named `data` or `target` or starting with a dot on the way (`loader::load_with`).
pub(crate) fn loader_reads(inner: &str) -> bool {
    let skipped = |name: &str| name == "data" || name.starts_with('.') || name == "target";
    (inner.ends_with(".yaml") || inner.ends_with(".yml")) && !inner.split('/').any(skipped)
}

/// The YAML files the loader reads in `dir` (as `loader::load_with` walks it), by their key.
pub(crate) fn disk_yaml(dir: &Path) -> Vec<String> {
    let Ok(root) = dir.canonicalize() else { return Vec::new() };
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(&root).sort_by_file_name().into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        !(name == "data" || name.starts_with('.') || name == "target")
    }) {
        let Ok(entry) = entry else { continue };
        let ext = entry.path().extension().and_then(|e| e.to_str()).unwrap_or("");
        if entry.file_type().is_file() && (ext == "yaml" || ext == "yml") {
            out.push(entry.path().strip_prefix(&root).unwrap_or(entry.path()).to_string_lossy().to_string());
        }
    }
    out
}

/// `ls-tree -r -z` read back: each blob's id and path (submodules and links left out). The git
/// program's `History::tree_blobs`.
pub(crate) fn parse_tree(out: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(out);
    let mut found = Vec::new();
    for rec in text.split('\0').filter(|r| !r.is_empty()) {
        let Some((meta, path)) = rec.split_once('\t') else { continue };
        let parts: Vec<&str> = meta.split(' ').collect();
        if let [mode, "blob", oid] = parts[..] {
            if mode != "120000" {
                found.push((oid.to_string(), path.to_string()));
            }
        }
    }
    found
}

/// `log --raw -z --format=` read back: each file a commit adds or changes, with its new id (a
/// submodule left out). Records are `:<modes> <ids> <status>` then the path, at NUL. The git
/// program's `History::added_blobs`.
pub(crate) fn parse_raw(out: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(out);
    let mut found = Vec::new();
    let mut parts = text.split('\0');
    while let Some(meta) = parts.next() {
        let Some(meta) = meta.trim_start_matches('\n').strip_prefix(':') else { continue };
        let Some(path) = parts.next() else { break };
        let f: Vec<&str> = meta.split(' ').collect();
        if let [_, dst_mode, _, dst, _] = f[..] {
            if dst_mode != "160000" && dst_mode != "120000" && dst.bytes().any(|b| b != b'0') {
                found.push((dst.to_string(), path.to_string()));
            }
        }
    }
    found
}

/// Whether a file's text may hold a `private: true` definition: it has the letters `private`
/// anywhere, or a backslash (a double-quoted key may spell them with escapes, `"pri\u0076ate"`).
/// A cheap look before a compile, and nothing more: a value tagged `!!bool`, flow style, a quoted
/// key and a `{{param}}` all still have the letters.
fn says_private(text: &str) -> bool {
    text.contains("private") || text.contains('\\')
}

/// The space at `dir` compiled with `ov` laid over its folder (a space no longer in the folder, from
/// an empty folder of its own).
fn compile_over(dir: &Path, ov: &Overrides) -> Result<Ontology, Unanswered> {
    let load = |d: &Path| loader::load_with(d, ov).map(Ontology::from_raw).map_err(|e| Unanswered::Failed(format!("{:#}", e)));
    if dir.is_dir() {
        return load(dir);
    }
    // a name nobody can guess, and a folder made new (never one already there): on a shared temp
    // folder another user can't lay files in it first (the 0.4.4 review's item 8)
    use std::hash::BuildHasher as _;
    let mut made = None;
    for _ in 0..8 {
        let n = std::collections::hash_map::RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now()));
        let p = std::env::temp_dir().join(format!("lorefile-push-look-{:016x}", n));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                made = Some(p);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Unanswered::Failed(e.to_string())),
        }
    }
    let tmp = made.ok_or_else(|| Unanswered::Failed("could not make an empty folder to read the space in".into()))?;
    let r = load(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// Every name that some version of the repository's shared files called private and no file shows
/// now (#99): what a list of past changes masks beside today's. Push's own look, over every commit.
/// An error, in words, when it can't be told for this space: a version of a file that could not be
/// read, or one that holds a file of its `private/`, whose names this look doesn't read.
pub(crate) fn once_private(root: &Path) -> Result<Vec<String>, String> {
    let Some(repo) = git_root(root)? else { return Ok(Vec::new()) };
    let seen = travel_in(&repo, root, &[], std::time::Instant::now() + PUSH_CHECK_WAIT).map_err(|e| match e {
        Unanswered::TimedOut => "it took longer than 90 seconds".to_string(),
        Unanswered::Failed(why) => why,
    })?;
    // of this space's own files: a change that touched a neighbour's is never told in its words
    if seen.files.iter().any(|f| f.here) {
        return Err("an older version holds a file of private/".into());
    }
    if let Some(f) = seen.unreadable.iter().find(|f| f.here) {
        return Err(format!("a version of {} could not be read", f.file));
    }
    let mut names: Vec<String> = Vec::new();
    for k in &seen.keyed {
        let own = k.name.rsplit(['.', '/']).next().unwrap_or("").trim();
        names.extend([k.name.as_str(), own].into_iter().filter(|n| n.chars().count() >= 3).map(str::to_string));
    }
    // the longest first: `Order.internal_note` before `internal_note`
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    names.dedup();
    Ok(names)
}

/// Of these older versions of files, the texts that may say `private`. Every one is read, or it is an
/// error, but a few at a time, and the others are let go: thousands of versions of a large file never
/// fill the memory (#99's engineer review).
fn older_that_say_private(h: &dyn history::History, repo: &Path, ids: &[String], until: std::time::Instant) -> Result<std::collections::HashMap<String, String>, Unanswered> {
    const AT_ONCE: usize = 50;
    let mut out = std::collections::HashMap::new();
    for some in ids.chunks(AT_ONCE) {
        let got = h.blob_texts(repo, some, until)?;
        if let Some(gone) = some.iter().find(|o| !got.contains_key(*o)) {
            return Err(Unanswered::Failed(format!("git could not read the file {}", gone)));
        }
        out.extend(got.into_iter().filter(|(_, t)| says_private(t)));
    }
    Ok(out)
}

/// `private_in_push` for the space at `root` in `repo`, stopped at `until`.
fn travel_in(repo: &Path, root: &Path, has: &[RemoteHas], until: std::time::Instant) -> Result<Travel, Unanswered> {
    let h = history::current();
    // no commit yet: nothing to send (the push says so in its own words)
    match h.verify(repo, "HEAD^{commit}", How::Plain) {
        Some(true) => {}
        Some(false) => return Ok(Travel::default()),
        None => return Err(Unanswered::TimedOut),
    }
    let here = canon(root);
    let rel = here.strip_prefix(repo).map(slashed).unwrap_or_default();
    // the whole tree at HEAD: a push sends every folder of the repository
    let tree = h.tree_blobs(repo, "HEAD", until)?;
    // the spaces it carries: every folder at HEAD that holds a manifest, at any depth (the 0.4.4
    // review's item 5), under any folder name (`data`, `target`, a dot: the loader skips those only
    // inside a space), the outermost of them (a manifest inside a space is that space's file); and
    // this one, whatever HEAD holds of it
    let mut found: Vec<String> = tree
        .iter()
        .filter_map(|(_, p)| {
            let (dir, file) = p.rsplit_once('/').unwrap_or(("", p.as_str()));
            matches!(file, "ontology.yaml" | "ontology.yml").then(|| dir.to_string())
        })
        .collect();
    found.sort();
    found.dedup();
    let mut spaces: Vec<String> = Vec::new();
    for d in found {
        if !spaces.iter().any(|s| s.is_empty() || d.starts_with(&format!("{}/", s))) {
            spaces.push(d);
        }
    }
    if !spaces.contains(&rel) {
        spaces.push(rel.clone());
    }
    // a path belongs to the deepest space it is in
    let inside = |path: &str| -> Option<(usize, String)> {
        spaces.iter().enumerate().filter(|(_, s)| s.is_empty() || path.starts_with(&format!("{}/", s))).max_by_key(|(_, s)| s.len()).map(|(i, s)| (i, if s.is_empty() { path.to_string() } else { path[s.len() + 1..].to_string() }))
    };
    // per space: its YAML at HEAD (path → blob) and its files under private/ at HEAD
    let mut yaml: Vec<std::collections::BTreeMap<String, String>> = vec![Default::default(); spaces.len()];
    let mut tracked: Vec<Vec<(String, String)>> = vec![Vec::new(); spaces.len()];
    for (oid, path) in &tree {
        let Some((i, inner)) = inside(path) else { continue };
        if crate::private::under_private(&inner) {
            tracked[i].push((inner, oid.clone()));
        } else if loader_reads(&inner) {
            yaml[i].insert(inner, oid.clone());
        }
    }
    // the commits the push sends: those HEAD has that some address lacks (every commit when an
    // address has nothing this repository holds), then what each adds or changes in these spaces
    let empty = [RemoteHas::default()];
    let mut sent: Vec<String> = Vec::new();
    let mut once: std::collections::HashSet<String> = Default::default();
    for one in if has.is_empty() { &empty[..] } else { has } {
        sent.extend(h.walk_minus(repo, "HEAD", &one.tips, until)?.into_iter().filter(|c| once.insert(c.clone())));
    }
    // the first commit's files too, whatever `log.showRoot` says (the 0.4.4 review's item 4)
    let scopes: Vec<String> = spaces.iter().map(|s| if s.is_empty() { ".".to_string() } else { s.clone() }).collect();
    let mut earlier_files: Vec<std::collections::BTreeMap<String, Vec<String>>> = vec![Default::default(); spaces.len()];
    let mut older: Vec<(usize, String, String)> = Vec::new();
    let mut listed: std::collections::HashSet<(usize, String, String)> = Default::default();
    let changes = if sent.is_empty() { Vec::new() } else { h.added_blobs(repo, &sent, &scopes, until)? };
    for (oid, path) in changes {
        let Some((i, inner)) = inside(&path) else { continue };
        if crate::private::under_private(&inner) {
            // every version a commit sends, also of a file still tracked at the tip: one committed
            // by mistake and taken back travels too (the re-check's new problem 1)
            if !tracked[i].iter().any(|(p, o)| *p == inner && *o == oid) {
                earlier_files[i].entry(inner).or_default().push(oid);
            }
        } else if loader_reads(&inner) && yaml[i].get(&inner) != Some(&oid) && listed.insert((i, inner.clone(), oid.clone())) {
            older.push((i, inner, oid));
        }
    }
    let mut ids: Vec<String> = yaml.iter().flat_map(|m| m.values().cloned()).collect();
    ids.sort();
    ids.dedup();
    let mut texts = h.blob_texts(repo, &ids, until)?;
    let mut past: Vec<String> = older.iter().map(|(_, _, o)| o.clone()).filter(|o| !texts.contains_key(o)).collect();
    past.sort();
    past.dedup();
    texts.extend(older_that_say_private(h, repo, &past, until)?);
    let text_of = |oid: &str| texts.get(oid).cloned().ok_or_else(|| Unanswered::Failed(format!("git could not read the file {}", oid)));
    // what each address's copy of the pushed branch holds (path → blob): a blob it already has at
    // the same path has already left this computer, and is not listed again (the 0.4.4 review's
    // item 2); one it has an older version of is listed as changed
    let mut tip_trees: Vec<Option<std::collections::HashMap<String, String>>> = Vec::new();
    for one in has {
        tip_trees.push(match &one.branch_tip {
            Some(t) => Some(h.tree_blobs(repo, t, until)?.into_iter().map(|(o, p)| (p, o)).collect()),
            None => None,
        });
    }
    let left = |path: &str, oid: &str| !tip_trees.is_empty() && tip_trees.iter().all(|t| t.as_ref().is_some_and(|m| m.get(path).is_some_and(|o| o == oid)));
    let older_there = |path: &str, oid: &str| tip_trees.iter().any(|t| t.as_ref().is_some_and(|m| m.get(path).is_some_and(|o| o != oid)));
    let full = |space: &str, inner: &str| if space.is_empty() { inner.to_string() } else { format!("{}/{}", space, inner) };
    // where unpushed commits begin: the pushed branch on the remote, or, for a new branch, the newest
    // commit HEAD shares with what the remote holds
    let base = match has.first() {
        Some(one) if one.branch_tip.is_some() => one.branch_tip.clone(),
        Some(one) if !one.tips.is_empty() => h.merge_base_any(repo, "HEAD", &one.tips, until),
        _ => None,
    };
    let mut out = Travel { base, remote_empty: !has.is_empty() && has.iter().all(|h| h.empty), ..Travel::default() };
    for (i, space) in spaces.iter().enumerate() {
        let is_here = *space == rel;
        let dir = if space.is_empty() { repo.to_path_buf() } else { repo.join(space) };
        // the space as HEAD has it: every YAML file at HEAD, and none the folder has beside
        let mut ov = Overrides::new();
        for (p, oid) in &yaml[i] {
            ov.insert(loader_key(p), Some(text_of(oid)?));
        }
        for f in disk_yaml(&dir) {
            ov.entry(f).or_insert(None);
        }
        if std::time::Instant::now() >= until {
            return Err(Unanswered::TimedOut);
        }
        let head = compile_over(&dir, &ov)?;
        let head_set = crate::private::PrivateSet::of(&head);
        // a pushed file that may say `private: true` and could not be read hides what is private
        // in it (the 0.4.4 review's item 3): it is listed, by name
        let failed = |ont: &Ontology, key: &str| ont.failed_files.iter().any(|(f, _)| f.replace('\\', "/") == key);
        for (p, oid) in &yaml[i] {
            if failed(&head, p) && says_private(&text_of(oid)?) && !left(&full(space, p), oid) {
                out.unreadable.push(CarriedFile { space: space.clone(), here: is_here, file: p.clone(), earlier: false, changed: older_there(&full(space, p), oid), ignored: false });
            }
        }
        for (item, e) in crate::private::leaving(&head_set, |f| yaml[i].contains_key(f)) {
            let file = e.file.replace('\\', "/");
            let oid = yaml[i].get(&file).cloned().unwrap_or_default();
            if left(&full(space, &file), &oid) {
                continue;
            }
            let changed = older_there(&full(space, &file), &oid);
            out.keyed.push(Keyed { space: space.clone(), here: is_here, words: item.words(), kind: item.kind.word(), name: item.name.clone(), file, earlier: false, changed });
        }
        // the older versions a commit sends that say `private: true`, laid over HEAD's files in
        // rounds: each round takes one version of each file, so a long history compiles the space
        // as many times as one file has such versions, not once per version
        let mut rounds: Vec<Vec<(&String, String)>> = Vec::new();
        for (_, inner, oid) in older.iter().filter(|(j, _, _)| *j == i) {
            // every older version was read above; one not kept says nothing private
            let Some(text) = texts.get(oid).filter(|t| says_private(t)).cloned() else { continue };
            if left(&full(space, inner), oid) {
                continue;
            }
            match rounds.iter_mut().find(|r| !r.iter().any(|(p, _)| *p == inner)) {
                Some(r) => r.push((inner, text)),
                None => rounds.push(vec![(inner, text)]),
            }
        }
        for round in rounds {
            if std::time::Instant::now() >= until {
                return Err(Unanswered::TimedOut);
            }
            let mut then = ov.clone();
            for (inner, text) in &round {
                then.insert(loader_key(inner), Some(text.clone()));
            }
            let was = compile_over(&dir, &then)?;
            for (inner, _) in &round {
                if failed(&was, inner) && !out.unreadable.iter().any(|u| u.space == *space && u.file == **inner) {
                    out.unreadable.push(CarriedFile { space: space.clone(), here: is_here, file: (*inner).clone(), earlier: true, changed: false, ignored: false });
                }
            }
            for (item, e) in crate::private::leaving(&crate::private::PrivateSet::of(&was), |f| round.iter().any(|(p, _)| *p == f)) {
                let file = e.file.replace('\\', "/");
                if !round.iter().any(|(p, _)| **p == file) {
                    continue;
                }
                // shown at the tip (a person made it shared since), or listed already
                if (!head_set.is_private(item.kind, &item.name) && crate::private::present(&head, item)) || out.keyed.iter().any(|k| k.space == *space && k.kind == item.kind.word() && k.name == item.name) {
                    continue;
                }
                out.keyed.push(Keyed { space: space.clone(), here: is_here, words: item.words(), kind: item.kind.word(), name: item.name.clone(), file, earlier: true, changed: false });
            }
        }
        let ignored = ignores_private(&dir);
        for (f, oid) in &tracked[i] {
            if !left(&full(space, f), oid) {
                out.files.push(CarriedFile { space: space.clone(), here: is_here, file: f.clone(), earlier: false, changed: older_there(&full(space, f), oid), ignored });
            }
        }
        for (f, oids) in &earlier_files[i] {
            // a file listed already at the tip is said once
            let still = tracked[i].iter().any(|(p, _)| p == f);
            if oids.iter().any(|o| !left(&full(space, f), o)) && !out.files.iter().any(|c| c.space == *space && c.file == *f) {
                out.files.push(CarriedFile { space: space.clone(), here: is_here, file: f.clone(), earlier: true, changed: still, ignored });
            }
        }
    }
    // this space's first
    out.keyed.sort_by_key(|k| !k.here);
    out.files.sort_by_key(|f| !f.here);
    out.unreadable.sort_by_key(|f| !f.here);
    Ok(out)
}

/// The Share card's "Move to private/" (#60, format 5 spec B5's "moves whole files only"): the
/// files a save writes to move `file` into the space's `private/` folder, its text at
/// `private/<file>` and `file` removed, for `apply_files` (the save gate: compiled, refused if a
/// shared file needs what moves, E041). Refused for a file already under `private/`, a base's file
/// under `uses/`, the manifest, a file that isn't there, and when `private/<file>` is taken.
pub fn plan_to_private(root: &Path, file: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let rel = file.trim().trim_start_matches("./").replace('\\', "/");
    if rel.is_empty() {
        return Err("say which file to move to private/".into());
    }
    if crate::private::under_private(&rel) {
        return Err(format!("{} is in private/ already", rel));
    }
    // `uses/<base>/…` is the name a base's file is shown by; one that lies here is the space's to move
    let base = rel.starts_with("uses/") && !crate::store::is_file_at(&resolve_in_root(root, &rel)?);
    if base || matches!(rel.as_str(), "ontology.yaml" | "ontology.yml") {
        return Err(format!("{} can't move to private/: only the space's own definition files do, never its manifest or a base's file", rel));
    }
    let text = crate::store::read_at(&resolve_in_root(root, &rel)?).map_err(|_| format!("{} does not exist", rel))?;
    let to = format!("{}{}", crate::private::FOLDER, rel);
    if crate::store::is_file_at(&resolve_in_root(root, &to)?) || resolve_in_root(root, &to)?.exists() {
        return Err(format!("{} is there already: move or merge the two by hand", to));
    }
    Ok(vec![(to, Some(text)), (rel, None)])
}

/// Why Push sent nothing: its words, and what it would have carried when that is why (#60).
#[derive(Debug)]
pub struct PushRefused {
    /// The refusal in words, as every Push error: what the page and the command line show.
    pub words: String,
    /// The private definitions and files under `private/` it would have sent (`Travel::json` for
    /// the Share card), when that is why.
    pub travel: Option<Box<Travel>>,
}

impl From<String> for PushRefused {
    fn from(words: String) -> PushRefused {
        PushRefused { words, travel: None }
    }
}

impl std::fmt::Display for PushRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

/// The name Push anyway records (the 0.4.4 review's item 8), as `who_said` reads it: a person's or a
/// team's, never an agent's or a stand-in's (`run::person_ok`), under the rule a caller's name keeps
/// (`approvals::caller_name_ok`), and not `page`, `agent` or a single letter, which record nobody.
fn decider_ok(who: &str) -> Result<(), String> {
    let w = who.trim();
    if w == "a person" || w.is_empty() {
        return Err("Push anyway records who decided: say your name; nothing was sent.".into());
    }
    if crate::run::person_ok(w).is_err() {
        return Err(format!("\"{}\" reads as an agent's name or a stand-in, and Push anyway records the person who decided: type your own name; nothing was sent.", w));
    }
    if crate::approvals::caller_name_ok(w).is_err() || w.chars().filter(|c| c.is_alphanumeric()).count() < 2 || matches!(w.to_lowercase().as_str(), "page" | "agent") {
        return Err(format!("\"{}\" records nobody: Push anyway needs the name of the person who decided (two letters or more, not \"page\" or \"agent\"); nothing was sent.", w));
    }
    Ok(())
}

/// Why Push could not finish its look at what it would send (#60): it sends nothing.
fn could_not_check(u: Unanswered) -> String {
    match u {
        Unanswered::TimedOut => format!("Push could not check within {} whether it would send private definitions, so nothing was sent. If you are sure, push with git in a terminal.", secs_words(PUSH_CHECK_WAIT)),
        Unanswered::Failed(e) => format!("Push could not check whether it would send private definitions ({}), so nothing was sent.", e.lines().next().unwrap_or("").trim()),
    }
}

/// What one Push or Pull is told (#54): a token for an https address, used for this call only,
/// held in memory, written nowhere and never printed (without the built-in, `git-builtin`, a token is
/// refused: the git program uses the person's own sign-in); and for a Push, the name of the person
/// who decides to push all the same (#60's Push anyway).
#[derive(Default, Clone, Copy)]
pub struct NetAsk<'a> {
    pub token: Option<&'a str>,
    pub anyway: Option<&'a str>,
}

/// It never prints the token.
impl std::fmt::Debug for NetAsk<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetAsk").field("token", &self.token.map(|_| "(given)")).field("anyway", &self.anyway).finish()
    }
}

impl NetAsk<'_> {
    /// The token, when one was given and the build can use it; a sentence when it can't.
    pub(crate) fn token(&self) -> Result<Option<&str>, String> {
        match self.token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(_) if !history::TAKES_TOKEN => Err("this Lorefile was built without the built-in git, so it can't push or pull with a token: Push and Pull use your own git sign-in".into()),
            t => Ok(t),
        }
    }
}

/// Push the current branch to `origin`, setting the upstream the first time.
///
/// Refused (#60) when it would send something meant to stay on this computer (`private_in_push`):
/// the `PushRefused` names each item with its fix and carries them (`travel`). `anyway` is the name
/// of the person who decides to push all the same ("Sam via page"): a person's or a team's name,
/// never an agent's or a stand-in's. With it Push goes ahead and writes the space's one activity
/// line for this push itself, with the counts only ("Pushed to … anyway, with 1 private definition
/// and 0 files under private/"), since more than the owner read that log; without it the caller
/// records the answer, as it does every git action's. A look that could not finish (90 seconds)
/// refuses, name or not. The 0.4.3 refusals (the git program's guard and a far repository's
/// settings, the built-in's address rules) come first, unchanged.
///
/// Callers: the page's `POST /api/git/push`, on `lorefile serve` and on a server the library
/// starts, `lorefile push` and `Space::push` (#54), all through `git_push_with`; this is the tests'.
#[cfg(test)]
pub fn git_push(root: &Path, anyway: Option<&str>) -> Result<String, PushRefused> {
    git_push_with(root, NetAsk { token: None, anyway })
}

/// `git_push` with what this one Push is told: a token goes to the built-in (`history::net`), which
/// sends to the address Share shows and nowhere else, and Push's look asks that same address the
/// same way, with the repository locked across the look and the push.
pub fn git_push_with(root: &Path, ask: NetAsk) -> Result<String, PushRefused> {
    if let Some(name) = ask.anyway {
        decider_ok(&crate::trust::who_said(name))?;
    }
    let token = ask.token()?;
    let repo = git_root(root).map_err(|e| root_error(e, git_silent_save))?.ok_or_else(|| if history::available() == Some(false) { NO_GIT_TO_SHARE.to_string() } else { "not inside a git repository".to_string() })?;
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    // which history pushes, and where, decided once: the look asks that address that way
    let net = history::net(token);
    // the address as the pushing history reads it (the built-in's as written, no `insteadOf`)
    let url = net.remote_url(&repo, How::Plain).map_err(|_| "nothing to push to yet: paste an address under Share first".to_string())?;
    let (host, label) = remote_label(&url);
    // the 0.4.3 refusals first: the git program's guard and a far folder's settings, the built-in's
    // address rules
    net.push_ready(&repo, &url, token)?;
    // #60: what it would send that is meant to stay here, measured against what the address really
    // has, asked as this push will ask it, and last, so the refusals above come first; with the lock
    // held, so nothing changes between the look and the push
    let travel = private_in_push_in(&repo, root, net, Some(&url), token).map_err(could_not_check)?;
    if let Some(why) = &travel.stop {
        return Err(why.clone().into());
    }
    if !travel.is_empty() && ask.anyway.is_none() {
        return Err(PushRefused { words: travel.words(), travel: Some(Box::new(travel)) });
    }
    net.push(&repo, &url, &host, token)?;
    // where it went, as the card says it: the git program's push addresses after the folder's
    // settings (`pushurl`, `pushInsteadOf`), with no user name or password (fix list 3, item 3)
    let went: Vec<String> = net.push_urls(&repo, &url, How::Asked).iter().map(|u| remote_label(u).1).collect();
    let label = if went.is_empty() { label } else { went.join(", ") };
    let said = if travel.is_empty() { format!("Pushed to {}", label) } else { format!("Pushed to {} anyway, with {}", label, travel.counts()) };
    if let Some(name) = ask.anyway {
        // event: none (a push changes neither the space's files nor a proposal)
        crate::proposals::log(root, name, &said, "");
    }
    Ok(said)
}

/// Bring in what the shared copy has and this one does not, fast-forward
/// only: two copies that both changed are left for a person to merge.
#[cfg(test)]
pub fn git_pull(root: &Path, spaces_root: &Path) -> Result<String, String> {
    git_pull_with(root, spaces_root, NetAsk::default())
}

/// `git_pull` with what this one Pull is told.
pub fn git_pull_with(root: &Path, spaces_root: &Path, ask: NetAsk) -> Result<String, String> {
    let token = ask.token()?;
    let repo = own_repo(root, spaces_root)?;
    let lock = repo_lock(&repo);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let h = history::current();
    let net = history::net(token);
    // the address as the pulling history reads it (the built-in's as written, no `insteadOf`)
    let url = net.remote_url(&repo, How::Plain).map_err(|_| "nothing to pull from yet: paste an address under Share first".to_string())?;
    let (host, label) = remote_label(&url);
    let branch = h.head_name(&repo, How::Plain)?;
    let was = h.resolve(&repo, "HEAD", How::Plain).unwrap_or_default();
    net.pull(&repo, &url, &host, &branch, token)?;
    if h.verify(&repo, "@{u}", How::Plain) != Some(true) {
        let _ = h.set_upstream(&repo, &branch);
    }
    let n: u64 = if was.is_empty() { 0 } else { h.count(&repo, &format!("{}..HEAD", was), false, None, How::Plain).unwrap_or(0) };
    Ok(if n == 0 { format!("Already up to date with {}", label) } else { format!("Pulled {} change{} from {}", n, if n == 1 { "" } else { "s" }, label) })
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The History line's words for a person's branch (0.4.34 and its review): "your branch" for their AI and their page
    /// alike, with or without saves here, and their changes in a base said too.
    #[test]
    fn the_history_line_says_when_a_branch_reads_a_bases_unpublished_changes() {
        assert_eq!(Reads::Branch { saves: 0, bases: true }.words(), "Your branch has nothing unpublished in this space: you read `main` here, with its unpublished changes in the spaces this one builds on.");
        assert_eq!(Reads::Branch { saves: 0, bases: false }.words(), "Your branch has nothing unpublished: you read `main`.");
        assert_eq!(Reads::Branch { saves: 2, bases: true }.words(), "You read `main` with your branch over it: its 2 unpublished saves are in what you read, and so are its unpublished changes in the spaces this one builds on. Other people's branches and suggestions still waiting are not.");
        assert_eq!(Reads::Branch { saves: 1, bases: false }.words(), "You read `main` with your branch over it: its 1 unpublished save is in what you read. Other people's branches and suggestions still waiting are not.");
        for r in [Reads::Branch { saves: 0, bases: true }, Reads::Branch { saves: 0, bases: false }, Reads::Branch { saves: 3, bases: true }] {
            assert!(!r.words().contains("person's"), "{}", r.words());
        }
    }

    #[test]
    fn a_save_takes_the_line_ends_of_the_text_it_replaces_in_the_folder_or_a_draft() {
        let dir = starter("crlf-save");
        let rel = "types/customer.yaml".to_string();
        let lf = std::fs::read_to_string(dir.join(&rel)).unwrap().replace("\r\n", "\n");
        // the folder's file ends its lines in CRLF: the save's LF text is checked and written with CRLF
        std::fs::write(dir.join(&rel), lf.replace('\n', "\r\n")).unwrap();
        let mut files = vec![(rel.clone(), Some(lf.clone()))];
        compile_save(&dir, &Overrides::new(), &mut files).unwrap();
        assert_eq!(files[0].1.as_deref(), Some(lf.replace('\n', "\r\n").as_str()));
        // a draft's text is what the save replaces there, whatever the folder has
        let draft: Overrides = [(rel.clone(), Some(lf.clone()))].into_iter().collect();
        let mut files = vec![(rel.clone(), Some(lf.replace('\n', "\r\n")))];
        compile_save(&dir, &draft, &mut files).unwrap();
        assert_eq!(files[0].1.as_deref(), Some(lf.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A lock held through a long step never looks left behind; one nobody keeps fresh does.
    #[test]
    fn a_lock_held_for_long_is_not_taken_for_one_left_behind() {
        let d = scratch("fresh");
        std::fs::create_dir_all(&d).unwrap();
        let lock = [SpaceLock::take(&d, "long.lock").unwrap()];
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40);
        let age = || std::time::SystemTime::now().duration_since(std::fs::metadata(&lock[0].0).unwrap().modified().unwrap()).unwrap_or_default().as_secs();
        let set_old = || std::fs::File::options().write(true).open(&lock[0].0).unwrap().set_modified(old).unwrap();
        {
            let _fresh = Fresh::keep(&lock);
            set_old();
            std::thread::sleep(FRESH_EVERY * 6);
            assert!(age() < 5, "{}", age());
        }
        std::thread::sleep(FRESH_EVERY * 4);
        set_old();
        std::thread::sleep(FRESH_EVERY * 4);
        assert!(age() >= 40, "kept fresh only while it is held");
        drop(lock);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Push's look, and the export's, over a long history: every older version is read, and only those
    /// that may say `private` are held, wherever in the history they are. One that can't be read is an
    /// error, never a version that says nothing.
    #[test]
    fn a_long_history_is_looked_through_without_holding_it() {
        if history::available() != Some(true) {
            return;
        }
        let dir = starter("long-look");
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let file = dir.join("types/quiet.yaml");
        for n in 0..130 {
            let private = if n == 3 || n == 120 { "private: true\n" } else { "" };
            std::fs::write(&file, format!("entity: Quokka{}\ndescription: Version {}.\n{}properties:\n  id: {{ type: string, key: true }}\n", if n == 3 { "One" } else { "" }, n, private)).unwrap();
            commit_files(&dir, &["types/quiet.yaml".into()], "A version", PAGE).unwrap();
        }
        std::fs::remove_file(&file).unwrap();
        commit_files(&dir, &["types/quiet.yaml".into()], "Gone", PAGE).unwrap();
        let (h, repo, until) = (history::current(), canon(&dir), std::time::Instant::now() + std::time::Duration::from_secs(60));
        let commits = h.walk_minus(&repo, "HEAD", &[], until).unwrap();
        let mut ids: Vec<String> = h.added_blobs(&repo, &commits, &[".".into()], until).unwrap().into_iter().filter(|(_, p)| p == "types/quiet.yaml").map(|(o, _)| o).collect();
        assert_eq!(ids.len(), 130);
        let kept = older_that_say_private(h, &repo, &ids, until).unwrap();
        assert!(kept.len() == 2 && kept.values().all(|t| t.contains("private: true")), "{:?}", kept);
        ids.push("0123456789012345678901234567890123456789".into());
        assert!(older_that_say_private(h, &repo, &ids, until).is_err());
        let seen = travel_in(&repo, &dir, &[], until).unwrap();
        let names: std::collections::BTreeSet<&str> = seen.keyed.iter().map(|k| k.name.as_str()).collect();
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["Quokka", "QuokkaOne"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Share's Move to private/ takes a file that lies in a folder of the space's called `uses/`; a base's
    /// file, shown by such a name and not there, is refused as before.
    #[test]
    fn move_to_private_takes_a_file_from_the_space_s_own_uses_folder() {
        let dir = starter("uses-to-private");
        std::fs::create_dir_all(dir.join("uses/till")).unwrap();
        std::fs::write(dir.join("uses/till/words.yaml"), "terms: []\n").unwrap();
        assert_eq!(plan_to_private(&dir, "uses/till/words.yaml").unwrap(), vec![("private/uses/till/words.yaml".to_string(), Some("terms: []\n".to_string())), ("uses/till/words.yaml".to_string(), None)]);
        assert!(plan_to_private(&dir, "uses/pack-personal/types/note.yaml").unwrap_err().contains("never its manifest or a base's file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new file takes its name whole, never from a file that has it or took it meanwhile, and leaves
    /// no temporary file; on a disk without hard links too (#99's engineer review, S1).
    #[cfg(feature = "cli")]
    #[test]
    fn a_new_file_never_takes_a_name_that_is_taken() {
        let d = std::env::temp_dir().join(format!("lorefile-write-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let names = || std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect::<std::collections::BTreeSet<_>>();
        let full = d.join("acme.tar");
        write_new(&full, b"one", Perms::OnDisk).unwrap();
        assert_eq!(write_new(&full, b"two", Perms::OnDisk).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        // the name is taken between the writing and the naming
        let late = d.join("late.tar");
        let placed = write_by_way_of(&late, b"mine", Perms::OnDisk, names_beside(&late), |tmp, full| {
            assert_eq!(std::fs::read(tmp).unwrap(), b"mine", "written whole before it has its name");
            std::fs::write(full, "theirs").unwrap();
            take_the_name(tmp, full)
        });
        assert_eq!(placed.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        let other = d.join("other.tar");
        write_by_way_of(&other, b"three", Perms::OnDisk, names_beside(&other), take_the_name).unwrap();
        for (f, text) in [(&full, "one"), (&late, "theirs"), (&other, "three")] {
            assert_eq!(std::fs::read_to_string(f).unwrap(), text);
        }
        assert_eq!(names().len(), 3, "{:?}", names());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A file replaced by way of a temporary one: what is at a name already, a link included, is
    /// neither written through nor removed; the next name is used, nothing is left beside the file, and
    /// who may read it is as asked.
    #[cfg(unix)]
    #[test]
    fn a_temporary_file_is_always_a_new_one() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = scratch("beside");
        std::fs::create_dir_all(&d).unwrap();
        let (full, outside, planted, free) = (d.join("x.yaml"), d.join("outside"), d.join("planted"), d.join("free"));
        std::fs::write(&outside, "mine").unwrap();
        std::os::unix::fs::symlink(&outside, &planted).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        write_by_way_of(&full, b"one", Perms::New, [planted.clone(), free.clone()].into_iter(), |a, b| std::fs::rename(a, b)).unwrap();
        assert_eq!(write_by_way_of(&full, b"two", Perms::New, [planted.clone()].into_iter(), |a, b| std::fs::rename(a, b)).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!((std::fs::read(&full).unwrap(), std::fs::read(&outside).unwrap()), (b"one".to_vec(), b"mine".to_vec()));
        assert!(std::fs::symlink_metadata(&planted).unwrap().file_type().is_symlink() && !free.exists());
        // a file that is itself a link is replaced, never written through
        let linked = d.join("linked.yaml");
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        write_beside(&linked, b"new", Perms::AsItWas).unwrap();
        assert_eq!((std::fs::read(&linked).unwrap(), std::fs::read(&outside).unwrap()), (b"new".to_vec(), b"mine".to_vec()));
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(0o750)).unwrap();
        write_beside(&full, b"three", Perms::AsItWas).unwrap();
        assert_eq!(mode(&full), 0o750);
        write_beside(&full, b"four", Perms::OwnerOnly).unwrap();
        assert_eq!(mode(&full), 0o600);
        write_beside(&full, b"five", Perms::New).unwrap();
        assert_eq!(mode(&full), mode(&outside), "as any new file here");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4, "nothing is left beside them");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_written_again_keeps_its_line_ends() {
        // CRLF stays CRLF, LF stays LF, whichever the new text came with; a new file is as given
        assert_eq!(keep_line_ends(Some("a: 1\r\nb: 2\r\n"), "a: 1\nb: 3\n"), "a: 1\r\nb: 3\r\n");
        assert_eq!(keep_line_ends(Some("a: 1\r\n"), "a: 1\r\nb: 3\n"), "a: 1\r\nb: 3\r\n");
        assert_eq!(keep_line_ends(Some("a: 1\nb: 2\n"), "a: 1\r\nb: 3\r\n"), "a: 1\nb: 3\n");
        assert_eq!(keep_line_ends(None, "a: 1\r\n"), "a: 1\r\n");
        assert_eq!(keep_line_ends(Some(""), "a: 1\n"), "a: 1\n");
        // and the last line end (0.4.4, #63): a file that ends without one keeps ending without one
        assert_eq!(keep_line_ends(Some("a: 1"), "a: 1\nb: 2\n"), "a: 1\nb: 2");
        assert_eq!(keep_line_ends(Some("a: 1\nb: 2"), "a: 1\nb: 3\n"), "a: 1\nb: 3");
        assert_eq!(keep_line_ends(Some("a: 1\r\nb: 2"), "a: 1\nb: 3\n"), "a: 1\r\nb: 3");
        assert_eq!(keep_line_ends(Some("a: 1\nb: 2"), "a: 1\nb: 3"), "a: 1\nb: 3");
        assert_eq!(keep_line_ends(Some("a: 1\nb: 2\n"), "a: 1\nb: 3"), "a: 1\nb: 3\n");
        assert_eq!(keep_line_ends(Some("a: 1\r\nb: 2\r\n"), "a: 1\nb: 3"), "a: 1\r\nb: 3\r\n");
        assert_eq!(keep_line_ends(Some("a: 1\n"), ""), "");
        assert_eq!(format_text("name: shop\nformat: 3", 4), "name: shop\nformat: 4");
        // the manifest's `format:` raise: each way it writes the key
        let crlf = "# shop\r\nname: shop\r\nversion: 0.1.0\r\nformat: 3\r\n";
        assert_eq!(format_text(crlf, 4), "# shop\r\nname: shop\r\nversion: 0.1.0\r\nformat: 4\r\n");
        assert_eq!(format_text("name: shop\r\nversion: 0.1.0\r\n", 4), "name: shop\r\nversion: 0.1.0\r\nformat: 4\r\n");
        let flow = format_text("{ name: shop, format: 3 }\r\n", 4);
        assert!(flow.contains("format: 4\r\n") && !flow.replace("\r\n", "").contains('\n'), "{:?}", flow);
        assert_eq!(format_text("name: shop\nformat: 3\n", 4), "name: shop\nformat: 4\n");
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Ontology review 5, findings 1 and 10: with no git program, Connect says an ssh address won't
    /// push, and a token goes to https or to plain http on this computer only.
    #[test]
    fn share_words_for_a_computer_with_no_git_program() {
        let said = connected_words("git@github.com:sam/lore.git", false);
        if history::TAKES_TOKEN {
            assert!(said.contains("no git program on this computer") && said.contains("https address"), "{}", said);
        }
        assert!(!connected_words("git@github.com:sam/lore.git", true).contains("no git program"));
        assert!(!connected_words("https://github.com/sam/lore.git", false).contains("no git program"));
        assert!(!connected_words("/srv/shared/lore.git", false).contains("no git program"));
        for ssh in ["git@github.com:sam/lore.git", "ssh://git@github.com/sam/lore.git", "git+ssh://h/x.git"] {
            assert!(is_ssh_address(ssh), "{}", ssh);
        }
        for not in ["https://github.com/sam/lore.git", "/srv/lore.git", "file:///srv/lore.git", "ext::sh -c x"] {
            assert!(!is_ssh_address(not), "{}", not);
        }
        for yes in ["https://github.com/x.git", "http://127.0.0.1:3000/x.git", "http://localhost/x.git", "http://[::1]:80/x.git", "http://[::1]/x.git"] {
            assert!(takes_token(yes), "{}", yes);
        }
        for no in ["http://example.com/x.git", "http://127.0.0.1.example.com/x.git", "git@github.com:x.git", "/srv/x.git"] {
            assert!(!takes_token(no), "{}", no);
        }
        // security review 5, note: a debug print of what a Push is told never shows the token
        assert!(!format!("{:?}", NetAsk { token: Some("tok-debug-1"), anyway: None }).contains("tok-debug-1"));
    }

    #[test]
    fn paths_outside_the_root_or_not_yaml_are_refused() {
        for bad in ["../x.yaml", "types/../../x.yaml", "/etc/passwd.yaml", "~/x.yaml", "types/x.txt", "types/x", ".yaml", "types/.yaml", "data/x.yaml", "target/x.yaml", ".git/x.yaml", "types/.hidden.yaml", "", "   ", "types\\x.yaml"] {
            assert!(safe_rel_path(bad).is_err(), "{:?} should be refused", bad);
        }
        assert_eq!(safe_rel_path("types/x.yaml").unwrap(), "types/x.yaml");
        assert_eq!(safe_rel_path("./types//x.yml").unwrap(), "types/x.yml");
        assert_eq!(safe_rel_path("ontology.yaml").unwrap(), "ontology.yaml");
        assert_eq!(safe_rel_path("constraints/supply_chain/risk.yaml").unwrap(), "constraints/supply_chain/risk.yaml");
    }

    #[test]
    fn symlinks_cannot_escape_the_root() {
        let dir = scratch("symlink");
        std::fs::create_dir_all(dir.join("types")).unwrap();
        let outside = scratch("outside");
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("escape")).unwrap();
            assert!(resolve_in_root(&dir, "escape/x.yaml").is_err());
        }
        assert!(resolve_in_root(&dir, "types/new.yaml").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn git_status_lines_keep_modified_untracked_and_renamed_files() {
        let repo = Path::new("/repo");
        let root = Path::new("/repo/ontology");
        let out = " M ontology/types/a.yaml\n?? ontology/types/b.yaml\nR  ontology/old.yaml -> ontology/new.yaml\n M README.md\nA  ontology/c.yaml\n";
        assert_eq!(status_paths(out, repo, root), vec!["types/a.yaml", "types/b.yaml", "new.yaml", "c.yaml"]);
    }

    #[test]
    fn describe_content_names_what_a_file_declares() {
        assert_eq!(describe_content("t.yaml", "entity: Widget\n"), ("type".into(), "Widget".into()));
        assert_eq!(describe_content("c.yaml", "constraints:\n  - id: A-1\n  - id: A-2\n"), ("rule".into(), "A-1, A-2".into()));
        assert_eq!(describe_content("a.yaml", "action: ship\n"), ("action".into(), "ship".into()));
        assert_eq!(describe_content("ontology.yaml", "name: acme\nformat: 5\n"), ("manifest".into(), "acme".into()));
        assert_eq!(describe_content("x.yaml", "nonsense: 1\n"), ("file".into(), "x.yaml".into()));
    }

    #[test]
    fn a_pre_existing_error_elsewhere_does_not_block_an_unrelated_save() {
        let dir = scratch("preexisting");
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: empty\nformat: 5\nareas:\n  - name: Core\n    entities: []\n").unwrap();
        let (_, before) = check(&dir, "ontology.yaml", &Change::Write(std::fs::read_to_string(dir.join("ontology.yaml")).unwrap())).unwrap();
        assert!(!before.ok(), "an empty space has the no-types error");
        let out = apply(&dir, EditConfig { allow: true, ..Default::default() }, &before, "sources/files.yaml", Change::Write("connection: files\nkind: csv\npath: data\n".into()), &Note::via("test"), None);
        assert!(out.written, "{:?}", out.diagnostics);
        let out = apply(&dir, EditConfig { allow: true, ..Default::default() }, &before, "types/bad.yaml", Change::Write("entity: Bad\nproperties: { id: { type: string, key: true } }\nrelationships:\n  - { name: has, to: Nope }\n".into()), &Note::via("test"), None);
        assert!(!out.written, "a new error of its own is still refused");
    }

    #[test]
    fn an_edit_that_introduces_an_unknown_type_is_refused() {
        let dir = starter("unknown-type");
        let cfg = EditConfig { allow: true, ..Default::default() };
        let before = validate::validate(&load(&dir));
        let original = std::fs::read_to_string(dir.join("constraints/basics.yaml")).unwrap();
        let typo = original.replace("applies_to: Account", "applies_to: Acount");
        let out = apply(&dir, cfg, &before, "constraints/basics.yaml", Change::Write(typo), &Note::via("test"), None);
        assert!(out.refused.is_none(), "{:?}", out.refused);
        assert!(!out.ok && !out.written);
        assert_eq!(out.status(), 422);
        let e004: Vec<&Diag> = out.diagnostics.iter().filter(|d| d.code == "E004").collect();
        assert_eq!(e004.len(), 2, "{:?}", out.diagnostics);
        assert!(e004[0].message.contains("Acount"));
        assert_eq!(std::fs::read_to_string(dir.join("constraints/basics.yaml")).unwrap(), original, "file must be untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_valid_edit_is_written_and_a_dry_run_is_not() {
        let dir = starter("valid-edit");
        let before = validate::validate(&load(&dir));
        let text = "entity: Widget\ndescription: A thing we sell.\nproperties:\n  widget_id: { type: string, key: true }\n";
        // edit mode off: validated, not written
        let dry = apply(&dir, EditConfig::default(), &before, "types/widget.yaml", Change::Write(text.into()), &Note::via("test"), None);
        assert!(dry.ok && !dry.written);
        assert!(!dir.join("types/widget.yaml").exists());
        // edit mode on: written, and the reloaded ontology has the type
        let out = apply(&dir, EditConfig { allow: true, ..Default::default() }, &before, "types/widget.yaml", Change::Write(text.into()), &Note::via("test"), None);
        assert!(out.ok && out.written, "{:?}", out);
        assert_eq!((out.kind.as_str(), out.name.as_str()), ("type", "Widget"));
        assert!(load(&dir).types.contains_key("Widget"));
        assert!(out.diagnostics.iter().all(|d| d.level == Level::Warning));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_a_file_others_depend_on_is_refused() {
        let dir = starter("delete");
        let before = validate::validate(&load(&dir));
        let cfg = EditConfig { allow: true, ..Default::default() };
        // the action checks ACC-001/ACC-002, so the rule file cannot go
        let out = apply(&dir, cfg, &before, "constraints/basics.yaml", Change::Delete, &Note::via("test"), None);
        assert!(!out.ok && !out.written);
        assert!(out.diagnostics.iter().any(|d| d.code == "E006"));
        assert!(dir.join("constraints/basics.yaml").exists());
        // the glossary is referenced by nothing
        let out = apply(&dir, cfg, &before, "glossary.yaml", Change::Delete, &Note::via("test"), None);
        assert!(out.ok && out.written, "{:?}", out);
        assert!(!dir.join("glossary.yaml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_picks_paths_and_appends_rules_to_an_existing_list() {
        let dir = starter("create");
        let (rel, text) = plan_create(&dir, "type", "PurchaseOrder", "entity: PurchaseOrder\ndescription: x\n", None).unwrap();
        assert_eq!(rel, "types/purchase_order.yaml");
        assert!(text.starts_with("entity: PurchaseOrder"));
        assert!(plan_create(&dir, "type", "Customer", "entity: Customer\n", Some("types/customer.yaml")).unwrap_err().contains("already exists"));
        assert!(plan_create(&dir, "type", "X", "action: X\n", None).unwrap_err().contains("`entity:`"));

        let rule = "id: ACC-003\nname: Big balances need a VIP\napplies_to: Account\nrule: balance <= 1000000.0\nseverity: warn\nrationale: >\n  Two lines of\n  rationale.\n";
        let (rel, text) = plan_create(&dir, "constraint", "ACC-003", rule, Some("constraints/basics.yaml")).unwrap();
        assert_eq!(rel, "constraints/basics.yaml");
        let original = std::fs::read_to_string(dir.join("constraints/basics.yaml")).unwrap();
        assert!(text.starts_with(original.trim_end()), "existing text is kept verbatim");
        assert!(text.contains("\n  - id: ACC-003\n    name: Big balances need a VIP\n"), "{}", text);
        let parsed: Yaml = serde_yaml::from_str(&text).unwrap();
        assert_eq!(parsed["constraints"].as_sequence().unwrap().len(), 3);
        assert_eq!(parsed["constraints"][2]["rationale"].as_str().unwrap(), "Two lines of rationale.\n");

        let (rel, text) = plan_create(&dir, "rule", "ACC-004", "id: ACC-004\nname: n\napplies_to: Account\nrule: \"true\"\n", None).unwrap();
        assert_eq!(rel, "constraints/acc_004.yaml");
        assert!(text.starts_with("constraints:\n  - id: ACC-004\n"));
        assert!(plan_create(&dir, "rule", "ACC-005", "id: ACC-005\nname: n\n", None).unwrap_err().contains("applies_to"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- history --

    /// `git` in `dir`, for checking what the code did.
    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn outer_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        sh(dir, &["init", "-q"]);
        sh(dir, &["config", "user.name", "Dev"]);
        sh(dir, &["config", "user.email", "dev@example.com"]);
        std::fs::write(dir.join("README.md"), "a project\n").unwrap();
        sh(dir, &["add", "-A"]);
        sh(dir, &["commit", "-q", "-m", "project"]);
    }

    #[test]
    fn a_new_space_starts_its_own_history_with_lorefiles_identity() {
        if !git_available() {
            return;
        }
        let dir = starter("init");
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        assert!(dir.join(".git").is_dir());
        assert_eq!(sh(&dir, &["config", "user.name"]), "Lorefile");
        assert_eq!(sh(&dir, &["config", "user.email"]), "lorefile@localhost");
        assert_eq!(sh(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(sh(&dir, &["log", "--format=%an <%ae>|%s"]), "person via page <person-via-page@localhost>|Start the space");
        assert!(sh(&dir, &["ls-files"]).contains("types/customer.yaml"), "the files are in the first commit");
        assert!(dir.join(".lorefile/.gitignore").exists(), "the state folder hides itself");
        assert_eq!(sh(&dir, &["status", "--porcelain"]), "", "nothing left over");
        assert_eq!(home(&dir, &dir), Home::Own(canon(&dir)));
        assert_eq!(init_space(&dir, &dir, PAGE), "on", "a second call changes nothing");
        assert_eq!(sh(&dir, &["rev-list", "--count", "HEAD"]), "1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_history_leaves_the_rows_in_data_out() {
        if !git_available() {
            return;
        }
        // a fresh space with rows and a sample: the definitions go in, the rows stay on this machine
        let dir = starter("data-out");
        std::fs::create_dir_all(dir.join("data/sample")).unwrap();
        std::fs::write(dir.join("data/customers.csv"), "id,name\n1,Ada\n").unwrap();
        std::fs::write(dir.join("data/sample/customers.csv"), "id,name\n1,Ada\n").unwrap();
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let files = sh(&dir, &["ls-files"]);
        assert!(files.contains("types/customer.yaml"), "the definitions are committed: {}", files);
        assert!(files.lines().any(|f| f == ".gitignore"), "the ignore file is committed: {}", files);
        assert!(!files.contains("data/"), "no row file is committed: {}", files);
        let gi = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
        // and private/, whose files never leave this computer (format 5 spec, B2)
        assert!(gi.contains("\n/data/\n") && gi.ends_with("\n/private/\n"), "{:?}", gi);
        assert_eq!(sh(&dir, &["status", "--porcelain"]), "", "nothing left over: data/ is ignored, not pending");
        let _ = std::fs::remove_dir_all(&dir);

        // a .gitignore already there keeps its lines and gets data/ added once
        let dir = starter("data-out-kept");
        std::fs::write(dir.join(".gitignore"), "*.tmp").unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/orders.csv"), "id\n1\n").unwrap();
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let gi = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert!(gi.starts_with("*.tmp\n"), "the person's lines come first: {:?}", gi);
        assert_eq!(gi.matches("\n/data/\n").count(), 1, "{:?}", gi);
        assert!(!sh(&dir, &["ls-files"]).contains("data/orders.csv"));
        let _ = std::fs::remove_dir_all(&dir);

        // a .gitignore with CRLF line ends gets its lines added with CRLF too
        let dir = starter("data-crlf");
        std::fs::write(dir.join(".gitignore"), "*.tmp\r\nsecrets.env\r\n").unwrap();
        ignore_data(&dir);
        let gi = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert!(gi.starts_with("*.tmp\r\nsecrets.env\r\n") && gi.contains("\r\n/data/\r\n"), "{:?}", gi);
        assert_eq!(gi.matches('\n').count(), gi.matches("\r\n").count(), "every line ends in CRLF: {:?}", gi);
        let _ = std::fs::remove_dir_all(&dir);

        // a .gitignore that is not UTF-8 is never rewritten (its lines would be lost)
        let dir = starter("data-latin1");
        let latin1: &[u8] = b"# r\xe9sum\xe9\n*.tmp\nsecrets.env\n";
        std::fs::write(dir.join(".gitignore"), latin1).unwrap();
        ignore_data(&dir);
        assert_eq!(std::fs::read(dir.join(".gitignore")).unwrap(), latin1);
        let _ = std::fs::remove_dir_all(&dir);

        // `/data/` is the space's own data folder, not a folder called data anywhere below it
        let dir = starter("data-anchored");
        std::fs::create_dir_all(dir.join("types/data")).unwrap();
        std::fs::write(dir.join("types/data/x.yaml"), "entities:\n").unwrap();
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        assert!(sh(&dir, &["ls-files"]).contains("types/data/x.yaml"));
        let _ = std::fs::remove_dir_all(&dir);

        // someone who chose to share data/ (`!data/`) is left alone
        let dir = starter("data-shared");
        std::fs::write(dir.join(".gitignore"), "!data/\n").unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/orders.csv"), "id\n1\n").unwrap();
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let gi = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert!(gi.starts_with("!data/\n") && !gi.contains("\n/data/\n"), "their line stays and data/ is not added: {:?}", gi);
        assert!(gi.ends_with("\n/private/\n"), "private/ still stays out: {:?}", gi);
        assert!(sh(&dir, &["ls-files"]).contains("data/orders.csv"), "their choice holds");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_space_in_the_folder_of_spaces_repository_leaves_its_rows_out_too() {
        if !git_available() {
            return;
        }
        // the folder of spaces is the repository; a new space inside it is committed into it
        let root = scratch("own-root");
        outer_repo(&root);
        let dir = root.join("shop");
        for (rel, content) in [("ontology.yaml", "name: shop\nformat: 5\n"), ("data/orders.csv", "id\n1\n")] {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, content).unwrap();
        }
        assert_eq!(home(&dir, &root), Home::Own(canon(&root)));
        assert_eq!(init_space(&dir, &root, PAGE), "on");
        let files = sh(&root, &["ls-files"]);
        assert!(files.contains("shop/ontology.yaml"), "{}", files);
        assert!(files.contains("shop/.gitignore"), "{}", files);
        assert!(!files.contains("shop/data/"), "the space's rows stay out: {}", files);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pull_never_overwrites_a_persons_own_rows() {
        if !git_available() {
            return;
        }
        // two people share one space through a bare repository
        let base = scratch("pull-rows");
        let bare = base.join("shared.git");
        std::fs::create_dir_all(&bare).unwrap();
        sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let a = base.join("a");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("ontology.yaml"), "name: s\nformat: 5\n").unwrap();
        assert_eq!(init_space(&a, &a, PAGE), "on");
        sh(&a, &["remote", "add", "origin", &bare.to_string_lossy()]);
        sh(&a, &["push", "-q", "origin", "main"]);
        let b = base.join("b");
        sh(&base, &["clone", "-q", &bare.to_string_lossy(), "b"]);
        sh(&b, &["config", "user.name", "B"]);
        sh(&b, &["config", "user.email", "b@example.com"]);
        // B keeps their own rows at the path the binding names; ignored, so never committed
        std::fs::create_dir_all(b.join("data")).unwrap();
        std::fs::write(b.join("data/customers.csv"), "id\nB's own rows\n").unwrap();
        assert_eq!(sh(&b, &["status", "--porcelain"]), "", "B's rows are ignored");
        // A shares a file of the same name on purpose
        std::fs::create_dir_all(a.join("data")).unwrap();
        std::fs::write(a.join("data/customers.csv"), "id\nA's rows\n").unwrap();
        sh(&a, &["add", "-f", "data/customers.csv"]);
        sh(&a, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-q", "-m", "Share A's rows"]);
        sh(&a, &["push", "-q", "origin", "main"]);
        // B's Pull refuses, in words, and B's rows are untouched
        let err = git_pull(&b, &b).expect_err("a pull that would overwrite B's rows is refused");
        assert!(!err.is_empty());
        assert_eq!(std::fs::read_to_string(b.join("data/customers.csv")).unwrap(), "id\nB's own rows\n");
        // once B moves their file, the same Pull goes through
        std::fs::rename(b.join("data/customers.csv"), b.join("data/customers.mine.csv")).unwrap();
        assert!(git_pull(&b, &b).unwrap().starts_with("Pulled 1 change"));
        assert_eq!(std::fs::read_to_string(b.join("data/customers.csv")).unwrap(), "id\nA's rows\n");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn history_is_skipped_inside_another_repository_or_without_git() {
        if !git_available() {
            return;
        }
        let outer = scratch("outer");
        outer_repo(&outer);
        // a space somewhere inside a project: the project keeps its own history
        let nested = outer.join("work/onto");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("ontology.yaml"), "name: n\nformat: 5\n").unwrap();
        assert_eq!(init_space(&nested, &nested, PAGE), "off (inside another repository)");
        assert!(!nested.join(".git").exists());
        assert_eq!(sh(&outer, &["rev-list", "--count", "HEAD"]), "1", "the project was not committed to");
        // unless the project ignores the folder (a gitignored spaces/): then the space keeps its own
        std::fs::write(outer.join(".gitignore"), "spaces/\n").unwrap();
        let ignored = outer.join("spaces/brand");
        std::fs::create_dir_all(&ignored).unwrap();
        std::fs::write(ignored.join("ontology.yaml"), "name: b\nformat: 5\n").unwrap();
        assert_eq!(home(&ignored, &outer.join("spaces")), Home::Nowhere);
        assert_eq!(init_space(&ignored, &outer.join("spaces"), PAGE), "on");
        assert!(ignored.join(".git").is_dir());
        // no git on this machine: skipped, not failed
        let bare = starter("nogit");
        FAKE_GIT.with(|g| *g.borrow_mut() = Some(bare.join("no-such-dir/git").to_string_lossy().to_string()));
        let said = init_space(&bare, &bare, PAGE);
        let info = git_info(&bare, &bare);
        FAKE_GIT.with(|g| *g.borrow_mut() = None);
        assert_eq!(said, "off (git not found)");
        assert_eq!(info["history"], "off (git not found)");
        assert!(!bare.join(".git").exists());
        let _ = std::fs::remove_dir_all(&outer);
        let _ = std::fs::remove_dir_all(&bare);
    }

    #[test]
    fn changes_commit_by_default_only_where_the_repository_is_the_ontologys() {
        if !git_available() {
            return;
        }
        let on = EditConfig { allow: true, ..Default::default() };
        // the space's own repository
        let own = starter("own");
        init_space(&own, &own, PAGE);
        assert!(on.for_space(&own, &own).commit);
        assert!(!EditConfig { policy: CommitPolicy::Never, ..on }.for_space(&own, &own).commit, "--no-commit-edits");
        assert!(!EditConfig::default().for_space(&own, &own).commit, "no edits, no commits");
        // one repository for the whole folder of spaces
        let root = scratch("spaces-root");
        std::fs::create_dir_all(&root).unwrap();
        outer_repo(&root);
        let space = root.join("brand");
        std::fs::create_dir_all(&space).unwrap();
        std::fs::write(space.join("ontology.yaml"), "name: brand\nformat: 5\n").unwrap();
        assert!(on.for_space(&space, &root).commit);
        assert_eq!(init_space(&space, &root, PAGE), "on");
        assert!(!space.join(".git").exists(), "no repository inside a repository");
        assert_eq!(sh(&root, &["log", "-1", "--format=%an|%s"]), "person via page|Start the space brand");
        // some other project, the space deeper inside it: left alone unless --commit-edits
        let deep = root.join("brand/../projects/x/onto");
        std::fs::create_dir_all(&deep).unwrap();
        assert!(!on.for_space(&deep, &root.join("projects/x/onto")).commit);
        assert!(EditConfig { policy: CommitPolicy::Always, ..on }.for_space(&deep, &deep).commit, "--commit-edits");

        // and a write in the space's own history is one commit in words, by whoever made it
        let cfg = on.for_space(&own, &own);
        let before = validate::validate(&load(&own));
        let text = "entity: Widget\ndescription: A thing we sell.\nproperties:\n  widget_id: { type: string, key: true }\n";
        let out = apply(&own, cfg, &before, "types/widget.yaml", Change::Write(text.into()), &Note { via: "agent via MCP", summary: "An agent learned: created Widget", reason: "The user sells widgets.", accepted_by: Some(PAGE), ..Default::default() }, None);
        assert!(out.written && out.commit.is_some() && out.git_error.is_none(), "{:?}", out);
        assert_eq!(sh(&own, &["log", "-1", "--format=%an <%ae>|%cn|%s|%b"]), "agent via MCP <agent-via-mcp@localhost>|person via page|An agent learned: created Widget|The user sells widgets.");
        // a bound caller is in the author's name, never its address (#68)
        assert_eq!(identity("agent via MCP as Assistant"), ("agent via MCP as Assistant".to_string(), "agent-via-mcp@localhost".to_string()));
        assert_eq!(identity("agent via MCP (Claude Code) as Restock bot").1, identity("agent via MCP (Claude Code)").1);
        // saving the same text again is not a new commit
        let again = apply(&own, cfg, &validate::validate(&load(&own)), "types/widget.yaml", Change::Write(text.into()), &Note::via(PAGE), None);
        assert!(again.written && again.commit.is_none() && again.git_error.is_none(), "{:?}", again);
        assert_eq!(sh(&own, &["rev-list", "--count", "HEAD"]), "2");
        let _ = std::fs::remove_dir_all(&own);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn undo_goes_through_the_same_gate_as_a_save() {
        if !git_available() {
            return;
        }
        let dir = starter("undo");
        init_space(&dir, &dir, PAGE);
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let report = |d: &Path| validate::validate(&load(d));
        let head = |d: &Path| sh(d, &["rev-parse", "HEAD"]);
        // A: a new entity; B: another that links to it; C: a glossary word; D: another word, far from C
        let widget = "entity: Widget\nproperties:\n  widget_id: { type: string, key: true }\n";
        let a = apply(&dir, cfg, &report(&dir), "types/widget.yaml", Change::Write(widget.into()), &Note { via: PAGE, summary: "created Widget", ..Default::default() }, None);
        let gadget = "entity: Gadget\nproperties:\n  gadget_id: { type: string, key: true }\nrelationships:\n  uses: { to: Widget, cardinality: many-to-one }\n";
        let b = apply(&dir, cfg, &report(&dir), "types/gadget.yaml", Change::Write(gadget.into()), &Note { via: PAGE, summary: "created Gadget", ..Default::default() }, None);
        assert!(a.commit.is_some() && b.commit.is_some(), "{:?} {:?}", a, b);
        let glossary = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let c_text = glossary.replace("  - term: client\n", "  - term: patron\n    means: Customer\n  - term: client\n");
        let c = apply(&dir, cfg, &report(&dir), "glossary.yaml", Change::Write(c_text.clone()), &Note { via: PAGE, summary: "added the word patron", ..Default::default() }, None);
        let d_text = format!("{}  - term: purse\n    means: Account\n", c_text);
        let d = apply(&dir, cfg, &report(&dir), "glossary.yaml", Change::Write(d_text), &Note { via: PAGE, summary: "added the word purse", ..Default::default() }, None);
        assert!(c.commit.is_some() && d.commit.is_some());

        // undoing A would leave Gadget pointing at nothing: refused, nothing written, no commit
        let tip = head(&dir);
        let out = undo(&dir, cfg, &report(&dir), a.commit.as_deref().unwrap(), PAGE);
        assert!(!out.written && !out.ok, "{:?}", out);
        assert!(out.diagnostics.iter().any(|x| x.level == Level::Error && x.message.contains("Widget")), "{:?}", out.diagnostics);
        assert!(dir.join("types/widget.yaml").exists(), "the tree is unchanged");
        assert_eq!(head(&dir), tip, "and so is the history");

        // undoing C, an older change, keeps D's later word
        let out = undo(&dir, cfg, &report(&dir), c.commit.as_deref().unwrap(), PAGE);
        assert!(out.written && out.commit.is_some(), "{:?}", out);
        let now = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        assert!(!now.contains("patron") && now.contains("purse"), "{}", now);
        assert_eq!(sh(&dir, &["log", "-1", "--format=%an|%s"]), "person via page|Undo: Added the word patron");

        // X rewrites a whole file (as a patch does the first time) and changes one sentence; Y then changes
        // another sentence in the rewritten text: the lines clash, the YAML does not, so X alone is undone
        let original = std::fs::read_to_string(dir.join("types/customer.yaml")).unwrap();
        let mut doc: Yaml = serde_yaml::from_str(&original).unwrap();
        doc["entities"][0]["description"] = Yaml::String("Someone who buys from us.".into());
        let x = apply(&dir, cfg, &report(&dir), "types/customer.yaml", Change::Write(serde_yaml::to_string(&doc).unwrap()), &Note { via: PAGE, summary: "described Customer", ..Default::default() }, None);
        doc["entities"][1]["description"] = Yaml::String("Money we hold for a customer.".into());
        let y = apply(&dir, cfg, &report(&dir), "types/customer.yaml", Change::Write(serde_yaml::to_string(&doc).unwrap()), &Note { via: "agent via MCP", summary: "described Account", ..Default::default() }, None);
        assert!(x.commit.is_some() && y.commit.is_some());
        let out = undo(&dir, cfg, &report(&dir), x.commit.as_deref().unwrap(), PAGE);
        assert!(out.written, "{:?}", out);
        let back: Yaml = serde_yaml::from_str(&std::fs::read_to_string(dir.join("types/customer.yaml")).unwrap()).unwrap();
        assert_eq!(back["entities"][0]["description"].as_str(), Some("A person or company that has signed up with us."), "X is undone");
        assert_eq!(back["entities"][1]["description"].as_str(), Some("Money we hold for a customer."), "Y stays");
        // and two edits of the very same sentence really clash: refused, nothing written
        doc["entities"][1]["description"] = Yaml::String("Money held.".into());
        let z = apply(&dir, cfg, &report(&dir), "types/customer.yaml", Change::Write(serde_yaml::to_string(&doc).unwrap()), &Note { via: PAGE, summary: "shortened Account", ..Default::default() }, None);
        assert!(z.commit.is_some());
        let tip = head(&dir);
        let out = undo(&dir, cfg, &report(&dir), y.commit.as_deref().unwrap(), PAGE);
        assert!(!out.written && out.refused.as_deref().unwrap_or("").contains("in the same lines"), "{:?}", out);
        assert_eq!(head(&dir), tip);

        // B then A, newest first, both go
        assert!(undo(&dir, cfg, &report(&dir), b.commit.as_deref().unwrap(), PAGE).written);
        assert!(!dir.join("types/gadget.yaml").exists());
        assert!(undo(&dir, cfg, &report(&dir), a.commit.as_deref().unwrap(), PAGE).written);
        assert!(!dir.join("types/widget.yaml").exists());
        // the same undo twice has nothing left to do; the first commit has nothing before it
        assert!(undo(&dir, cfg, &report(&dir), a.commit.as_deref().unwrap(), PAGE).refused.unwrap().contains("nothing to undo"));
        let first = sh(&dir, &["rev-list", "--max-parents=0", "HEAD"]);
        assert!(undo(&dir, cfg, &report(&dir), &first, PAGE).refused.unwrap().contains("where this history starts"));
        assert!(undo(&dir, cfg, &report(&dir), "--upload-pack=x", PAGE).refused.is_some(), "only hex ids");

        let log = git_log(&dir, 50, None).unwrap();
        let messages: Vec<&str> = log["commits"].as_array().unwrap().iter().map(|c| c["message"].as_str().unwrap()).collect();
        assert_eq!(messages[0], "Undo: Created Widget");
        assert_eq!(*messages.last().unwrap(), "Start the space");
        assert_eq!(log["total"], 12, "start, seven changes, four undos");
        let shown = git_show(&dir, b.commit.as_deref().unwrap()).unwrap();
        assert!(shown["diff"].as_str().unwrap().contains("+++ b/types/gadget.yaml"), "{}", shown["diff"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remotes_are_named_by_where_they_live() {
        assert_eq!(remote_label("git@github.com:you/brand-two.git"), ("github.com".into(), "github.com/you/brand-two".into()));
        assert_eq!(remote_label("https://gitlab.com/team/onto.git"), ("gitlab.com".into(), "gitlab.com/team/onto".into()));
        assert_eq!(remote_label("ssh://git@bitbucket.org:22/a/b.git"), ("bitbucket.org".into(), "bitbucket.org/a/b".into()));
        assert_eq!(remote_label("/Volumes/Shared/onto.git"), ("this computer".into(), "/Volumes/Shared/onto.git".into()));
        assert_eq!(remote_label("file:///srv/onto.git"), ("this computer".into(), "/srv/onto.git".into()));
        assert_eq!(identity("agent via MCP"), ("agent via MCP".into(), "agent-via-mcp@localhost".into()));
        assert!(in_words("fatal: could not read Username for 'https://github.com': terminal prompts disabled", "github.com").starts_with("git could not sign in to github.com"));
        // "403" in a folder name (a process id, a year) is not git's HTTP 403
        assert!(in_words("fatal: '/tmp/lorefile-http-spaces-7105-24031/nowhere.git' does not appear to be a git repository", "this computer").starts_with("There is no repository"));
        assert!(in_words("fatal: unable to access 'https://github.com/you/x.git/': The requested URL returned error: 403", "github.com").starts_with("git could not sign in to github.com"));
        assert!(in_words("git@github.com: Permission denied (publickey).", "github.com").contains("SSH address"));
    }

    // -- grades --

    /// A copy of the e-commerce example with its own history, no trust.yaml.
    fn shop(tag: &str) -> (PathBuf, EditConfig) {
        let dir = scratch(tag);
        copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &dir);
        let cfg = if git_available() {
            init_space(&dir, &dir, PAGE);
            EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir)
        } else {
            EditConfig { allow: true, ..Default::default() }
        };
        (dir, cfg)
    }

    fn copy(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if e.path().is_dir() { copy(&e.path(), &dst.join(&name)) } else { std::fs::copy(e.path(), dst.join(&name)).unwrap(); }
        }
    }

    fn book(dir: &Path) -> TrustBook {
        trust::parse(&std::fs::read_to_string(dir.join(trust::FILE)).unwrap_or_default()).unwrap()
    }

    fn metric_op(name: &str) -> Json {
        json!({ "op": "add_metric", "metric": name, "description": "Meta's reported conversion value over spend.", "basis": "attributed", "connection": "meta_ads", "tool": "get_insights", "params": { "level": "campaign" }, "measure": "sum(conversion_value) / sum(spend)", "grain": "week", "owner": "growth" })
    }

    #[test]
    fn an_agents_save_is_proposed_and_a_persons_accept_or_edit_makes_it_accepted() {
        let (dir, cfg) = shop("ladder");
        let ont = load(&dir);
        let before = validate::validate(&ont);
        assert!(!ont.graded.has_file && before.diags.iter().all(|d| !d.code.starts_with("E018") && d.code != "W113" && d.code != "W114"));
        // an agent with edits on: written, and in the same commit the grade is proposed
        let p = crate::patch::plan(&ont, &metric_op("blended_roas")).unwrap();
        let out = apply(&dir, cfg, &before, &p.file, Change::Write(p.text.clone()), &Note { via: "agent via MCP", summary: "An agent learned: added metric blended_roas", ..Default::default() }, Some(("metric", "blended_roas")));
        assert!(out.written, "{:?}", out);
        assert_eq!(out.stamped, vec!["metric blended_roas: proposed".to_string()]);
        let b = book(&dir);
        assert_eq!(b.metrics["blended_roas"].grade, Grade::Proposed);
        assert_eq!(b.metrics["blended_roas"].by, "agent via MCP");
        assert_eq!(b.metrics.len(), 1, "nothing else was graded");
        if cfg.commit {
            assert_eq!(sh(&dir, &["log", "-1", "--format=%an"]), "agent via MCP");
            assert_eq!(sh(&dir, &["show", "--format=", "--name-only", "HEAD"]), "logic/measurement.yaml\ntrust.yaml", "fact and grade in one commit");
        }
        let ont = load(&dir);
        assert_eq!(ont.grade_of(TKind::Metric, "blended_roas").grade, Some(Grade::Proposed));
        let d = ont.describe("blended_roas").unwrap();
        assert_eq!(d["basis"], "attributed");
        assert!(d["trust"]["say"].as_str().unwrap().starts_with("Unverified: an agent proposed this definition on"), "{}", d["trust"]);
        // a person's edit in the page: accepted
        let text = std::fs::read_to_string(dir.join(&p.file)).unwrap().replace("Meta's reported conversion value over spend.", "Meta's reported conversion value over Meta spend.");
        let out = apply(&dir, cfg, &validate::validate(&ont), &p.file, Change::Write(text), &Note::via("Priya via page"), None);
        assert!(out.written, "{:?}", out);
        let r = &book(&dir).metrics["blended_roas"];
        assert_eq!((r.grade, r.by.as_str()), (Grade::Accepted, "Priya via page"));
        // an agent's proposal accepted by a person: the person's grade, the agent the author
        let ont = load(&dir);
        let p = crate::patch::plan(&ont, &json!({ "op": "add_term", "term": "cart", "means": "Order" })).unwrap();
        let out = apply(&dir, cfg, &validate::validate(&ont), &p.file, Change::Write(p.text), &Note { via: "agent via MCP", summary: "An agent learned: added the word cart", accepted_by: Some("Priya via page"), ..Default::default() }, None);
        assert!(out.written, "{:?}", out);
        let r = &book(&dir).terms["cart"];
        assert_eq!((r.grade, r.by.as_str()), (Grade::Accepted, "Priya via page"));
        if cfg.commit {
            assert_eq!(sh(&dir, &["log", "-1", "--format=%an|%cn"]), "agent via MCP|Priya via page");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_check_needs_a_source_and_a_note_and_only_a_recipe_change_undoes_it() {
        let (dir, cfg) = shop("check");
        let report = |d: &Path| validate::validate(&load(d));
        let check = |against: &str, note: &str| GradeOp::Check { kind: TKind::Metric, name: "success".into(), against: against.into(), note: note.into() };
        // ungraded: accept first
        let out = grade(&dir, cfg, &report(&dir), &check("shop_bigquery", "412 paid orders"), "Priya via page");
        assert!(out.refused.as_deref().unwrap_or("").contains("accepts it first"), "{:?}", out);
        let out = grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, "Priya via page");
        assert!(out.written, "{:?}", out);
        assert!(grade(&dir, cfg, &report(&dir), &check("", "412"), "Priya via page").refused.is_some(), "no source");
        assert!(grade(&dir, cfg, &report(&dir), &check("shop_bigquery", " "), "Priya via page").refused.is_some(), "no note");
        assert!(grade(&dir, cfg, &report(&dir), &check("nowhere", "412"), "Priya via page").refused.is_some(), "not a source");
        let out = grade(&dir, cfg, &report(&dir), &check("shop_bigquery", "412 paid orders for 16–22 Nov, the same as Shopify's own report"), "Priya via page");
        assert!(out.written, "{:?}", out);
        if cfg.commit {
            assert_eq!(sh(&dir, &["log", "-1", "--format=%an|%s"]), "Priya via page|Checked metric success against shop_bigquery");
        }
        let checked = book(&dir).metrics["success"].clone();
        assert_eq!((checked.grade, checked.against.as_deref()), (Grade::Checked, Some("shop_bigquery")));
        assert_eq!(load(&dir).describe("success").unwrap()["trust"]["say"], "Checked against shop_bigquery by Priya on ".to_string() + &trust::short_date(&checked.at) + ".");
        // a person changes only the words: still checked, fresh fingerprint
        let file = dir.join("logic/measurement.yaml");
        let original = std::fs::read_to_string(&file).unwrap();
        let words = original.replace("The one number the business is run on: paid orders.", "The one number the business runs on: paid orders.");
        let out = apply(&dir, cfg, &report(&dir), "logic/measurement.yaml", Change::Write(words.clone()), &Note::via(PAGE), None);
        assert!(out.written, "{:?}", out);
        let now = book(&dir).metrics["success"].clone();
        assert_eq!(now.grade, Grade::Checked);
        assert_ne!(now.of, checked.of, "a fresh fingerprint");
        assert_eq!(load(&dir).grade_of(TKind::Metric, "success").grade, Some(Grade::Checked));
        // the recipe (the filter): the check was of the old recipe, so accepted
        let recipe = words.replace("status not in ('cancelled', 'returned')", "status not in ('cancelled')");
        let out = apply(&dir, cfg, &report(&dir), "logic/measurement.yaml", Change::Write(recipe), &Note::via(PAGE), None);
        assert!(out.written, "{:?}", out);
        let now = book(&dir).metrics["success"].clone();
        assert_eq!((now.grade, now.against), (Grade::Accepted, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_or_renaming_leaves_no_orphan_and_a_batch_stamps_in_one_commit() {
        let (dir, cfg) = shop("delete");
        let ont = load(&dir);
        let plan = crate::patch::plan_many(&ont, &[metric_op("m_one"), metric_op("m_two"), metric_op("m_three"), json!({ "op": "add_term", "term": "basket2", "means": "Order" }), json!({ "op": "add_term", "term": "trolley", "means": "Order" })]).unwrap();
        let out = apply_many(&dir, cfg, &validate::validate(&ont), &plan.files, &Note::via("agent via MCP"), None);
        assert!(out.written, "{:?}", out);
        assert_eq!(out.stamped.len(), 5, "{:?}", out.stamped);
        if cfg.commit {
            assert_eq!(sh(&dir, &["rev-list", "--count", "HEAD"]), "2", "one commit for the batch");
        }
        // rename m_one to m_uno, delete m_two
        let file = dir.join("logic/measurement.yaml");
        let text = std::fs::read_to_string(&file).unwrap().replace("metric: m_one", "metric: m_uno");
        let mut doc: Yaml = serde_yaml::from_str(&text).unwrap();
        let list = doc["metrics"].as_sequence_mut().unwrap();
        list.retain(|m| m["metric"].as_str() != Some("m_two"));
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "logic/measurement.yaml", Change::Write(serde_yaml::to_string(&doc).unwrap()), &Note::via(PAGE), None);
        assert!(out.written, "{:?}", out);
        let b = book(&dir);
        assert!(!b.metrics.contains_key("m_one") && !b.metrics.contains_key("m_two"), "{:?}", b.metrics.keys());
        assert_eq!(b.metrics["m_uno"].grade, Grade::Accepted, "the new name is a person's");
        assert_eq!(b.metrics["m_three"].grade, Grade::Proposed, "untouched entries stay as they were");
        assert!(validate::validate(&load(&dir)).diags.iter().all(|d| d.code != "W114"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_behind_the_grades_back_stops_it_counting_until_accepted_again() {
        let (dir, cfg) = shop("behind");
        let report = |d: &Path| validate::validate(&load(d));
        assert!(grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, PAGE).written);
        // comments, spacing and key order do not count
        let file = dir.join("logic/measurement.yaml");
        let original = std::fs::read_to_string(&file).unwrap();
        // the owner moves up to the top of the metric, with a comment and a blank line
        let shuffled = original
            .replacen("    owner: Growth\n    caveats: >\n      Platform", "    caveats: >\n      Platform", 1)
            .replacen("  - metric: success\n", "  - metric: success\n    # who decides\n    owner: Growth\n\n", 1);
        assert_ne!(shuffled, original);
        std::fs::write(&file, &shuffled).unwrap();
        assert_eq!(load(&dir).grade_of(TKind::Metric, "success").grade, Some(Grade::Accepted), "still the same thing");
        // the filter edited by hand: W113, ungraded with changed_since
        std::fs::write(&file, original.replace("payment_status = 'paid'", "payment_status in ('paid', 'pending')")).unwrap();
        let ont = load(&dir);
        let rep = validate::validate(&ont);
        let w: Vec<&Diag> = rep.diags.iter().filter(|d| d.code == "W113").collect();
        assert_eq!(w.len(), 1, "{:?}", rep.diags);
        assert!(w[0].message.starts_with("metric success changed since it was accepted (a person, "), "{}", w[0].message);
        let t = &ont.describe("success").unwrap()["trust"];
        assert_eq!(t["grade"], "ungraded");
        assert!(t["changed_since"].as_str().unwrap().starts_with("accepted "), "{}", t);
        // accept again: cleared
        assert!(grade(&dir, cfg, &rep, &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, "person via CLI").written);
        assert!(report(&dir).diags.iter().all(|d| d.code != "W113"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_grade_covers_the_source_it_reads_and_every_meaning_of_a_word() {
        let (dir, cfg) = shop("reads");
        let report = |d: &Path| validate::validate(&load(d));
        for (k, n) in [(TKind::Metric, "success"), (TKind::Binding, "Order"), (TKind::Term, "basket")] {
            assert!(grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: k, name: n.into() }, PAGE).written);
        }
        // the same recipe over another dataset is another number: an agent re-pointing the source would overwrite the grade
        let src = std::fs::read_to_string(dir.join("sources/shop_bigquery.yaml")).unwrap();
        assert!(src.contains("dataset: shop\n"));
        let moved = src.replace("dataset: shop\n", "dataset: someone_elses\n");
        let held = graded_overwrites(&dir, &[("sources/shop_bigquery.yaml".to_string(), moved.clone())]);
        assert_eq!(held.len(), 1, "{:?}", held);
        assert!(held[0].starts_with("metric success is accepted"), "{:?}", held);
        // only the words of the source changed: nothing a grade depends on
        assert!(graded_overwrites(&dir, &[("sources/shop_bigquery.yaml".to_string(), src.replace("The analytics warehouse", "The warehouse"))]).is_empty());
        // re-pointed by hand: the grade stops counting
        std::fs::write(dir.join("sources/shop_bigquery.yaml"), &moved).unwrap();
        let ont = load(&dir);
        assert!(ont.grade_of(TKind::Metric, "success").changed, "the metric reads the moved source");
        assert_eq!(ont.grade_of(TKind::Binding, "Order").grade, Some(Grade::Accepted), "Order reads another source");
        assert!(validate::validate(&ont).diags.iter().any(|d| d.code == "W113" && d.message.starts_with("metric success changed")));
        std::fs::write(dir.join("sources/shop_bigquery.yaml"), &src).unwrap();
        // a second meaning for an accepted word, in another file, is a change to that word
        // the tool an agent asks "where do Order rows live" says who stands behind the answer
        let ont = load(&dir);
        assert_eq!(crate::data::DataLayer::new(&ont).where_is("Order").unwrap()["trust"]["grade"], "accepted");
        // --keep-grades never restores a line the compiler would reject, even when the fingerprint matches
        let mut claimed = book(&dir);
        let good = claimed.metrics["success"].clone();
        claimed.metrics.insert("success".into(), TrustRecord { grade: Grade::Checked, against: Some("warehouse_x".into()), note: Some("n".into()), ..good.clone() });
        claimed.terms.insert("basket".into(), TrustRecord { grade: Grade::Checked, against: Some("shop_bigquery".into()), note: Some("n".into()), ..claimed.terms["basket"].clone() });
        let (kept, dropped) = trust::keep_matching(&ont, &claimed);
        assert!(kept.metrics.is_empty() && kept.terms.is_empty() && kept.bindings.contains_key("Order"), "{:?}", kept);
        assert_eq!(dropped.len(), 2, "{:?}", dropped);
        let held = graded_overwrites(&dir, &[("a_terms.yaml".to_string(), "terms:\n  - term: basket\n    means: Customer\n".to_string())]);
        assert!(held.len() == 1 && held[0].starts_with("also-called word \"basket\" is accepted"), "{:?}", held);
        std::fs::write(dir.join("a_terms.yaml"), "terms:\n  - term: basket\n    means: Customer\n").unwrap();
        assert!(load(&dir).grade_of(TKind::Term, "basket").changed, "written by hand, whatever order the files load in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vouching_for_all_leaves_what_changed_or_was_proposed_for_a_look_each() {
        let (dir, cfg) = shop("vouch");
        let report = |d: &Path| validate::validate(&load(d));
        assert!(grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, PAGE).written);
        let file = dir.join("logic/measurement.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("payment_status = 'paid'", "payment_status in ('paid', 'pending')")).unwrap();
        assert!(load(&dir).grade_of(TKind::Metric, "success").changed);
        let out = grade(&dir, cfg, &report(&dir), &GradeOp::VouchAll, PAGE);
        assert!(out.written, "{:?}", out);
        let ont = load(&dir);
        assert!(ont.grade_of(TKind::Metric, "success").changed, "nobody looked at the edited metric, so it is still changed");
        assert_eq!(ont.grade_of(TKind::Metric, "paid_performance").grade, Some(Grade::Accepted));
        assert_eq!(ont.graded.counts().ungraded, 1, "only the changed one is left");
        assert!(grade(&dir, cfg, &report(&dir), &GradeOp::VouchAll, PAGE).refused.unwrap().contains("need a look each"));
        // other spellings of the grades file are the grades file
        for f in ["Trust.yaml", "TRUST.yaml", "trust.yml"] {
            assert!(is_trust_file(f), "{}", f);
            assert_eq!(apply(&dir, cfg, &report(&dir), f, Change::Write("trust: {}\n".into()), &Note::via("agent via MCP"), None).refused.as_deref(), Some(trust::REFUSED), "{}", f);
        }
        assert!(!is_trust_file("logic/trust.yaml"), "elsewhere it is just a file the loader refuses");
        // a note is kept short and plain
        assert_eq!(trust::clean_note("  412 =\u{7f}\n 412  "), "412 = 412");
        assert_eq!(trust::clean_note(&"x".repeat(2000)).chars().count(), trust::NOTE_MAX + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn grades_that_make_no_sense_or_name_nothing_are_flagged() {
        let (dir, _) = shop("e018");
        std::fs::write(dir.join("trust.yaml"), "trust:\n  metrics:\n    gone: { grade: accepted, by: x, at: 2026-11-26, of: abc }\n    success: { grade: checked, by: x, at: 2026-11-26, of: abc, against: nowhere, note: n }\n  terms:\n    basket: { grade: checked, by: x, at: 2026-11-26, of: abc, against: shop_bigquery, note: n }\n  guardrails:\n    EC-001: { grade: checked, by: x, at: 2026-11-26, of: \"\" }\n").unwrap();
        let rep = validate::validate(&load(&dir));
        let has = |code: &str, bit: &str| rep.diags.iter().any(|d| d.code == code && d.message.contains(bit));
        assert!(has("W114", "metric gone"), "{:?}", rep.diags);
        assert!(has("E018", "`nowhere`"), "{:?}", rep.diags);
        assert!(has("E018", "also-called word \"basket\" is marked checked"), "{:?}", rep.diags);
        assert!(has("E018", "guardrail EC-001 has a grade with no fingerprint"), "{:?}", rep.diags);
        assert!(has("E018", "without against"), "{:?}", rep.diags);
        // a trust file anywhere else, or a grade key in a fact file, is an error
        std::fs::write(dir.join("logic/trust.yaml"), "trust: {}\n").unwrap();
        assert!(validate::validate(&load(&dir)).diags.iter().any(|d| d.code == "E001" && d.message.contains("logic/trust.yaml")));
        std::fs::remove_file(dir.join("logic/trust.yaml")).unwrap();
        let m = std::fs::read_to_string(dir.join("logic/measurement.yaml")).unwrap().replacen("    grain: day\n", "    grain: day\n    grade: checked\n", 1);
        std::fs::write(dir.join("logic/measurement.yaml"), m).unwrap();
        assert!(validate::validate(&load(&dir)).diags.iter().any(|d| d.code == "E001" && d.message.contains("unknown field `grade`")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_trust_file_changes_nothing_and_nobody_but_lorefile_writes_one() {
        for ex in ["ecommerce", "supply-chain", "b2b-sales"] {
            let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(ex);
            let ont = load(&d);
            assert!(!ont.graded.has_file);
            assert!(!ont.summary_markdown().contains("Trust ("), "no Trust line without trust.yaml");
            // an empty trust file adds no diagnostic
            let (dir, _) = (scratch(ex), ());
            copy(&d, &dir);
            let plain = serde_json::to_string(&validate::validate(&load(&dir)).diags).unwrap();
            std::fs::write(dir.join("trust.yaml"), "trust: {}\n").unwrap();
            assert_eq!(serde_json::to_string(&validate::validate(&load(&dir)).diags).unwrap(), plain);
            let _ = std::fs::remove_dir_all(&dir);
        }
        let (dir, cfg) = shop("refuse");
        let before = validate::validate(&load(&dir));
        let out = apply(&dir, cfg, &before, "trust.yaml", Change::Write("trust: {}\n".into()), &Note::via(PAGE), None);
        assert_eq!(out.refused.as_deref(), Some(trust::REFUSED));
        let out = apply_many(&dir, cfg, &before, &[("trust.yaml".into(), "trust: {}\n".into())], &Note::via("agent via MCP"), None);
        assert_eq!(out.refused.as_deref(), Some(trust::REFUSED));
        assert!(!dir.join("trust.yaml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_takes_the_grade_back_with_the_fact() {
        if !git_available() {
            return;
        }
        let (dir, cfg) = shop("undo-grade");
        let report = |d: &Path| validate::validate(&load(d));
        let p = crate::patch::plan(&load(&dir), &metric_op("blended_roas")).unwrap();
        let added = apply(&dir, cfg, &report(&dir), &p.file, Change::Write(p.text), &Note::via("agent via MCP"), None);
        assert!(added.commit.is_some());
        assert!(grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, PAGE).written);
        let checked = grade(&dir, cfg, &report(&dir), &GradeOp::Check { kind: TKind::Metric, name: "success".into(), against: "shop_bigquery".into(), note: "412 both".into() }, PAGE);
        assert!(checked.commit.is_some());
        // undo of the check: accepted again
        let out = undo(&dir, cfg, &report(&dir), checked.commit.as_deref().unwrap(), PAGE);
        assert!(out.written, "{:?}", out);
        assert_eq!(book(&dir).metrics["success"].grade, Grade::Accepted);
        // undo of the commit that added the metric: its entry goes too, success stays
        let out = undo(&dir, cfg, &report(&dir), added.commit.as_deref().unwrap(), PAGE);
        assert!(out.written, "{:?}", out);
        let b = book(&dir);
        assert!(!b.metrics.contains_key("blended_roas") && b.metrics.contains_key("success"), "{:?}", b.metrics.keys());
        assert!(out.stamped.is_empty(), "undo stamps nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.8: a folder that came from somewhere else may hold a link where Lorefile keeps its own files.
    /// Nothing is written through it: a save, a proposal, Start history and the shipped examples leave
    /// what it points at alone, and those a person asked for say why.
    #[cfg(unix)]
    #[test]
    fn nothing_is_written_through_a_link_where_lorefile_keeps_its_own_files() {
        use std::os::unix::fs::symlink;
        let (dir, away) = (starter("own-link"), scratch("own-link-away"));
        std::fs::create_dir_all(&away).unwrap();
        let is_link = |p: &Path| format!("{} is a link, and Lorefile writes none of its own files through a link. Remove the link and try again.", p.display());
        let cfg = EditConfig { allow: true, ..Default::default() };
        let glossary = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let save = || apply_many(&dir, cfg, &validate::validate(&load(&dir)), &[("glossary.yaml".into(), glossary.replace("term: client", "term: clientele"))], &Note::via(PAGE), None);
        let propose = |d: &Path| crate::proposals::store(d, "glossary.yaml", "terms: []\n", "why", "agent via MCP", &Outcome::default(), "a word", |_| {});
        let names = |d: &Path| files_under(d).into_iter().map(|(f, _, _)| f).collect::<Vec<_>>();

        symlink(&away, dir.join(".lorefile")).unwrap();
        let said = is_link(&dir.join(".lorefile"));
        assert_eq!(save().refused.as_deref(), Some(said.as_str()));
        assert_eq!(std::fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary);
        assert_eq!(propose(&dir).unwrap_err(), said);
        // event: none; a test's own line, which must go nowhere
        crate::proposals::log(&dir, PAGE, "a line", "glossary.yaml");
        if git_available() {
            assert_eq!(init_space(&dir, &dir, PAGE), format!("off (git could not start a repository: {})", said));
            assert!(!dir.join(".git").exists());
        }
        let reg = crate::spaces::Registry::discover(&dir, true, false).unwrap();
        assert!(reg.examples_dir.is_some_and(|d| !d.starts_with(&dir)), "the shipped examples go to the temporary folder");
        assert_eq!(names(&away), Vec::<String>::new(), "nothing where the link points");

        // a folder of its own with links inside it: a save goes on, and each file they name stays as it was
        std::fs::remove_file(dir.join(".lorefile")).unwrap();
        std::fs::create_dir_all(dir.join(".lorefile/examples")).unwrap();
        std::fs::write(away.join("mine.txt"), "mine").unwrap();
        for own in ["activity.jsonl", "writing"] {
            symlink(away.join("mine.txt"), dir.join(".lorefile").join(own)).unwrap();
        }
        symlink(&away, dir.join(".lorefile/proposals")).unwrap();
        // a pack: every build ships those, and the library on its own ships nothing else
        symlink(&away, dir.join(".lorefile/examples").join(&crate::spaces::pack_names()[0])).unwrap();
        let out = save();
        assert!(out.written, "{:?}", out);
        // event: none; a test's own line, which must go nowhere
        crate::proposals::log(&dir, PAGE, "a line", "glossary.yaml");
        assert_eq!(propose(&dir).unwrap_err(), is_link(&dir.join(".lorefile/proposals")));
        assert!(crate::spaces::Registry::discover(&dir, true, false).unwrap().examples_dir.is_some_and(|d| !d.starts_with(&dir)));
        assert_eq!((names(&away), std::fs::read_to_string(away.join("mine.txt")).unwrap()), (vec!["mine.txt".to_string()], "mine".to_string()));

        // with no link: the first proposal makes the folder, hidden from git
        let fresh = starter("own-fresh");
        assert!(propose(&fresh).is_ok());
        assert_eq!(std::fs::read_to_string(fresh.join(".lorefile/.gitignore")).unwrap(), "*\n");
        for d in [dir, away, fresh] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// 0.4.8: Undo of an older change keeps what a person said is different on purpose since, and
    /// Undo of that word itself takes only it back.
    #[test]
    fn undo_keeps_the_pairs_said_to_be_different_since() {
        if !git_available() {
            return;
        }
        let (dir, cfg) = shop("undo-distinct");
        let report = |d: &Path| validate::validate(&load(d));
        let p = crate::patch::plan(&load(&dir), &metric_op("blended_roas")).unwrap();
        assert!(apply(&dir, cfg, &report(&dir), &p.file, Change::Write(p.text), &Note::via("agent via MCP"), None).written);
        let accepted = grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "success".into() }, PAGE);
        let said = grade(&dir, cfg, &report(&dir), &GradeOp::Distinct { a: "metric:success".into(), b: "metric:blended_roas".into(), why: "One is a rate.".into() }, PAGE);
        assert!(accepted.written && said.written, "{:?} {:?}", accepted, said);
        let pairs = book(&dir).distinct;
        assert_eq!(pairs.len(), 1);
        let out = undo(&dir, cfg, &report(&dir), accepted.commit.as_deref().unwrap(), PAGE);
        assert!(out.written, "{:?}", out);
        let b = book(&dir);
        assert_ne!(b.metrics.get("success").map(|r| r.grade), Some(Grade::Accepted), "the undone grade went back");
        assert_eq!(b.distinct, pairs, "the pair said since stays");
        assert!(grade(&dir, cfg, &report(&dir), &GradeOp::Accept { kind: TKind::Metric, name: "blended_roas".into() }, PAGE).written);
        let out = undo(&dir, cfg, &report(&dir), said.commit.as_deref().unwrap(), PAGE);
        assert!(out.written, "{:?}", out);
        let b = book(&dir);
        assert!(b.distinct.is_empty(), "undoing the word itself takes it back");
        assert_eq!(b.metrics["blended_roas"].grade, Grade::Accepted, "and only it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_saves_at_once_both_land_their_grades() {
        let (dir, cfg) = shop("lock");
        let before = validate::validate(&load(&dir));
        let threads: Vec<_> = ["first", "second", "third"]
            .iter()
            .map(|n| {
                let (dir, before) = (dir.clone(), Report { diags: before.diags.clone() });
                let n = n.to_string();
                std::thread::spawn(move || {
                    let text = format!("metrics:\n  - metric: m_{}\n    description: x\n    owner: y\n    source: {{ connection: shop_bigquery, table: orders }}\n", n);
                    apply(&dir, cfg, &before, &format!("logic/{}.yaml", n), Change::Write(text), &Note::via("agent via MCP"), None)
                })
            })
            .collect();
        for t in threads {
            let out = t.join().unwrap();
            assert!(out.written, "{:?}", out);
        }
        let b = book(&dir);
        for n in ["m_first", "m_second", "m_third"] {
            assert!(b.metrics.contains_key(n), "{} landed: {:?}", n, b.metrics.keys());
        }
        assert!(!dir.join(".lorefile/trust.lock").exists(), "the lock is let go");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Format 5, amendment M3: who approves, who may call, and `checked_with:` wait for a person,
    /// decided by what the files change; a new action's approvals follow the server's mode.
    #[test]
    fn approvals_callers_and_checked_with_are_held_by_what_the_files_change() {
        let dir = scratch("m3");
        let refund = "action: refund_order\ndescription: Money back.\ninputs: { order: Order, amount: number }\nmay_be_called_by: [support-agent]\napprovals:\n  - when: amount < 50\n    by: nobody\n  - by: Owner\n";
        for (rel, text) in [
            ("ontology.yaml", "name: shop\nformat: 5\nchecked_with: 0.4.0\n"),
            ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties: { order_id: { type: string, key: true, description: id } }\n"),
            ("actions/refund.yaml", refund),
            ("functions/till.yaml", "function: issue_refund\ndescription: Refund at the till.\nruns: { kind: manual }\nmay_be_called_by: [billing-agent]\n"),
        ] {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        }
        let ont = load(&dir);
        let held = |rel: &str, text: String| person_only_from(&dir, &ont, &[(rel.to_string(), text)]);
        // an entry changed, reordered, or the list gone
        for text in [refund.replace("amount < 50", "amount < 60"), refund.replace("  - when: amount < 50\n    by: nobody\n  - by: Owner\n", "  - by: Owner\n  - when: amount < 50\n    by: nobody\n")] {
            assert_eq!(held("actions/refund.yaml", text), vec!["it changes who approves `refund_order` (only a person changes an approval)".to_string()]);
        }
        assert_eq!(held("actions/refund.yaml", refund.replace("  - by: Owner\n", "")), vec!["it removes who approves `refund_order` (only a person changes an approval)".to_string()]);
        // who may call, on an action and on a function
        assert_eq!(held("actions/refund.yaml", refund.replace("[support-agent]", "[support-agent, sales-agent]")), vec!["it changes who may call `refund_order` (only a person changes `may_be_called_by`)".to_string()]);
        assert_eq!(held("functions/till.yaml", "function: issue_refund\ndescription: Refund at the till.\nruns: { kind: manual }\n".into()), vec!["it changes who may call the function `issue_refund` (only a person changes `may_be_called_by`)".to_string()]);
        // renamed away: its approver and its callers are both said
        let away = held("actions/refund.yaml", refund.replace("action: refund_order", "action: refund_old"));
        assert!(away.iter().any(|w| w.starts_with("it removes the action `refund_order`, which needs approval")) && away.iter().any(|w| w.contains("which limits who may call it")), "{:?}", away);
        // checked_with, set or taken out
        for text in ["name: shop\nformat: 5\nchecked_with: 9.9.9\n", "name: shop\nformat: 5\n"] {
            assert_eq!(held("ontology.yaml", text.into()), vec!["it changes `checked_with:` in the manifest (only a person says which announced check changes they have seen)".to_string()]);
        }
        // a new action with approvals, and a description, follow the server's mode
        assert!(held("actions/void.yaml", "action: void_order\ndescription: Void.\ninputs: { order: Order }\nmay_be_called_by: [support-agent]\napprovals: [{ by: Owner }]\n".into()).is_empty());
        assert!(held("actions/refund.yaml", refund.replace("Money back.", "Give money back.")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.4 review, blocker 1: a change to the space's policy (preview `origin-policy@1`) waits for
    /// a person on every route: an entry removed, weakened, added, or the whole policy taken out.
    #[test]
    fn a_change_to_the_policy_is_held_for_a_person() {
        let dir = scratch("policy");
        let manifest = "name: shop\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Order, fields: [total] }\n    approvers: 2\n";
        for (rel, text) in [("ontology.yaml", manifest), ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties: { order_id: { type: string, key: true, description: id }, total: { type: number, description: What it cost. } }\n")] {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        }
        let ont = load(&dir);
        let held = |text: String| person_only_from(&dir, &ont, &[("ontology.yaml".to_string(), text)]);
        let said = vec!["it changes the space's policy (only a person changes which changes need more than one click)".to_string()];
        let base = "name: shop\nformat: 5\npreview: [origin-policy]\n";
        for text in [
            base.to_string(),
            format!("{}policy:\n  - when: {{ entity: Order, fields: [order_id] }}\n    approvers: 2\n", base),
            format!("{}  - when: {{ origin: web }}\n    deny: true\n", manifest),
            manifest.replace("approvers: 2", "approvers: 3"),
        ] {
            assert_eq!(held(text.clone()), said, "{}", text);
        }
        // the same policy, another key changed: not held for this
        assert!(held(manifest.replace("name: shop", "name: shop\ndescription: A shop.")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The 0.3.0 review's open question, decided 2026-12-10: an agent can't make a blocking guardrail
    /// stop less by itself, whichever file it changes.
    #[test]
    fn a_blocking_guardrail_stops_what_it_stopped_until_a_person_says_so() {
        let dir = scratch("blocks");
        let rules = "constraints:\n  - { id: AC-1, name: Empty first, applies_to: Account, rule: balance == 0.0, severity: block, rationale: Money would be stranded. }\n  - { id: AC-2, name: Open, applies_to: Account, rule: open == true, severity: warn }\n  - { id: AC-3, name: Limit, applies_to: Account, rule: \"balance <= {{limit}}\", severity: block }\n";
        let account = "entity: Account\ndescription: An account.\nproperties:\n  account_id: { type: string, key: true, description: id }\n  balance: { type: number, description: Money in it. }\n  open: { type: boolean, description: In use. }\n";
        let close = "action: close_account\ndescription: Close it.\ninputs: { account: Account }\n";
        let tidy = "action: tidy_up\ndescription: Tidy.\ninputs: { day: string }\nchecks: [AC-1]\n";
        let manifest = "name: bank\nformat: 5\nparams: { limit: 100 }\n";
        for (rel, text) in [("ontology.yaml", manifest), ("types/account.yaml", account), ("constraints/a.yaml", rules), ("actions/close.yaml", close), ("actions/tidy.yaml", tidy), ("actions/note.yaml", "action: note\ndescription: Write a note.\ninputs: { text: string }\n")] {
            put(&dir, rel, text);
        }
        let ont = load(&dir);
        assert!(validate::validate(&ont).ok(), "{:?}", validate::validate(&ont).errors());
        assert_eq!(ont.constraint("AC-3").unwrap().rule, "balance <= 100");
        let held = |rel: &str, text: &str| person_only_from(&dir, &ont, &[(rel.to_string(), text.to_string())]);
        let checks = |id: &str| vec![format!("it changes what the blocking guardrail {} checks (only a person does)", id)];
        let when = |a: &str, ids: &str| vec![format!("it checks `{}` against {} less than before (only a person changes what a blocking guardrail stops)", a, ids)];

        // the guardrail itself
        assert_eq!(held("constraints/a.yaml", &rules.replacen("severity: block", "severity: warn", 1)), vec!["it turns the blocking guardrail AC-1 to warn (only a person makes one softer)"]);
        assert_eq!(held("constraints/a.yaml", &rules.replacen("severity: block, ", "", 1)), vec!["it turns the blocking guardrail AC-1 to warn (only a person makes one softer)"]);
        assert_eq!(held("constraints/a.yaml", &rules.replace("balance == 0.0", "balance >= 0.0")), checks("AC-1"));
        assert_eq!(held("constraints/a.yaml", &rules.replacen("applies_to: Account", "applies_to: note", 1)), checks("AC-1"));
        for gone in [rules.replace("id: AC-1", "id: AC-9"), rules.lines().filter(|l| !l.contains("AC-1")).map(|l| format!("{}\n", l)).collect()] {
            let said = held("constraints/a.yaml", &gone);
            assert!(said.contains(&"it removes the blocking guardrail AC-1 (only a person removes or renames one)".to_string()), "{:?}", said);
        }
        assert_eq!(held("constraints/a.yaml", "").len(), 2, "an emptied file");
        assert_eq!(held("constraints/a.yaml", &rules.replace("id: AC-1", "id: ac-1")), vec!["it removes the blocking guardrail AC-1 (only a person removes or renames one)"]);
        assert_eq!(held("constraints/a.yaml", &rules.replacen("severity: block", "sql: \"balance > 5\", severity: block", 1)), checks("AC-1"));
        // a number it reads from the manifest
        assert_eq!(held("ontology.yaml", &manifest.replace("limit: 100", "limit: 100000")), checks("AC-3"));

        // where it runs: an input that is no account, or may be left out; `checks` without it; the action gone
        assert_eq!(held("actions/close.yaml", &close.replace("account: Account", "account: string")), when("close_account", "AC-1, AC-3"));
        assert_eq!(held("actions/close.yaml", &close.replace("account: Account", "account: Account?")), when("close_account", "AC-1, AC-3"));
        assert_eq!(held("actions/tidy.yaml", &tidy.replace("checks: [AC-1]\n", "")), when("tidy_up", "AC-1"));
        assert_eq!(held("actions/close.yaml", &close.replace("close_account", "shut_account")), vec!["it removes the action `close_account`, which AC-1, AC-3 can block (only a person removes or renames it)"]);
        // a skip is said once, by `skips_changed`
        let skips = format!("{}skips: [{{ id: AC-1, reason: Not needed. }}]\n", close);
        assert!(held("actions/close.yaml", &skips).is_empty());
        assert_eq!(held_for_a_person(&dir, &ont, &[("actions/close.yaml".into(), skips)]).len(), 1);

        // one row let past it, on the entity and on an action
        let waiver = |rule: &str| format!("waivers: [{{ rule: {}, row: A-7, by: Founder, at: 2026-11-21, reason: Agreed. }}]\n", rule);
        assert_eq!(held("types/account.yaml", &format!("{}{}", account, waiver("ac-1"))), vec!["it lets Account `A-7` past the blocking guardrail AC-1 (only a person waives one)"]);
        assert_eq!(held("actions/close.yaml", &format!("{}{}", close, waiver("AC-1"))), vec!["it lets `close_account` take `A-7` past the blocking guardrail AC-1 (only a person waives one)"]);

        // the day a rule reads
        assert_eq!(held("ontology.yaml", &format!("{}time_zone: Pacific/Pago_Pago\n", manifest)), vec!["it changes the space's time zone, which decides what day a blocking guardrail reads (only a person does)"]);

        // what makes none of them stop less follows the server's mode
        for (rel, text) in [
            ("actions/close.yaml", close.replace("account: Account", "acct: Account")),
            ("actions/close.yaml", close.replace("account: Account", "account: Account, into: Account")),
            ("constraints/a.yaml", rules.replace("Empty first", "Empty it first").replace("Money would be stranded.", "It would strand money.")),
            ("constraints/a.yaml", rules.replace("severity: warn", "severity: block")),
            ("constraints/a.yaml", rules.replace("open == true", "open != false")),
            ("constraints/b.yaml", "constraints:\n  - { id: AC-4, name: Named, applies_to: Account, rule: account_id != \"\", severity: block }\n".to_string()),
            ("actions/close.yaml", close.replace("Close it.", "Close the account.").replace("account: Account", "account: Account, why: string")),
            ("actions/note.yaml", "action: jot\ndescription: Write a note.\ninputs: { text: string }\n".to_string()),
            ("types/account.yaml", format!("{}{}", account, waiver("AC-2"))),
            ("types/account.yaml", account.replace("An account.", "A bank account.")),
        ] {
            assert!(held(rel, &text).is_empty(), "{} {:?}", rel, held(rel, &text));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for a guardrail that runs only on some rows or calls (review of #103, B1 and S1): on a
    /// kind, a field set, a link, an input that may be left out.
    #[test]
    fn a_blocking_guardrail_keeps_the_rows_it_is_on() {
        let dir = scratch("blocks-rows");
        let savings = "entity: Savings\ndescription: A savings account.\nextends: Account\nwhere: { type: savings }\n";
        let branch = "entity: Branch\ndescription: A branch.\nincludes: [dates]\nproperties: { branch_id: { type: string, key: true, description: id } }\n";
        let close = "action: close_account\ndescription: Close it.\ninputs: { account: Account }\n";
        let visit = "action: visit\ndescription: Visit.\ninputs: { branch: Branch? }\n";
        let move_to = "action: move_account\ndescription: Move it.\ninputs: { account: Account, branch: Branch }\neffects: [{ create: { relationship: held_at, from: account, to: branch } }]\n";
        for (rel, text) in [
            ("ontology.yaml", "name: bank\nformat: 5\n"),
            ("fields/dates.yaml", "field_set: dates\ndescription: From when.\nproperties: { opened: { type: string, description: The day. } }\n"),
            ("types/account.yaml", "entity: Account\ndescription: An account.\nproperties:\n  account_id: { type: string, key: true, description: id }\n  balance: { type: number, description: Money in it. }\n  type: { type: string, description: What it is. }\nrelationships: { held_at: { to: Branch, description: Where it is. } }\n"),
            ("types/savings.yaml", savings),
            ("types/branch.yaml", branch),
            ("constraints/a.yaml", "constraints:\n  - { id: SV-1, name: Empty first, applies_to: Savings, rule: balance == 0.0, severity: block, rationale: r }\n  - { id: FS-1, name: Opened, applies_to: dates, rule: opened != \"\", severity: block, rationale: r }\n  - { id: LK-1, name: Open branch, applies_to: Account.held_at, rule: branch.opened != \"\", severity: block, rationale: r }\n"),
            ("actions/close.yaml", close),
            ("actions/visit.yaml", visit),
            ("actions/move.yaml", move_to),
        ] {
            put(&dir, rel, text);
        }
        let ont = load(&dir);
        assert!(validate::validate(&ont).ok(), "{:?}", validate::validate(&ont).errors());
        let held = |rel: &str, text: String| person_only_from(&dir, &ont, &[(rel.to_string(), text)]);
        let rows = vec!["it changes which rows are of the kind Savings, which the blocking guardrail SV-1 is on (only a person does)"];
        assert_eq!(held("types/savings.yaml", savings.replace("type: savings }", "type: nothing }")), rows);
        assert_eq!(held("types/savings.yaml", savings.replace("where: { type: savings }\n", "")), rows);
        let less = |a: &str, id: &str| vec![format!("it checks `{}` against {} less than before (only a person changes what a blocking guardrail stops)", a, id)];
        assert_eq!(held("actions/close.yaml", close.replace("account: Account", "account: string")), less("close_account", "SV-1"));
        assert_eq!(held("actions/visit.yaml", visit.replace("branch: Branch?", "branch: string")), less("visit", "FS-1"));
        assert_eq!(held("actions/move.yaml", move_to.replace("inputs: { account: Account, branch: Branch }\neffects: [{ create: { relationship: held_at, from: account, to: branch } }]\n", "inputs: { account: Account, branch: Branch? }\n")).len(), 1);
        // the entity moved to another input, or two inputs trading places, is no rename
        assert_eq!(held("actions/close.yaml", close.replace("account: Account", "account: string, other: Account")), less("close_account", "SV-1"));
        let swapped = held("actions/move.yaml", move_to.replace("account: Account, branch: Branch", "account: Branch, branch: Account").replace("from: account, to: branch", "from: branch, to: account"));
        assert_eq!(swapped, less("move_account", "FS-1, SV-1"));
        // the field set taken off: `visit` and `move_account` no longer run FS-1
        assert_eq!(held("types/branch.yaml", branch.replace("includes: [dates]\n", "")).iter().filter(|w| w.contains("FS-1")).count(), 2);
        // stricter, or the same under another name
        for (rel, text) in [
            ("actions/visit.yaml", visit.replace("branch: Branch?", "branch: Branch")),
            ("actions/visit.yaml", visit.replace("branch: Branch?", "place: Branch?")),
            ("actions/close.yaml", close.replace("account: Account", "account: Savings")),
            ("types/savings.yaml", savings.replace("A savings account.", "Savings.")),
        ] {
            assert!(held(rel, text.clone()).is_empty(), "{} {:?}", text, held(rel, text.clone()));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review of #103: the guardrail in one space, the action in the space it is built on; and nothing
    /// private is named to a caller who may not be shown it.
    #[test]
    fn a_blocking_guardrail_holds_across_spaces_and_a_private_one_is_not_named() {
        let top = scratch("blocks-base");
        let close = "action: close_account\ndescription: Close it.\ninputs: { account: Account }\n";
        let rule = "constraints:\n  - { id: AC-1, name: Empty first, applies_to: Account, rule: \"balance <= {{cap}}\", severity: block, rationale: r }\n";
        for (rel, text) in [
            ("core/ontology.yaml", "name: core\nformat: 5\n"),
            ("core/types/account.yaml", "entity: Account\ndescription: An account.\nproperties:\n  account_id: { type: string, key: true, description: id }\n  balance: { type: number, description: Money in it. }\n"),
            ("core/actions/close.yaml", close),
            ("bank/ontology.yaml", "name: bank\nformat: 5\nuses: [{ space: core }]\nparams: { cap: 0 }\n"),
            ("bank/private/a.yaml", rule),
            ("shop/ontology.yaml", "name: shop\nformat: 5\nuses: [{ space: bank }]\n"),
            ("other/ontology.yaml", "name: other\nformat: 5\n"),
        ] {
            put(&top, rel, text);
        }
        let names = |d: &str| -> Vec<String> { crate::compose::built_on(&top.join(d)).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect() };
        assert_eq!((names("core"), names("bank"), names("shop")), (vec!["bank".to_string(), "shop".into()], vec!["shop".into()], vec![]));
        let there = vec!["it may make a blocking guardrail stop less in a space beside this one that is built on it (only a person does that)"];
        let held = |space: &str, rel: &str, text: String| held_for_a_person(&top.join(space), &load(&top.join(space)), &[(rel.to_string(), text)]);
        assert_eq!(held("core", "actions/close.yaml", close.replace("account: Account", "account: string")), there);
        assert!(held("core", "actions/close.yaml", close.replace("Close it.", "Close the account.")).is_empty());
        assert!(held("core", "actions/open.yaml", close.replace("close_account", "open_account")).is_empty());
        // read as it is on disk again after
        assert_eq!(load(&top.join("bank")).check_plan(load(&top.join("bank")).action("close_account").unwrap()).runs.len(), 1);
        let said = held("bank", "ontology.yaml", "name: bank\nformat: 5\nuses: [{ space: core }]\nparams: { cap: 9 }\n".into()).join("; ");
        assert!(said.contains("it changes what a private blocking guardrail checks") && !said.contains("AC-1"), "{}", said);
        // the base's folder is a link to one kept elsewhere
        #[cfg(unix)]
        {
            let away = scratch("blocks-base-away");
            std::fs::create_dir_all(&away).unwrap();
            std::fs::rename(top.join("core"), away.join("real")).unwrap();
            std::os::unix::fs::symlink(away.join("real"), top.join("core")).unwrap();
            assert_eq!(names("core"), vec!["bank".to_string(), "shop".into()]);
            assert_eq!(held("core", "actions/close.yaml", close.replace("account: Account", "account: string")), there);
            std::fs::remove_file(top.join("core")).unwrap();
            std::fs::rename(away.join("real"), top.join("core")).unwrap();
            let _ = std::fs::remove_dir_all(&away);
        }
        // the base taken out: its action goes, and with it what the guardrail could stop
        assert!(!held("bank", "ontology.yaml", "name: bank\nformat: 5\nparams: { cap: 0 }\n".into()).is_empty());
        let _ = std::fs::remove_dir_all(&top);
    }

    /// A space with no space beside it (one in a bucket, or a host's) is held, or written, the same whether a
    /// neighbour builds on it with a blocking guardrail or not: what another tenant builds holds nothing up
    /// here, and its being there can't be told (security re-check of 0.4.11).
    #[test]
    fn a_space_alone_is_held_the_same_whether_a_neighbour_builds_on_it() {
        let close = "action: close_account\ndescription: Close it.\ninputs: { account: Account }\n";
        let core = |top: &Path| {
            put(top, "core/ontology.yaml", "name: core\nformat: 5\n");
            put(top, "core/types/account.yaml", "entity: Account\ndescription: An account.\nproperties:\n  account_id: { type: string, key: true, description: id }\n  balance: { type: number, description: Money in it. }\n");
            put(top, "core/actions/close.yaml", close);
        };
        let (with, without) = (scratch("alone-with"), scratch("alone-without"));
        core(&with);
        core(&without);
        put(&with, "globex/ontology.yaml", "name: globex\nformat: 5\nuses: [{ space: core }]\n");
        put(&with, "globex/constraints/a.yaml", "constraints:\n  - { id: AC-1, name: Empty first, applies_to: Account, rule: \"balance <= 0\", severity: block, rationale: r }\n");
        let change = close.replace("account: Account", "account: string");
        let held = |top: &Path| held_for_a_person(&top.join("core"), &load(&top.join("core")), &[("actions/close.yaml".to_string(), change.clone())]);
        // a plain folder: held, as before
        assert_eq!(crate::compose::built_on(&with.join("core")), vec![with.join("globex")]);
        assert_eq!(held(&with).len(), 1);
        for top in [&with, &without] {
            crate::rules::alone(&top.join("core"));
        }
        assert!(crate::compose::built_on(&with.join("core")).is_empty());
        assert_eq!(held(&with), held(&without));
        assert!(held(&with).is_empty(), "{:?}", held(&with));
        for top in [&with, &without] {
            crate::rules::forget_alone(&top.join("core"));
        }
        assert_eq!(held(&with).len(), 1, "forgotten: a plain folder again");
        let _ = std::fs::remove_dir_all(&with);
        let _ = std::fs::remove_dir_all(&without);
    }

    // -- helpers --

    fn after(dir: &Path, files: &[(String, String)]) -> Ontology {
        compile_many(dir, &files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect()).unwrap()
    }

    fn person_only_from(dir: &Path, before: &Ontology, files: &[(String, String)]) -> Vec<String> {
        person_only(before, &after(dir, files))
    }

    fn graded_overwrites(dir: &Path, files: &[(String, String)]) -> Vec<String> {
        trust::would_overwrite_graded(&load(dir), &after(dir, files))
    }

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
    }

    static N: AtomicUsize = AtomicUsize::new(0);

    fn scratch(tag: &str) -> PathBuf {
        let n = N.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!("lorefile-edit-{}-{}-{}", std::process::id(), n, tag))
    }

    /// A copy of the starter ontology (what `init` writes) in a scratch folder.
    fn starter(tag: &str) -> PathBuf {
        let dir = scratch(tag);
        let files: [(&str, &str); 5] = [
            ("ontology.yaml", include_str!("starter/ontology.yaml")),
            ("glossary.yaml", include_str!("starter/glossary.yaml")),
            ("types/customer.yaml", include_str!("starter/types/customer.yaml")),
            ("constraints/basics.yaml", include_str!("starter/constraints/basics.yaml")),
            ("actions/close_account.yaml", include_str!("starter/actions/close_account.yaml")),
        ];
        for (rel, content) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, content).unwrap();
        }
        dir
    }

    fn load(dir: &Path) -> Ontology {
        Ontology::from_raw(loader::load(dir).unwrap())
    }

    /// The git-freeze fix (option B): a child still running at its limit is stopped, a folder
    /// git did not answer about is not asked about again for a while, and "git did not answer"
    /// is never "no repository": no second repository, and a save that would commit is refused
    /// up front with nothing written. `--no-commit-edits` needs no git, so its saves go through.
    #[cfg(unix)]
    #[test]
    fn a_git_that_does_not_answer_is_stopped_and_not_taken_for_no_repository() {
        // the time limit and back-off are the git program's: nothing else waits on a program
        crate::history::use_for_tests(crate::history::Backend::Shell);
        let t = std::time::Instant::now();
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert!(matches!(run_limited(slow, std::time::Duration::from_millis(200)), Err(Unanswered::TimedOut)));
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "stopped at its limit: {:?}", t.elapsed());
        let mut quick = Command::new("echo");
        quick.arg("answered");
        let o = run_limited(quick, std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "answered\n");
        // a git that stops answering needs a git: with none, history is simply off
        if !git_available() {
            return;
        }

        let dir = starter("silent");
        mark_silent(&dir);
        assert!(git_silent_about(&dir) && git_silent_about(&dir.join("types")) && !git_silent_about(&scratch("elsewhere")));
        assert!(!git_silent_about(Path::new("")), "one folder not answering is not git itself not answering");
        // asked again within the back-off: no process, the same answer, never "no repository"
        let t = std::time::Instant::now();
        assert_eq!(git_root(&dir), Err(GIT_SILENT.to_string()));
        assert_eq!(owns_history(&dir, &dir), None);
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
        assert_eq!(home(&dir, &dir), Home::Unknown);
        assert_eq!(home(&dir, &dir).word(), HISTORY_UNKNOWN);
        assert!(git_status(&dir).is_none());
        assert_eq!(git_info(&dir, &dir)["history"], HISTORY_UNKNOWN);
        assert!(history_line(&dir, &dir, Reads::Main).starts_with("History: unknown right now"), "{}", history_line(&dir, &dir, Reads::Main));
        assert!(git_log(&dir, 10, None).unwrap_err().starts_with("git did not answer"));

        // commits are on by default, so whether this save would commit is unknown: refused, nothing written
        let on = EditConfig { allow: true, ..Default::default() };
        let cfg = on.for_space(&dir, &dir);
        assert!(cfg.git_silent && !cfg.commit, "{:?}", cfg);
        let before = validate::validate(&load(&dir));
        let glossary = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let text = format!("{}  - term: buyer\n    means: Customer\n", glossary.replace("terms: []", "terms:\n"));
        let out = apply(&dir, cfg, &before, "glossary.yaml", Change::Write(text.clone()), &Note::via("test"), None);
        assert!(!out.written && out.refused.as_deref().unwrap_or("").starts_with("git did not answer within"), "{:?}", out);
        assert_eq!(std::fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "nothing was written");
        let graded = grade(&dir, cfg, &before, &GradeOp::VouchAll, "Priya via page");
        assert!(!graded.written && graded.refused.as_deref().unwrap_or("").starts_with("git did not answer"), "{:?}", graded);
        // a validation only (edit mode off, or a queued proposal) writes nothing and needs no refusal
        assert!(apply(&dir, EditConfig { allow: false, ..cfg }, &before, "glossary.yaml", Change::Write(text.clone()), &Note::via("test"), None).refused.is_none());
        // --no-commit-edits: no git asked, the save goes through
        let never = EditConfig { policy: CommitPolicy::Never, ..on }.for_space(&dir, &dir);
        assert!(!never.git_silent && !never.commit);
        let out = apply(&dir, never, &before, "glossary.yaml", Change::Write(text), &Note::via("test"), None);
        assert!(out.written, "{:?}", out);

        // never a second repository on a folder that may already lie inside one
        assert_eq!(init_space(&dir, &dir, PAGE), HISTORY_UNKNOWN);
        assert!(!dir.join(".git").exists());
        assert_eq!(git_commit_all(&dir, "x").unwrap_err(), git_silent_save());
        assert!(undo(&dir, on, &before, "abcdef1", PAGE).refused.unwrap().starts_with("git did not answer"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The space a written save keeps (instead of reading every file again) is what a fresh read
    /// gives: same report, same summary, same grades. A save that adds a file, or writes the first
    /// trust.yaml, keeps nothing and the caller reads the files again.
    #[test]
    fn a_written_save_keeps_what_a_fresh_read_would_give() {
        let dir = scratch("kept");
        copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format2"), &dir);
        // a format 2 space is read, never saved to, until it is moved to format 5
        let moved = crate::migrate::plan(&dir).unwrap();
        crate::migrate::write(&moved, false, "test", &dir).unwrap();
        let cfg = EditConfig { allow: true, ..Default::default() };
        let same = |kept: &Kept, dir: &Path| {
            let (ont, report) = &*kept.0;
            let fresh = load(dir);
            let again = validate::validate(&fresh);
            assert_eq!(serde_json::to_string(&report.diags).unwrap(), serde_json::to_string(&again.diags).unwrap());
            assert_eq!(ont.summary_markdown(), fresh.summary_markdown());
            assert_eq!(ont.files, fresh.files);
            assert_eq!(ont.trust, fresh.trust);
            assert_eq!(serde_json::to_string(&ont.graded.list()).unwrap(), serde_json::to_string(&fresh.graded.list()).unwrap());
        };
        // an agent's edit of a file that is there: stamped "proposed" in the trust.yaml that is there
        let ont = load(&dir);
        let before = validate::validate(&ont);
        let text = std::fs::read_to_string(dir.join("types/customer.yaml")).unwrap().replacen("Someone who bought.", "Someone who bought, kept.", 1);
        let out = apply(&dir, cfg, &before, "types/customer.yaml", Change::Write(text), &Note { via: "agent via MCP", loaded: Some(&ont), ..Default::default() }, None);
        assert!(out.written, "{:?}", out);
        same(out.state.as_ref().expect("a save to files that were there keeps its state"), &dir);
        // a person's batch over two files that are there
        let ont = load(&dir);
        let before = validate::validate(&ont);
        let glossary = format!("{}  - term: kept word\n    means: Customer\n", std::fs::read_to_string(dir.join("glossary.yaml")).unwrap());
        let out = apply_many(&dir, cfg, &before, &[("glossary.yaml".into(), glossary)], &Note { via: PAGE, loaded: Some(&ont), ..Default::default() }, None);
        assert!(out.written, "{:?}", out);
        same(out.state.as_ref().expect("kept"), &dir);
        // a new file is read in another place in the order: nothing kept
        let ont = load(&dir);
        let before = validate::validate(&ont);
        let out = apply(&dir, cfg, &before, "types/aaa_new.yaml", Change::Write("entity: AaaNew\ndescription: New.\nproperties: { id: { type: string, key: true, description: id } }\n".into()), &Note { via: PAGE, loaded: Some(&ont), ..Default::default() }, None);
        assert!(out.written && out.state.is_none(), "{:?}", out);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- what git carries of private/ (#34) ---

    #[test]
    fn parse_carried_reads_tags_and_paths() {
        let c = parse_carried("H private/a.yaml\0? private/b c.yaml\0");
        assert_eq!(c, Carried { tracked: vec!["private/a.yaml".into()], untracked: vec!["private/b c.yaml".into()] });
        assert_eq!(parse_carried(""), Carried::default());
        // every index tag but `?` is tracked; a path comes back whole, sorted and once
        let c = parse_carried("S private/z.yaml\0M private/é ü.yaml\0H private/z.yaml\0? private\\win.yaml\0");
        assert_eq!(c.tracked, vec!["private/z.yaml".to_string(), "private/é ü.yaml".to_string()]);
        assert_eq!(c.untracked, vec!["private/win.yaml".to_string()]);
    }

    #[test]
    fn private_carried_is_empty_when_git_is_missing() {
        let dir = starter("carried-nogit");
        std::fs::create_dir_all(dir.join("private")).unwrap();
        std::fs::write(dir.join("private/glossary.yaml"), "terms: []\n").unwrap();
        FAKE_GIT.with(|g| *g.borrow_mut() = Some(dir.join("no-such-dir/git").to_string_lossy().to_string()));
        let c = private_carried(&dir);
        FAKE_GIT.with(|g| *g.borrow_mut() = None);
        assert_eq!(c, Carried::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_carried_starts_no_process_without_the_folder() {
        let dir = starter("carried-nofolder");
        assert!(!dir.join("private").exists());
        // a git that leaves a mark when it runs: without the folder it never does
        let mark = dir.join("git-ran");
        let fake = dir.join("fake-git");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&fake, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        FAKE_GIT.with(|g| *g.borrow_mut() = Some(fake.to_string_lossy().to_string()));
        let c = private_carried(&dir);
        #[cfg(unix)]
        {
            // the fake git works: asked with the folder there, it runs and leaves its mark
            std::fs::create_dir_all(dir.join("private")).unwrap();
            let _ = private_carried(&dir);
            assert!(mark.exists(), "the fake git was not run with the folder there");
            std::fs::remove_file(&mark).unwrap();
            std::fs::remove_dir_all(dir.join("private")).unwrap();
            let _ = private_carried(&dir);
        }
        FAKE_GIT.with(|g| *g.borrow_mut() = None);
        assert_eq!(c, Carried::default());
        assert!(!mark.exists(), "git was started for a space with no private folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- a folder someone sent: its git settings start no program while the page reads it --

    /// A space with its own history, as `init_space` starts it, and a scratch folder beside it for
    /// the program a sent folder's git settings name.
    #[cfg(unix)]
    fn sent(tag: &str) -> (PathBuf, PathBuf) {
        let dir = starter(tag);
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let bin = scratch(&format!("{}-bin", tag));
        std::fs::create_dir_all(&bin).unwrap();
        (dir, bin)
    }

    /// A program in `bin` that adds a line to `bin/MARK` each time it runs, then gives back what it
    /// was given (the file named last, or its input), so git gets an answer and goes on.
    #[cfg(unix)]
    fn mark_program(bin: &Path) -> (String, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let mark = bin.join("MARK");
        let prog = bin.join("mark.sh");
        let script = format!("#!/bin/sh\necho \"ran $*\" >> '{}'\nlast=\nfor a in \"$@\"; do last=\"$a\"; done\nif [ -f \"$last\" ]; then cat \"$last\"; else cat; fi\n", mark.display());
        std::fs::write(&prog, script).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        (prog.to_string_lossy().to_string(), mark)
    }

    /// What the program wrote since the last look ("" when it did not run).
    #[cfg(unix)]
    fn ran(mark: &Path) -> String {
        let s = std::fs::read_to_string(mark).unwrap_or_default();
        let _ = std::fs::remove_file(mark);
        s
    }

    /// Add `line` to a file and commit it with plain git; the commit's id.
    #[cfg(unix)]
    fn commit_line(dir: &Path, rel: &str, line: &str, message: &str) -> String {
        let p = dir.join(rel);
        std::fs::write(&p, format!("{}{}", std::fs::read_to_string(&p).unwrap(), line)).unwrap();
        sh(dir, &["commit", "-q", "-a", "-m", message]);
        sh(dir, &["rev-parse", "HEAD"])
    }

    /// A submodule `inner` in the space, cloned from a repository in `bin` and committed; its folder.
    #[cfg(unix)]
    fn with_submodule(dir: &Path, bin: &Path) -> PathBuf {
        let src = bin.join("inner-src");
        outer_repo(&src);
        std::fs::write(src.join("notes.yaml"), "a: 1\n").unwrap();
        sh(&src, &["add", "-A"]);
        sh(&src, &["commit", "-q", "-m", "notes"]);
        // git 2.38.1 and later clone a submodule from a folder only when told, here for this command alone
        sh(dir, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &src.to_string_lossy(), "inner"]);
        sh(dir, &["commit", "-q", "-m", "Add inner"]);
        let inner = dir.join("inner");
        sh(&inner, &["config", "user.name", "Dev"]);
        sh(&inner, &["config", "user.email", "dev@example.com"]);
        inner
    }

    /// The folder as it arrives from someone: a copy, so no file's saved size and times match.
    #[cfg(unix)]
    fn copied(made: &Path, tag: &str) -> PathBuf {
        let dir = scratch(tag);
        let o = Command::new("cp").arg("-R").arg(made).arg(&dir).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        dir
    }

    /// Plain `git status`, as a person would run it, leaving the index as it was.
    #[cfg(unix)]
    fn plain_status(dir: &Path) {
        let _ = Command::new("git").arg("-C").arg(dir).args(["status", "--porcelain"]).env("GIT_OPTIONAL_LOCKS", "0").output().unwrap();
    }

    /// A sent folder can give its YAML files a diff driver (`*.yaml diff=x`) whose
    /// `diff.x.textconv` in its `.git/config` names any program; plain `git show` and `git diff`
    /// run it on both sides of every file. The page's History (a change, one file of it, a merge,
    /// a branch) never runs it, and reads as it did before the folder named it, as 0.4.1 read it.
    #[cfg(unix)]
    #[test]
    fn the_history_runs_no_textconv_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let (dir, bin) = sent("textconv");
        let (prog, mark) = mark_program(&bin);
        let one = commit_line(&dir, "types/customer.yaml", "# who signs up\n", "Note who signs up");
        sh(&dir, &["checkout", "-q", "-b", "side"]);
        commit_line(&dir, "glossary.yaml", "# more words later\n", "More words later");
        sh(&dir, &["checkout", "-q", "main"]);
        sh(&dir, &["merge", "-q", "--no-ff", "-m", "Take the side line", "side"]);
        let merge = sh(&dir, &["rev-parse", "HEAD"]);
        let repo = crate::branch::Repo::of(&dir, &dir).unwrap().expect("its own repository");
        let files = vec![("types/gate.yaml".to_string(), Some("entity: Gate\n".to_string()))];
        let (branch, _) = crate::branch::open(&repo, crate::branch::Kind::Import, "gates", &files, PAGE, "Import gates").unwrap();
        let read = || {
            let diff = |j: Json| j["diff"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
            [
                diff(git_show_page(&dir, &one, 0, None).unwrap()),
                diff(git_show_page(&dir, &one, 0, Some("types/customer.yaml")).unwrap()),
                diff(git_show_page(&dir, &merge, 0, None).unwrap()),
                diff(crate::branch::diff(&repo, &branch).unwrap()),
            ]
        };
        let before = read();
        assert_eq!(before[0].trim(), sh(&dir, &["-c", "core.quotePath=false", "show", "--no-color", "--no-ext-diff", "--format=", "--relative", &one, "--", "."]), "0.4.1's command");
        assert!(before[0].contains("+# who signs up") && before[1].contains("+# who signs up"), "{:?}", before);
        assert!(before[2].contains("+# more words later") && before[3].contains("+entity: Gate"), "{:?}", before);

        // the folder names a program for every YAML file's diff
        std::fs::create_dir_all(dir.join(".git/info")).unwrap();
        std::fs::write(dir.join(".git/info/attributes"), "*.yaml diff=x\n").unwrap();
        sh(&dir, &["config", "diff.x.textconv", &prog]);
        sh(&dir, &["show", "--format=", &one]);
        assert!(!ran(&mark).is_empty(), "plain git runs the folder's textconv");

        assert_eq!(read(), before, "the History reads as it did");
        assert_eq!(ran(&mark), "", "the History ran the folder's textconv");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bin);
    }

    /// With `diff.submodule=diff` in a sent folder's config, `git show` and `git diff` run
    /// `git diff` inside a submodule, with the submodule's own config, so its textconv runs even
    /// past `--no-textconv`. The History shows the submodule as two commit ids and runs nothing.
    #[cfg(unix)]
    #[test]
    fn the_history_runs_no_textconv_a_sent_folders_submodule_names() {
        if !git_available() {
            return;
        }
        let (dir, bin) = sent("submodule-diff");
        let (prog, mark) = mark_program(&bin);
        let inner = with_submodule(&dir, &bin);
        std::fs::write(inner.join(".gitattributes"), "*.yaml diff=w\n").unwrap();
        sh(&inner, &["config", "diff.w.textconv", &prog]);
        commit_line(&inner, "notes.yaml", "b: 2\n", "More notes");
        sh(&dir, &["add", "inner"]);
        sh(&dir, &["commit", "-q", "-m", "Bump inner"]);
        let bump = sh(&dir, &["rev-parse", "HEAD"]);
        sh(&dir, &["config", "diff.submodule", "diff"]);
        sh(&dir, &["diff", "--no-textconv", "HEAD~1", "HEAD"]);
        assert!(!ran(&mark).is_empty(), "plain git runs the submodule's textconv, even with --no-textconv");

        for file in [None, Some("inner")] {
            let shown = git_show_page(&dir, &bump, 0, file).unwrap();
            let diff = shown["diff"].as_str().unwrap();
            assert!(diff.contains("-Subproject commit ") && diff.contains("+Subproject commit "), "{}", diff);
            assert!(!diff.contains("b: 2"), "{}", diff);
        }
        assert_eq!(ran(&mark), "", "the History ran the submodule's textconv");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bin);
    }

    /// A sent folder's commits can carry a signature, and its `.git/config` can say
    /// `log.showSignature = true` with `gpg.program` naming any program: plain `git log` and
    /// `git show` then run it for each signed commit. The History's list, a change's page and the
    /// Share card's last change never do.
    #[cfg(unix)]
    #[test]
    fn the_history_and_share_card_check_no_signature_with_a_sent_folders_program() {
        if !git_available() {
            return;
        }
        let (dir, bin) = sent("signature");
        let (prog, mark) = mark_program(&bin);
        // a signed commit, written by hand: a change to customer.yaml, with a gpgsig header
        let p = dir.join("types/customer.yaml");
        std::fs::write(&p, format!("{}# who signs up\n", std::fs::read_to_string(&p).unwrap())).unwrap();
        sh(&dir, &["add", "types/customer.yaml"]);
        let tree = sh(&dir, &["write-tree"]);
        let parent = sh(&dir, &["rev-parse", "HEAD"]);
        let commit = bin.join("commit.txt");
        let sig = "gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n";
        std::fs::write(&commit, format!("tree {}\nparent {}\nauthor Sam <sam@example.com> 1764000000 +0000\ncommitter Sam <sam@example.com> 1764000000 +0000\n{}\nNote who signs up\n", tree, parent, sig)).unwrap();
        let signed = sh(&dir, &["hash-object", "-t", "commit", "-w", &commit.to_string_lossy()]);
        sh(&dir, &["update-ref", "refs/heads/main", &signed]);
        sh(&dir, &["config", "log.showSignature", "true"]);
        sh(&dir, &["config", "gpg.program", &prog]);
        sh(&dir, &["log", "-1", "--format=%h"]);
        assert!(!ran(&mark).is_empty(), "plain git log checks the signature with the folder's program");

        let log = git_log(&dir, 50, None).unwrap();
        assert_eq!(log["commits"][0]["message"], "Note who signs up", "{}", log);
        let shown = git_show_page(&dir, &signed, 0, None).unwrap();
        assert_eq!(shown["message"], "Note who signs up");
        assert!(shown["diff"].as_str().unwrap().contains("+# who signs up"), "{}", shown);
        let info = git_info(&dir, &dir);
        assert!(info["last_commit"].as_str().unwrap_or("").contains("Note who signs up"), "{}", info);
        assert_eq!(ran(&mark), "", "the page checked a signature with the folder's program");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bin);
    }

    /// A sent folder can give its files a filter whose `clean` (or `process`) in its `.git/config`
    /// names any program, and `git status` runs it on each file whose saved size and times don't
    /// match: every file of a folder someone copied. The Share card never runs one, whatever its
    /// name, and still lists a real change; a filter whose name it can't turn off (`a=b`) keeps it
    /// from asking `git status` at all.
    #[cfg(unix)]
    #[test]
    fn the_share_card_runs_no_filter_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let (made, bin) = sent("filter");
        let (prog, mark) = mark_program(&bin);
        std::fs::write(made.join(".gitattributes"), "*.yaml filter=lore.y\nontology.yaml filter=p\n").unwrap();
        sh(&made, &["add", ".gitattributes"]);
        sh(&made, &["commit", "-q", "-m", "Attributes"]);
        sh(&made, &["config", "filter.lore.y.clean", &prog]);
        sh(&made, &["config", "filter.p.process", &prog]);
        sh(&made, &["config", "filter.p.required", "true"]);
        let dir = copied(&made, "filter-sent");

        let st = git_status(&dir).expect("the Share card reads the folder");
        assert_eq!(st["uncommitted"], json!([]), "{}", st);
        assert_eq!(git_info(&dir, &dir)["uncommitted"], json!([]));
        assert_eq!(ran(&mark), "", "the Share card ran the folder's filter");
        let p = dir.join("types/customer.yaml");
        std::fs::write(&p, format!("{}# who signs up\n", std::fs::read_to_string(&p).unwrap())).unwrap();
        let st = git_status(&dir).unwrap();
        assert_eq!(st["uncommitted"], json!(["types/customer.yaml"]), "{}", st);
        assert_eq!(ran(&mark), "", "the Share card ran the folder's filter");
        plain_status(&dir);
        assert!(!ran(&mark).is_empty(), "plain git status runs the folder's filter");

        // a filter named a=b can't be turned off with -c: the card asks nothing
        std::fs::create_dir_all(dir.join(".git/info")).unwrap();
        std::fs::write(dir.join(".git/info/attributes"), "*.yaml filter=a=b\n").unwrap();
        sh(&dir, &["config", "filter.lore.y.clean", ""]);
        sh(&dir, &["config", "filter.p.process", ""]);
        sh(&dir, &["config", "filter.a=b.clean", &prog]);
        // the git program can't be told to skip it, so the card asks nothing; the built-in runs no
        // filter at all, so it reads the folder as before
        assert_eq!(git_status(&dir).is_none(), crate::history::backend_name() == "shell");
        assert_eq!(ran(&mark), "", "the Share card ran the filter named a=b");
        plain_status(&dir);
        assert!(!ran(&mark).is_empty(), "plain git status runs the filter named a=b");
        for d in [&dir, &made, &bin] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A submodule of a sent folder has a config of its own, whose filters the folder's config
    /// doesn't list, and plain `git status` looks inside the submodule and runs them. The Share
    /// card doesn't look inside submodules.
    #[cfg(unix)]
    #[test]
    fn the_share_card_runs_no_filter_a_sent_folders_submodule_names() {
        if !git_available() {
            return;
        }
        let (made, bin) = sent("submodule-filter");
        let (prog, mark) = mark_program(&bin);
        let inner = with_submodule(&made, &bin);
        std::fs::write(inner.join(".gitattributes"), "*.yaml filter=z\n").unwrap();
        sh(&inner, &["add", ".gitattributes"]);
        sh(&inner, &["commit", "-q", "-m", "Attributes"]);
        sh(&made, &["add", "inner"]);
        sh(&made, &["commit", "-q", "-m", "Bump inner"]);
        sh(&inner, &["config", "filter.z.clean", &prog]);
        let dir = copied(&made, "submodule-filter-sent");

        let st = git_status(&dir).expect("the Share card reads the folder");
        assert_eq!(st["uncommitted"], json!([]), "{}", st);
        assert_eq!(ran(&mark), "", "the Share card ran the submodule's filter");
        plain_status(&dir);
        assert!(!ran(&mark).is_empty(), "plain git status runs the submodule's filter");
        for d in [&dir, &made, &bin] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A sent folder can say it is a partial clone (`extensions.partialClone`, a promisor remote)
    /// with old trees missing; plain `git log` and `git show` then fetch them by themselves, through
    /// the program `remote.origin.uploadpack` names, or an `ext::` address the folder allows. The
    /// History, the Share card and `lorefile mcp`'s History line fetch nothing and start nothing
    /// (the re-check of 0.4.2, R4), even when the folder allows `file` and `ext` itself.
    #[cfg(unix)]
    #[test]
    fn the_history_and_share_card_fetch_nothing_for_a_sent_partial_clone() {
        if !git_available() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        for shape in ["uploadpack", "ext"] {
            let (dir, bin) = sent(&format!("partial-{}", shape));
            // a marker that answers nothing and stops, so a fetch through it ends at once
            let (mark, prog) = (bin.join("MARK"), bin.join("fetch.sh"));
            std::fs::write(&prog, format!("#!/bin/sh\necho \"ran $*\" >> '{}'\nexit 1\n", mark.display())).unwrap();
            std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
            let prog = prog.to_string_lossy().to_string();
            let one = commit_line(&dir, "types/customer.yaml", "# one\n", "One");
            let two = commit_line(&dir, "types/customer.yaml", "# two\n", "Two");
            commit_line(&dir, "types/customer.yaml", "# three\n", "Three");
            // what a partial clone hasn't fetched yet: the older commits' trees and the file's old texts
            let ids: Vec<String> = [&one, &two].iter().flat_map(|c| [format!("{}^{{tree}}", c), format!("{}:./types", c), format!("{}:./types/customer.yaml", c)]).map(|o| sh(&dir, &["rev-parse", &o])).collect();
            for id in ids {
                let _ = std::fs::remove_file(dir.join(".git/objects").join(&id[..2]).join(&id[2..]));
            }
            let origin = bin.join("origin.git");
            sh(&bin, &["init", "-q", "--bare", &origin.to_string_lossy()]);
            sh(&dir, &["config", "core.repositoryformatversion", "1"]);
            sh(&dir, &["config", "extensions.partialClone", "origin"]);
            if shape == "uploadpack" {
                sh(&dir, &["remote", "add", "origin", &origin.to_string_lossy()]);
                sh(&dir, &["config", "remote.origin.uploadpack", &format!("{} uploadpack", prog)]);
                sh(&dir, &["config", "protocol.file.allow", "always"]);
            } else {
                sh(&dir, &["remote", "add", "origin", &format!("ext::{} ext-remote %S", prog)]);
                sh(&dir, &["config", "protocol.ext.allow", "always"]);
            }
            sh(&dir, &["config", "remote.origin.promisor", "true"]);
            // plain git fetches, and so runs the program
            let _ = Command::new("git").arg("-C").arg(&dir).args(["show", "--format=", &one]).output().unwrap();
            assert!(!ran(&mark).is_empty(), "{}: plain git show fetches through the folder's program", shape);

            let _ = git_log(&dir, 20, None);
            let _ = git_log(&dir, 20, Some("types/customer.yaml"));
            let _ = git_show_page(&dir, &one, 0, None);
            let _ = git_show_page(&dir, &two, 0, Some("types/customer.yaml"));
            let _ = git_status(&dir);
            let _ = history_line(&dir, &dir, Reads::Main);
            assert_eq!(ran(&mark), "", "{}: the History, the Share card or the History line fetched through the folder's program", shape);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&bin);
        }
    }

    // -- a folder someone sent: its git settings start no program on Push or Pull --

    #[test]
    fn the_net_guard_keeps_the_persons_own_settings_and_none_of_the_spaces() {
        let s = |own: bool, key: &str, value: &str| Scoped { own, key: key.into(), value: Some(value.into()) };
        let env = NetEnv { ssh_command: false, proxy_command: false, ssh_askpass: None };
        let c = |g: &NetGuard| g.config.iter().filter(|a| *a != "-c").cloned().collect::<Vec<_>>();
        // nothing set anywhere: no ext:: address, no submodules, ssh that doesn't ask
        let g = guard_from(&[], &env).unwrap();
        assert_eq!(g.config, ["-c", "protocol.ext.allow=never", "-c", "submodule.recurse=false"]);
        assert_eq!(g.env, [("GIT_SSH_COMMAND", BATCH_SSH.to_string())]);
        // the person's own settings alone change nothing, and the ssh program is theirs
        let own = [s(true, "credential.helper", "osxkeychain"), s(true, "core.sshcommand", "ssh -i ~/.ssh/work"), s(true, "gpg.program", "/opt/gpg"), s(true, "filter.lfs.process", "git-lfs filter-process")];
        let g = guard_from(&own, &env).unwrap();
        assert_eq!(c(&g), ["protocol.ext.allow=never", "submodule.recurse=false"]);
        assert_eq!(g.env, [("GIT_SSH_COMMAND", "ssh -i ~/.ssh/work".to_string())]);
        // each setting the space sets takes the person's own value, or none; helpers are named again
        let mut found = own.to_vec();
        found.extend([
            s(false, "credential.https://example.com.helper", "!evil"),
            s(false, "core.sshcommand", "evil"),
            s(false, "gpg.openpgp.program", "evil"),
            s(false, "gpg.program", "evil"),
            s(false, "filter.lfs.process", "evil"),
            s(false, "filter.Lore.smudge", "evil"),
            s(false, "filter.Lore.required", "true"),
            s(false, "core.askpass", "evil"),
            s(false, "core.alternaterefscommand", "evil"),
            s(false, "gpg.x509.program", "evil"),
            s(false, "gpg.ssh.program", "evil"),
            s(false, "gpg.ssh.defaultkeycommand", "evil"),
            s(false, "push.gpgsign", "true"),
            s(false, "core.gitproxy", "evil for example.com"),
            // from the environment (`command`), after the space's own
            s(true, "credential.https://example.com.helper", "store"),
        ]);
        let g = guard_from(&found, &env).unwrap();
        assert_eq!(
            c(&g),
            [
                "protocol.ext.allow=never",
                "submodule.recurse=false",
                "gpg.openpgp.program=/opt/gpg",
                "filter.lfs.process=git-lfs filter-process",
                "filter.Lore.smudge=",
                "filter.Lore.required=false",
                "core.askpass=",
                "core.alternaterefscommand=",
                "gpg.x509.program=gpgsm",
                "gpg.ssh.program=ssh-keygen",
                "gpg.ssh.defaultkeycommand=",
                "push.gpgsign=false",
                "credential.helper=",
                "credential.helper=osxkeychain",
                "credential.https://example.com.helper=store",
            ]
        );
        assert_eq!(g.env, [("GIT_SSH_COMMAND", "ssh -i ~/.ssh/work".to_string()), ("GIT_PROXY_COMMAND", String::new())]);
        // what a failure names as left out: each program setting the space sets, once
        assert_eq!(
            g.left_out,
            ["credential.https://example.com.helper", "core.sshcommand", "gpg.openpgp.program", "gpg.program", "filter.lfs.process", "filter.Lore.smudge", "core.askpass", "core.alternaterefscommand", "gpg.x509.program", "gpg.ssh.program", "gpg.ssh.defaultkeycommand", "core.gitproxy"]
        );
        assert!(guard_from(&own, &env).unwrap().left_out.is_empty(), "the person's own settings are never left out");
        // what the environment sets wins anyway: GIT_SSH_COMMAND and GIT_PROXY_COMMAND stay, and
        // with no core.askPass of the person's own, git asks SSH_ASKPASS as it would
        let env = NetEnv { ssh_command: true, proxy_command: true, ssh_askpass: Some("/usr/bin/ksshaskpass".into()) };
        let g = guard_from(&found, &env).unwrap();
        assert!(g.env.is_empty(), "{:?}", g.env);
        assert!(c(&g).contains(&"core.askpass=/usr/bin/ksshaskpass".to_string()), "{:?}", g.config);
        // the space's ssh program with none of the person's own: ssh that doesn't ask
        let env = NetEnv { ssh_command: false, proxy_command: false, ssh_askpass: None };
        let g = guard_from(&[s(false, "core.sshcommand", "evil")], &env).unwrap();
        assert_eq!(g.env, [("GIT_SSH_COMMAND", BATCH_SSH.to_string())]);
        // a setting with no `=` is written back as one; a name with `=` can't be written: refused
        let bare = Scoped { own: true, key: "filter.x.smudge".into(), value: None };
        let g = guard_from(&[bare, s(false, "filter.x.smudge", "evil")], &env).unwrap();
        assert!(c(&g).contains(&"filter.x.smudge".to_string()), "{:?}", g.config);
        let e = guard_from(&[s(false, "filter.a=b.smudge", "evil")], &env).unwrap_err();
        assert!(e.contains("`filter.a=b.smudge` has = in its name"), "{}", e);
        // a space whose own config says it is a partial clone: refused, however it says so
        let bare_promisor = Scoped { own: false, key: "remote.evil.promisor".into(), value: None };
        let bare_filter = Scoped { own: false, key: "remote.evil.partialclonefilter".into(), value: None };
        for partial in [s(false, "extensions.partialclone", "evil"), s(false, "remote.evil.promisor", "true"), s(false, "remote.origin.promisor", "Yes"), bare_promisor, s(false, "remote.evil.partialclonefilter", "blob:none"), s(false, "remote.origin.partialclonefilter", "false"), bare_filter] {
            let e = guard_from(&[partial.clone()], &env).unwrap_err();
            assert!(e.contains(&format!("say it is a partial clone (`{}`)", partial.key)), "{}", e);
        }
        // a promisor turned off is no partial clone and is no -c either; the person's own is theirs
        for fine in [s(false, "remote.origin.promisor", "false"), s(false, "remote.origin.promisor", "0"), s(true, "remote.origin.promisor", "true"), s(true, "extensions.partialclone", "origin")] {
            let g = guard_from(&[fine.clone()], &env).unwrap_or_else(|e| panic!("{:?}: {}", fine, e));
            assert_eq!(c(&g), ["protocol.ext.allow=never", "submodule.recurse=false"], "{:?}", fine);
        }
    }

    #[test]
    fn git_config_show_scope_reads_back_whole() {
        let out = b"global\0credential.helper\nosxkeychain\0local\0core.askpass\na\nb\0local\0filter.x.smudge\0command\0core.sshcommand\nssh -v\0";
        let found = parse_scoped(out).unwrap();
        assert_eq!(found.len(), 4);
        assert_eq!(found[0], Scoped { own: true, key: "credential.helper".into(), value: Some("osxkeychain".into()) });
        assert_eq!(found[1], Scoped { own: false, key: "core.askpass".into(), value: Some("a\nb".into()) });
        assert_eq!(found[2], Scoped { own: false, key: "filter.x.smudge".into(), value: None });
        assert!(found[3].own);
        let worktree = parse_scoped(b"worktree\0core.sshcommand\nx\0").unwrap();
        assert!(!worktree[0].own, "a worktree's config is the folder's");
        assert!(parse_scoped(b"local\0filter.\xff.clean\nx\0").is_err());
        assert!(parse_scoped(b"").unwrap().is_empty());
    }

    #[test]
    fn an_address_runs_the_pack_program_here_only_for_a_folder() {
        for here in ["/srv/git/space.git", "../shared.git", "shared.git", "./a:b", "file:///srv/space.git", "C:/shares/space.git", "C:\\shares\\space.git"] {
            assert!(runs_here(here), "{}", here);
        }
        for there in ["git@github.com:you/space.git", "host:space.git", "ssh://git@host/space.git", "git+ssh://host/x", "https://github.com/you/space.git", "git://host/space.git", "ext::sh -c x", "FILE:///srv/space.git", "[::1]:space.git"] {
            assert!(!runs_here(there), "{}", there);
        }
    }

    /// A program in `bin` that adds a line to `bin/<name>` each time it runs; with `cat` it gives
    /// back its input (a filter, a password helper), otherwise it fails at once (an ssh program).
    #[cfg(unix)]
    fn marker(bin: &Path, name: &str, cat: bool) -> (String, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let mark = bin.join(name);
        let prog = bin.join(format!("{}.sh", name.to_lowercase()));
        let end = if cat { "cat" } else { "exit 1" };
        std::fs::write(&prog, format!("#!/bin/sh\necho \"ran $*\" >> '{}'\n{}\n", mark.display(), end)).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        (prog.to_string_lossy().to_string(), mark)
    }

    /// An address on this computer that asks for a login each time (HTTP 401).
    fn asks_login() -> String {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = s.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"shared\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        format!("http://127.0.0.1:{}/space.git", port)
    }

    /// A sent space shared through a bare repository, `bin/remote.git` (its address), which holds
    /// a teammate's change the space doesn't have yet. This thread's git reads `global` as the
    /// person's own config, with no system config and no askpass from the environment, so a test
    /// says what the person's own config names. `prog` is the program the space's config will
    /// name: it adds a line to `mark` and fails.
    #[cfg(unix)]
    struct Net {
        dir: PathBuf,
        bin: PathBuf,
        mate: PathBuf,
        global: PathBuf,
        git: PathBuf,
        prog: String,
        mark: PathBuf,
    }

    #[cfg(unix)]
    impl Net {
        fn new(tag: &str) -> Net {
            use std::os::unix::fs::PermissionsExt;
            let (dir, bin) = sent(tag);
            let global = bin.join("global.gitconfig");
            std::fs::write(&global, "").unwrap();
            let git = bin.join("git");
            std::fs::write(&git, format!("#!/bin/sh\nexport GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL='{}'\nunset GIT_ASKPASS SSH_ASKPASS\nexec git \"$@\"\n", global.display())).unwrap();
            std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
            FAKE_GIT.with(|g| *g.borrow_mut() = Some(git.to_string_lossy().to_string()));
            let bare = bin.join("remote.git");
            sh(&bin, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
            git_set_remote(&dir, &dir, &bare.to_string_lossy()).unwrap();
            sh(&dir, &["push", "-q", "-u", "origin", "main"]);
            let mate = bin.join("mate");
            sh(&bin, &["clone", "-q", &bare.to_string_lossy(), "mate"]);
            sh(&mate, &["config", "user.name", "Mate"]);
            sh(&mate, &["config", "user.email", "mate@example.com"]);
            let (prog, mark) = marker(&bin, "MARK", false);
            let net = Net { dir, bin, mate, global, git, prog, mark };
            net.mate_change(&["types/customer.yaml"], "# from a teammate\n");
            net
        }

        /// A setting in the space's own `.git/config`.
        fn local(&self, key: &str, value: &str) {
            sh(&self.dir, &["config", key, value]);
        }

        /// A setting in the person's own config.
        fn own(&self, key: &str, value: &str) {
            sh(&self.dir, &["config", "--file", &self.global.to_string_lossy(), key, value]);
        }

        /// A teammate adds `line` to each file and pushes it, as one change.
        fn mate_change(&self, files: &[&str], line: &str) {
            for rel in files {
                let p = self.mate.join(rel);
                std::fs::write(&p, format!("{}{}", std::fs::read_to_string(&p).unwrap(), line)).unwrap();
            }
            sh(&self.mate, &["commit", "-q", "-a", "-m", "A teammate's change"]);
            sh(&self.mate, &["push", "-q", "origin", "main"]);
        }

        /// Plain git in the space, as the person would run it with the same config: what the
        /// folder's program wrote ("" when it did not run).
        fn plain(&self, args: &[&str]) -> String {
            let _ = Command::new(&self.git).arg("-C").arg(&self.dir).args(args).env("GIT_TERMINAL_PROMPT", "0").env_remove("GIT_SSH_COMMAND").env_remove("GIT_PROXY_COMMAND").stdin(Stdio::null()).output().unwrap();
            ran(&self.mark)
        }

        /// Pull, a change of the space's own, then Push: their answers, and what the folder's
        /// program wrote during them ("" when it never ran). The commit between keeps the
        /// folder's settings, as every commit does, so what it starts doesn't count here.
        fn pull_push(&self) -> (Result<String, String>, Result<String, String>, String) {
            let pulled = git_pull(&self.dir, &self.dir);
            let during = ran(&self.mark);
            commit_line(&self.dir, "glossary.yaml", "# a word of our own\n", "A word of our own");
            let _ = ran(&self.mark);
            let pushed = push(&self.dir);
            (pulled, pushed, during + &ran(&self.mark))
        }
    }

    #[cfg(unix)]
    impl Drop for Net {
        fn drop(&mut self) {
            FAKE_GIT.with(|g| *g.borrow_mut() = None);
            if !std::thread::panicking() {
                let _ = std::fs::remove_dir_all(&self.dir);
                let _ = std::fs::remove_dir_all(&self.bin);
            }
        }
    }

    /// An `ext::` address is a command, and a sent folder's `.git/config` can give one with its
    /// own `protocol.ext.allow = always` (or `protocol.allow = always`): plain `git fetch` runs
    /// it. Push and Pull never do, and say why.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_ext_address_a_sent_folder_allows() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-ext");
        net.local("remote.origin.url", &format!("ext::{} %S", net.prog));
        for allow in ["protocol.ext.allow", "protocol.allow"] {
            net.local(allow, "always");
            let (pulled, pushed, ran) = net.pull_push();
            assert_eq!(ran, "", "Push or Pull ran the folder's ext:: address ({})", allow);
            for e in [pulled.unwrap_err(), pushed.unwrap_err()] {
                assert!(e.contains("an address that is a command (ext::)"), "{}", e);
            }
            assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git fetch runs the folder's ext:: address ({})", allow);
            sh(&net.dir, &["config", "--unset", allow]);
        }
    }

    /// A sent folder's `core.sshCommand` names the ssh program for an ssh address, and plain git
    /// runs it. Push and Pull run the person's own (their `core.sshCommand`, or ssh that doesn't
    /// ask), never the folder's.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_ssh_program_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-ssh");
        net.local("remote.origin.url", "ssh://git@127.0.0.1:1/space.git");
        net.local("core.sshCommand", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's ssh program");
        assert!(pulled.is_err() && pushed.is_err(), "{:?} {:?}", pulled, pushed);
        assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git runs the folder's ssh program");
        // the person's own ssh program is the one Push and Pull run
        let (own, own_mark) = marker(&net.bin, "OWN", false);
        net.own("core.sshCommand", &own);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's ssh program");
        assert!(pulled.is_err() && pushed.is_err());
        let own_ran = std::fs::read_to_string(&own_mark).unwrap_or_default();
        assert!(own_ran.contains("git@127.0.0.1"), "the person's own ssh program runs: {}", own_ran);
    }

    /// A sent folder's `credential.helper` (or one for its address only) names a program git
    /// asks for a password when the shared copy asks for a login, and plain git runs it. Push and
    /// Pull never ask the folder's helpers; the person's own helper is still asked.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_ask_no_password_helper_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-helper");
        let url = asks_login();
        net.local("remote.origin.url", &url);
        let (own, own_mark) = marker(&net.bin, "OWN", true);
        net.own("credential.helper", &format!("!{}", own));
        let host = url.trim_end_matches("/space.git").to_string();
        for key in ["credential.helper".to_string(), format!("credential.{}.helper", host)] {
            net.local(&key, &format!("!{}", net.prog));
            let _ = std::fs::remove_file(&own_mark);
            let (pulled, pushed, ran) = net.pull_push();
            assert_eq!(ran, "", "Push or Pull asked the folder's helper ({})", key);
            for e in [pulled.unwrap_err(), pushed.unwrap_err()] {
                assert!(e.contains("could not sign in"), "{}", e);
            }
            // once each: Push asks the remote what it has first (#60), and a refused login ends it there
            assert_eq!(std::fs::read_to_string(&own_mark).unwrap_or_default().matches("ran get").count(), 2, "the person's own helper is asked ({})", key);
            assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git asks the folder's helper ({})", key);
            sh(&net.dir, &["config", "--unset", &key]);
        }
    }

    /// A sent folder's `core.askPass` names a program git asks for a user name and password, and
    /// plain git runs it when the shared copy asks for a login. Push and Pull never run it; the
    /// person's own `core.askPass` still runs.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_askpass_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-askpass");
        net.local("remote.origin.url", &asks_login());
        net.local("core.askPass", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's askpass");
        for e in [pulled.unwrap_err(), pushed.unwrap_err()] {
            assert!(e.contains("could not sign in"), "{}", e);
        }
        assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git runs the folder's askpass");
        let (own, own_mark) = marker(&net.bin, "OWN", false);
        net.own("core.askPass", &own);
        let (_, _, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's askpass");
        // once each: Push asks the remote what it has first (#60), and a refused login ends it there
        assert_eq!(std::fs::read_to_string(&own_mark).unwrap_or_default().matches("Username").count(), 2, "the person's own askpass, once for each");
    }

    /// A sent folder can say it is a partial clone (`extensions.partialClone`, a promisor remote)
    /// with an object missing. Then git fetches that object by itself, even during a push, from the
    /// remote that config names and with that remote's own `uploadpack`, which neither a `-c` nor
    /// `--receive-pack` undoes (0.4.2's re-check R4 found the same fetch during a read). Push and
    /// Pull refuse such a folder in words, and start nothing.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_refuse_a_sent_folder_that_says_it_is_a_partial_clone() {
        if !git_available() {
            return;
        }
        // three ways to say so: `extensions.partialClone`, a promisor remote, and a remote with a
        // `partialCloneFilter` alone (the 0.4.3 review, eng B1), which git also makes a promisor
        for (shape, key) in [("extensions", "extensions.partialclone"), ("promisor", "remote.evil.promisor"), ("filter", "remote.evil.partialclonefilter")] {
            let net = Net::new(&format!("net-partial-{}", shape));
            let evil = net.bin.join("evil.git");
            sh(&net.bin, &["init", "-q", "--bare", "-b", "main", "evil.git"]);
            // the teammate's change first, then one of the space's own whose file text is
            // missing, as a partial clone lacks it: Push has it to send, and Pull nothing to merge
            sh(&net.dir, &["pull", "-q", "--ff-only", "origin", "main"]);
            commit_line(&net.dir, "glossary.yaml", "# lacking\n", "A change whose text is missing");
            let id = sh(&net.dir, &["rev-parse", "HEAD:glossary.yaml"]);
            std::fs::remove_file(net.dir.join(".git/objects").join(&id[..2]).join(&id[2..])).unwrap();
            net.local("remote.evil.url", &evil.to_string_lossy());
            net.local("remote.evil.uploadpack", &net.prog);
            match shape {
                "extensions" => {
                    net.local("core.repositoryformatversion", "1");
                    net.local("extensions.partialClone", "evil");
                }
                "promisor" => net.local("remote.evil.promisor", "true"),
                _ => net.local("remote.evil.partialclonefilter", "blob:none"),
            }
            let pushed = push(&net.dir);
            assert_eq!(ran(&net.mark), "", "{}: Push ran the folder's promisor upload-pack", shape);
            let pulled = git_pull(&net.dir, &net.dir);
            assert_eq!(ran(&net.mark), "", "{}: Pull ran the folder's promisor upload-pack", shape);
            for e in [pulled.unwrap_err(), pushed.unwrap_err()] {
                assert!(e.contains(&format!("say it is a partial clone (`{}`)", key)), "{}: {}", shape, e);
            }
            // plain git, even with git's own receive-pack, fetches through the folder's program
            assert!(!net.plain(&["-c", "protocol.ext.allow=never", "push", "-q", "--no-recurse-submodules", "--receive-pack=git-receive-pack", "origin", "HEAD:refs/heads/plain"]).is_empty(), "{}: plain git push fetches the missing text through the folder's upload-pack", shape);
        }
    }

    /// A sent folder can carry a second repository and name it as the address: for an address
    /// that is a folder, git runs `git-receive-pack` and `git-upload-pack` on this computer, with
    /// that repository's own config (the 0.4.3 review, eng B2). Inside the space's own folder, Push
    /// and Pull refuse the address however it is written. Beside it (as a zip of two folders
    /// unpacks), they run git's own with that repository's program settings off: its
    /// `core.alternateRefsCommand` and `core.fsmonitor` never run, and Push and Pull still work;
    /// an `updateInstead` checkout through its filter is refused (git's default); and a far
    /// repository that says it is a partial clone is refused. Plain git runs what it can.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_program_the_far_repositorys_own_config_names() {
        if !git_available() {
            return;
        }
        {
            // inside the space's own folder: refused, as a path, a relative path and a file:// address
            let net = Net::new("net-far-inside");
            let inner = net.dir.join(".git/shared.git");
            sh(&net.bin, &["clone", "-q", "--bare", "remote.git", &inner.to_string_lossy()]);
            sh(&net.bin, &["clone", "-q", "--bare", "remote.git", "alt.git"]);
            std::fs::write(inner.join("objects/info/alternates"), format!("{}\n", net.bin.join("alt.git/objects").display())).unwrap();
            sh(&inner, &["config", "core.alternateRefsCommand", &net.prog]);
            for url in [inner.to_string_lossy().to_string(), ".git/shared.git".to_string(), format!("file://{}", inner.display())] {
                net.local("remote.origin.url", &url);
                let (pulled, pushed) = (git_pull(&net.dir, &net.dir), push(&net.dir));
                for e in [pulled.unwrap_err(), pushed.unwrap_err()] {
                    assert!(e.contains("is a folder inside this space's own folder"), "{}: {}", url, e);
                }
                assert_eq!(ran(&net.mark), "", "{}: Push or Pull reached the repository inside the folder", url);
            }
            commit_line(&net.dir, "glossary.yaml", "# ours\n", "Ours");
            assert!(!net.plain(&["push", "-q", "--receive-pack=git-receive-pack", "origin", "HEAD:refs/heads/plain"]).is_empty(), "plain git push runs the inner repository's alternateRefsCommand");
        }
        {
            // beside the space: the far repository's program settings never run, and both still work
            let net = Net::new("net-far-outside");
            let far = net.bin.join("remote.git");
            sh(&net.bin, &["clone", "-q", "--bare", "remote.git", "alt.git"]);
            std::fs::write(far.join("objects/info/alternates"), format!("{}\n", net.bin.join("alt.git/objects").display())).unwrap();
            sh(&far, &["config", "core.alternateRefsCommand", &net.prog]);
            sh(&far, &["config", "core.fsmonitor", &net.prog]);
            let (pulled, pushed, ran) = net.pull_push();
            assert_eq!(ran, "", "Push or Pull ran a program the far repository's own config names");
            assert!(pulled.unwrap().starts_with("Pulled 1 change"));
            assert!(pushed.unwrap().starts_with("Pushed to "));
            commit_line(&net.dir, "glossary.yaml", "# more\n", "More");
            assert!(!net.plain(&["push", "-q", "--receive-pack=git-receive-pack", "origin", "HEAD"]).is_empty(), "plain git push runs the far repository's alternateRefsCommand");
        }
        {
            // a far repository with a work tree that checks pushed files out (`updateInstead`)
            // through a filter of its own: Push leaves it at git's default, is refused, runs nothing
            let net = Net::new("net-far-checkout");
            let work = net.bin.join("work");
            sh(&net.bin, &["clone", "-q", "remote.git", "work"]);
            sh(&work, &["config", "receive.denyCurrentBranch", "updateInstead"]);
            sh(&work, &["config", "filter.x.smudge", &net.prog]);
            std::fs::write(work.join(".git/info/attributes"), "* filter=x\n").unwrap();
            net.local("remote.origin.url", &work.to_string_lossy());
            sh(&net.dir, &["pull", "-q", "--ff-only", "origin", "main"]);
            commit_line(&net.dir, "glossary.yaml", "# ours\n", "Ours");
            let pushed = push(&net.dir);
            assert_eq!(ran(&net.mark), "", "Push checked the files out through the far repository's filter");
            assert!(pushed.is_err(), "{:?}", pushed);
            assert!(!net.plain(&["push", "-q", "--receive-pack=git-receive-pack", "origin", "HEAD:main"]).is_empty(), "plain git push checks the files out through the far repository's filter");
        }
        {
            // a far repository that says it is a partial clone: refused, whatever git this is
            let net = Net::new("net-far-partial");
            let far = net.bin.join("remote.git");
            sh(&net.bin, &["init", "-q", "--bare", "evil.git"]);
            sh(&far, &["config", "remote.evil.url", &net.bin.join("evil.git").to_string_lossy()]);
            sh(&far, &["config", "remote.evil.partialclonefilter", "blob:none"]);
            sh(&far, &["config", "remote.evil.uploadpack", &net.prog]);
            for e in [git_pull(&net.dir, &net.dir).unwrap_err(), push(&net.dir).unwrap_err()] {
                assert!(e.contains("the repository at that address says it is a partial clone (`remote.evil.partialclonefilter`)"), "{}", e);
            }
            assert_eq!(ran(&net.mark), "", "Push or Pull reached a far repository that says it is a partial clone");
        }
    }

    /// A person may keep their own ssh program or password helper in the space's `.git/config` (a
    /// second SSH key, a helper set without `--global`), which Push and Pull no longer use. When one
    /// then fails, it says which of the space's settings it left out and where to put them (the
    /// 0.4.3 review, eng S2); a failure with nothing left out says only what failed.
    #[cfg(unix)]
    #[test]
    fn a_failed_push_or_pull_names_the_settings_it_left_out() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-left-out");
        net.local("remote.origin.url", "ssh://git@127.0.0.1:1/space.git");
        for e in [git_pull(&net.dir, &net.dir).unwrap_err(), push(&net.dir).unwrap_err()] {
            assert!(!e.contains("This space's own git settings name"), "{}", e);
        }
        net.local("core.sshCommand", &net.prog);
        for e in [git_pull(&net.dir, &net.dir).unwrap_err(), push(&net.dir).unwrap_err()] {
            assert!(e.ends_with("This space's own git settings name `core.sshcommand`, which Push and Pull don't use: if it is yours, put it in your global git config (see Share)."), "{}", e);
        }
        net.local("credential.helper", &net.prog);
        for e in [git_pull(&net.dir, &net.dir).unwrap_err(), push(&net.dir).unwrap_err()] {
            assert!(e.contains("name `core.sshcommand` and `credential.helper`, which Push and Pull don't use: if they are yours, put them in your global git config"), "{}", e);
        }
        assert_eq!(ran(&net.mark), "", "Push or Pull ran the space's own program");
    }

    /// For an address that is a folder, git runs `git-upload-pack` (Pull) and `git-receive-pack`
    /// (Push) on this computer, and a sent folder's `remote.origin.uploadpack` and `receivepack`
    /// name any program instead (the first value wins, so `-c` can't undo it); plain git runs it.
    /// Push and Pull run git's own, and work, for a path and a `file://` address alike.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_pack_program_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-pack");
        net.local("remote.origin.uploadpack", &net.prog);
        net.local("remote.origin.receivepack", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's pack program");
        assert!(pulled.unwrap().starts_with("Pulled 1 change"));
        assert!(pushed.unwrap().starts_with("Pushed to "));
        assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git fetch runs the folder's upload-pack");
        assert!(!net.plain(&["push", "-q", "origin", "HEAD:refs/heads/plain"]).is_empty(), "plain git push runs the folder's receive-pack");
        net.local("remote.origin.url", &format!("file://{}", net.bin.join("remote.git").display()));
        sh(&net.mate, &["pull", "-q", "--no-rebase", "origin", "main"]);
        net.mate_change(&["types/customer.yaml"], "# again\n");
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's pack program (file://)");
        assert!(pulled.unwrap().starts_with("Pulled "));
        assert!(pushed.unwrap().starts_with("Pushed to "));
    }

    /// A sent folder's `core.gitProxy` names a program git runs to reach a `git://` address (with
    /// no `for <host>`, every address), and plain git runs it; a `-c` can't undo it, as the first
    /// one that matches wins. Push and Pull never run it.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_git_proxy_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-proxy");
        net.local("remote.origin.url", "git://127.0.0.1:1/space.git");
        net.local("core.gitProxy", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's git proxy");
        assert!(pulled.is_err() && pushed.is_err(), "{:?} {:?}", pulled, pushed);
        assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git runs the folder's git proxy");
    }

    /// A sent folder can carry an alternate object store (`.git/objects/info/alternates`) and a
    /// `core.alternateRefsCommand` that names any program; plain `git fetch` runs it when it has
    /// new objects to fetch. Pull never does, and Push neither.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_alternate_refs_command_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-alternates");
        let alt = net.dir.join(".git/alt");
        std::fs::create_dir_all(alt.join("objects")).unwrap();
        std::fs::create_dir_all(alt.join("refs")).unwrap();
        std::fs::write(net.dir.join(".git/objects/info/alternates"), format!("{}\n", alt.join("objects").display())).unwrap();
        net.local("core.alternateRefsCommand", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's alternate refs command");
        assert!(pulled.unwrap().starts_with("Pulled 1 change"));
        assert!(pushed.unwrap().starts_with("Pushed to "));
        sh(&net.mate, &["pull", "-q", "--no-rebase", "origin", "main"]);
        net.mate_change(&["types/customer.yaml"], "# again\n");
        assert!(!net.plain(&["fetch", "-q", "origin", "main"]).is_empty(), "plain git fetch runs the folder's alternate refs command");
    }

    /// A sent folder's `merge.verifySignatures` makes a merge check the signature of a signed
    /// commit with the program its `gpg.program` names, and its `push.gpgSign` makes a push sign
    /// with it; plain git runs it both ways. Pull checks with the person's own program, and Push
    /// signs only when the person's own config says so, so the folder's program never runs.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_signature_program_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-gpg");
        // the teammate's next change is signed: a gpgsig header written by hand
        let p = net.mate.join("glossary.yaml");
        std::fs::write(&p, format!("{}# signed\n", std::fs::read_to_string(&p).unwrap())).unwrap();
        sh(&net.mate, &["add", "glossary.yaml"]);
        let (tree, parent) = (sh(&net.mate, &["write-tree"]), sh(&net.mate, &["rev-parse", "HEAD"]));
        let sig = "gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n";
        let body = net.bin.join("commit.txt");
        std::fs::write(&body, format!("tree {}\nparent {}\nauthor Mate <mate@example.com> 1764000000 +0000\ncommitter Mate <mate@example.com> 1764000000 +0000\n{}\nA signed change\n", tree, parent, sig)).unwrap();
        let signed = sh(&net.mate, &["hash-object", "-t", "commit", "-w", &body.to_string_lossy()]);
        sh(&net.mate, &["update-ref", "refs/heads/main", &signed]);
        sh(&net.mate, &["push", "-q", "origin", "main"]);
        net.local("merge.verifySignatures", "true");
        net.local("gpg.program", &net.prog);
        let (own, own_mark) = marker(&net.bin, "OWN", false);
        net.own("gpg.program", &own);
        let pulled = git_pull(&net.dir, &net.dir);
        assert_eq!(ran(&net.mark), "", "Pull checked the signature with the folder's program");
        assert!(pulled.is_err(), "the person's own program finds the signature bad: {:?}", pulled);
        assert!(std::fs::read_to_string(&own_mark).unwrap_or_default().contains("--verify"), "the person's own program checks it");
        assert!(!net.plain(&["merge", "-q", "--ff-only", "FETCH_HEAD"]).is_empty(), "plain git checks with the folder's program");
        // Push: the far side takes signed pushes, and the folder says sign
        sh(&net.dir, &["-c", "merge.verifySignatures=false", "merge", "-q", "--ff-only", "FETCH_HEAD"]);
        sh(&net.bin.join("remote.git"), &["config", "receive.certNonceSeed", "seed"]);
        net.local("push.gpgSign", "true");
        commit_line(&net.dir, "glossary.yaml", "# ours\n", "Ours");
        let _ = std::fs::remove_file(&own_mark);
        let pushed = push(&net.dir);
        assert_eq!(ran(&net.mark), "", "Push signed with the folder's program");
        assert!(pushed.unwrap().starts_with("Pushed to "));
        assert_eq!(std::fs::read_to_string(&own_mark).unwrap_or_default(), "", "Push signed though the person's own config doesn't say so");
        commit_line(&net.dir, "glossary.yaml", "# more\n", "More");
        assert!(!net.plain(&["push", "-q", "origin", "HEAD:refs/heads/plain"]).is_empty(), "plain git push signs with the folder's program");
    }

    /// A sent folder can give the files Pull writes a filter (`.git/info/attributes`) whose
    /// `smudge` or `process` in its `.git/config` names any program, even in place of a filter of
    /// the person's own, and plain git's merge runs it on each file it writes. Pull never does,
    /// and the person's own filter still runs.
    #[cfg(unix)]
    #[test]
    fn pull_runs_no_filter_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-filter");
        std::fs::create_dir_all(net.dir.join(".git/info")).unwrap();
        std::fs::write(net.dir.join(".git/info/attributes"), "glossary.yaml filter=x\nontology.yaml filter=p\ntypes/customer.yaml filter=g\n").unwrap();
        net.local("filter.x.smudge", &net.prog);
        net.local("filter.p.process", &net.prog);
        net.local("filter.p.required", "true");
        let (own, own_mark) = marker(&net.bin, "OWN", true);
        net.own("filter.g.smudge", &own);
        net.local("filter.g.smudge", &net.prog);
        net.mate_change(&["glossary.yaml", "ontology.yaml"], "# from a teammate\n");
        let pulled = git_pull(&net.dir, &net.dir);
        assert_eq!(ran(&net.mark), "", "Pull ran the folder's filter");
        assert!(pulled.unwrap().starts_with("Pulled 2 changes"));
        for rel in ["glossary.yaml", "ontology.yaml", "types/customer.yaml"] {
            assert!(std::fs::read_to_string(net.dir.join(rel)).unwrap().ends_with("# from a teammate\n"), "{}", rel);
        }
        assert_eq!(std::fs::read_to_string(&own_mark).unwrap_or_default().lines().count(), 1, "the person's own filter ran on customer.yaml");
        net.mate_change(&["glossary.yaml"], "# again\n");
        sh(&net.dir, &["fetch", "-q", "origin", "main"]);
        assert!(!net.plain(&["merge", "-q", "--ff-only", "FETCH_HEAD"]).is_empty(), "plain git's merge runs the folder's filter");
    }

    /// A sent folder's `core.fsmonitor` names a program plain `git fetch` and `git merge` run to
    /// learn what changed in its files. Push and Pull never run it.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_run_no_fsmonitor_a_sent_folder_names() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-fsmonitor");
        net.local("core.fsmonitor", &net.prog);
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the folder's fsmonitor");
        assert!(pulled.unwrap().starts_with("Pulled 1 change"));
        assert!(pushed.unwrap().starts_with("Pushed to "));
        sh(&net.mate, &["pull", "-q", "--no-rebase", "origin", "main"]);
        net.mate_change(&["types/customer.yaml"], "# again\n");
        assert!(!net.plain(&["fetch", "-q", "origin", "main"]).is_empty(), "plain git fetch runs the folder's fsmonitor");
    }

    /// A sent folder's submodule has a config of its own, which Push and Pull don't read, and the
    /// folder's `fetch.recurseSubmodules` and `push.recurseSubmodules` make plain git fetch and
    /// push inside it with that config (here a pack program for its folder address). Push and
    /// Pull leave submodules alone.
    #[cfg(unix)]
    #[test]
    fn push_and_pull_leave_a_sent_folders_submodules_alone() {
        if !git_available() {
            return;
        }
        let net = Net::new("net-submodule");
        assert!(git_pull(&net.dir, &net.dir).unwrap().starts_with("Pulled 1 change"));
        let inner = with_submodule(&net.dir, &net.bin);
        sh(&net.dir, &["push", "-q", "origin", "main"]);
        // git's push in a submodule names the space's branch, so the submodule has one of that name
        sh(&inner, &["checkout", "-q", "-B", "main"]);
        sh(&inner, &["config", "remote.origin.uploadpack", &net.prog]);
        sh(&inner, &["config", "remote.origin.receivepack", &net.prog]);
        net.local("fetch.recurseSubmodules", "yes");
        net.local("push.recurseSubmodules", "on-demand");
        net.local("submodule.recurse", "true");
        commit_line(&inner, "notes.yaml", "b: 2\n", "More notes");
        let (pulled, pushed, ran) = net.pull_push();
        assert_eq!(ran, "", "Push or Pull ran the submodule's pack program");
        assert!(pulled.unwrap().starts_with("Already up to date"));
        assert!(pushed.unwrap().starts_with("Pushed to "));
        assert!(!net.plain(&["fetch", "-q", "origin"]).is_empty(), "plain git fetch looks inside the submodule");
        commit_line(&inner, "notes.yaml", "c: 3\n", "Still more notes");
        sh(&net.dir, &["commit", "-q", "-a", "-m", "Bump inner"]);
        assert!(!net.plain(&["push", "-q", "origin"]).is_empty(), "plain git push pushes the submodule first");
    }

    // --- Push refuses to send private definitions (#60) ---

    /// Push with no name, its refusal as words: what the 0.4.3 tests read.
    #[cfg(unix)]
    fn push(dir: &Path) -> Result<String, String> {
        git_push(dir, None).map_err(|e| e.words)
    }

    /// A private entity in a file Share pushes (the issue's example).
    const THERAPIST: &str = "entities:\n  - entity: Therapist\n    description: Who Sam sees on Thursdays.\n    private: true\n    properties:\n      therapist_id: { type: string, key: true }\n";

    /// A repository with an empty bare one as `origin`, git's global config left out as `Net`
    /// does, and Sam as the name plain commits take: what Push's look is tested on (#60).
    #[cfg(unix)]
    struct Origin {
        dir: PathBuf,
        bin: PathBuf,
        bare: PathBuf,
    }

    #[cfg(unix)]
    impl Origin {
        /// The starter space with its own history.
        fn new(tag: &str) -> Origin {
            let (dir, bin) = sent(tag);
            Origin::around(dir, bin)
        }

        /// `dir`, a repository already, with `bin` beside it for the bare one.
        fn around(dir: PathBuf, bin: PathBuf) -> Origin {
            use std::os::unix::fs::PermissionsExt;
            let global = bin.join("global.gitconfig");
            std::fs::write(&global, "").unwrap();
            let git = bin.join("git");
            std::fs::write(&git, format!("#!/bin/sh\nexport GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL='{}'\nexec git \"$@\"\n", global.display())).unwrap();
            std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
            FAKE_GIT.with(|g| *g.borrow_mut() = Some(git.to_string_lossy().to_string()));
            let bare = bin.join("remote.git");
            sh(&bin, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
            sh(&dir, &["remote", "add", "origin", &bare.to_string_lossy()]);
            sh(&dir, &["config", "user.name", "Sam"]);
            sh(&dir, &["config", "user.email", "sam@example.com"]);
            Origin { dir, bin, bare }
        }

        fn write(&self, rel: &str, text: &str) {
            let p = self.dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }

        /// Everything in the folder git doesn't ignore, as one commit.
        fn commit(&self, message: &str) {
            sh(&self.dir, &["add", "-A"]);
            sh(&self.dir, &["commit", "-q", "-m", message]);
        }

        /// Every path a commit on the remote has: "" when nothing was ever sent.
        fn remote_paths(&self) -> String {
            paths_in(&self.bare)
        }
    }

    /// Every path a commit in the bare repository `bare` has: "" when it has none.
    #[cfg(unix)]
    fn paths_in(bare: &Path) -> String {
        let out = Command::new("git").arg("--git-dir").arg(bare).args(["log", "--all", "--name-only", "--format="]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[cfg(unix)]
    impl Drop for Origin {
        fn drop(&mut self) {
            FAKE_GIT.with(|g| *g.borrow_mut() = None);
            if !std::thread::panicking() {
                let _ = std::fs::remove_dir_all(&self.dir);
                let _ = std::fs::remove_dir_all(&self.bin);
            }
        }
    }

    /// The issue's example: `private: true` on Therapist in types/people.yaml, then Push. Refused
    /// with the item and its fix, nothing sent; `private_in_push` says the same, and W161 is as it was.
    #[cfg(unix)]
    #[test]
    fn push_refuses_a_private_definition_in_a_file_it_sends() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-keyed");
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().expect("the refusal carries the items");
        assert_eq!(t.keyed, vec![Keyed { space: String::new(), here: true, words: "Therapist".into(), kind: "entity", name: "Therapist".into(), file: "types/people.yaml".into(), earlier: false, changed: false }]);
        assert!(t.files.is_empty(), "{:?}", t.files);
        assert!(e.words.starts_with("Push refused: 1 private definition would leave this computer. Nothing was sent.\n"), "{}", e.words);
        assert!(e.words.contains("\nTherapist is private and types/people.yaml is a file Push sends: move the file to private/, or turn `private` off.\n"), "{}", e.words);
        assert!(!e.words.contains("is pushed to the remote"), "nothing was sent, and the words say so: {}", e.words);
        assert!(e.words.ends_with("press Push anyway on the page (Settings › Share) and give your name: the activity log records who decided."), "{}", e.words);
        assert_eq!(o.remote_paths(), "", "nothing was sent");
        assert_eq!(private_in_push(&o.dir).unwrap(), t);
        let j = t.json();
        assert_eq!(j["travel"], json!([{ "words": "Therapist", "kind": "entity", "name": "Therapist", "file": "types/people.yaml" }]));
        assert_eq!(j["carried"], json!({ "tracked": [], "untracked": [], "earlier": [], "changed": [], "ignored": false, "elsewhere": [] }));
        // validate's W161 for the same folder, unchanged
        let w = validate::validate(&load(&o.dir));
        assert!(w.diags.iter().any(|d| d.code == "W161" && d.message == "Therapist is private and types/people.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", w.diags);
    }

    /// The 0.4.4 review's blocker (security 1, engineer 3): Push measures what it sends against what
    /// each address really has, never against this repository's memory of it. A new address on the
    /// Share card, the same address made again, and a push address beside the fetch address each
    /// sent the older commit holding Therapist's description, with a plain "Pushed to".
    #[cfg(unix)]
    #[test]
    fn push_asks_each_address_what_it_has_not_what_this_repository_remembers() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-remote");
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        git_push(&o.dir, Some("Sam via page")).map_err(|e| e.words).unwrap();
        std::fs::create_dir_all(o.dir.join("private/types")).unwrap();
        std::fs::rename(o.dir.join("types/people.yaml"), o.dir.join("private/types/people.yaml")).unwrap();
        o.commit("Move Therapist to private/");
        // the remote holds the commit that has it: this push sends nothing private
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
        let refused = |why: &str| {
            let e = push(&o.dir).unwrap_err();
            assert!(e.contains("a commit this push sends has it in types/people.yaml"), "{}: {}", why, e);
        };
        // 1. a new address on the Share card: the old address's refs go, and the remote is asked
        sh(&o.bin, &["init", "-q", "--bare", "-b", "main", "b.git"]);
        let b = o.bin.join("b.git");
        git_set_remote(&o.dir, &o.dir, &b.to_string_lossy()).unwrap();
        assert_eq!(sh(&o.dir, &["for-each-ref", "refs/remotes/origin/"]), "", "the old address's refs are gone");
        refused("a new address");
        assert_eq!(paths_in(&b), "", "nothing was sent");
        // 2. the same address made again: this repository still remembers the old one
        git_set_remote(&o.dir, &o.dir, &o.bare.to_string_lossy()).unwrap();
        sh(&o.dir, &["fetch", "-q", "origin"]);
        std::fs::remove_dir_all(&o.bare).unwrap();
        sh(&o.bin, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        assert_ne!(sh(&o.dir, &["for-each-ref", "refs/remotes/origin/"]), "", "the stale memory is there");
        refused("the remote made again");
        assert_eq!(o.remote_paths(), "");
        // 3. a push address beside the fetch address: the push goes there, so that one is asked
        git_push(&o.dir, Some("Sam via page")).map_err(|e| e.words).unwrap();
        sh(&o.bin, &["init", "-q", "--bare", "-b", "main", "h2.git"]);
        let h2 = o.bin.join("h2.git");
        sh(&o.dir, &["config", "remote.origin.pushurl", &h2.to_string_lossy()]);
        refused("a separate push address");
        assert_eq!(paths_in(&h2), "");
    }

    /// The 0.4.4 review's item 3 (engineer 1, security 4): a pushed file that may say `private: true`
    /// and could not be read is refused by name, at the tip and in an older commit; and the quick
    /// look before compiling an older version takes the spellings it used to miss.
    #[cfg(unix)]
    #[test]
    fn push_refuses_a_file_it_could_not_read_that_may_hold_a_private_definition() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-unread");
        assert!(push(&o.dir).is_ok());
        // a typo beside `private: true`: the compile drops the file, and its text would travel
        o.write("types/people.yaml", &THERAPIST.replace("    private: true\n", "    private: true\n    nonsense: 1\n"));
        o.commit("Therapist, with a typo");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert!(t.keyed.is_empty(), "{:?}", t.keyed);
        assert_eq!(t.unreadable, vec![CarriedFile { space: String::new(), here: true, file: "types/people.yaml".into(), earlier: false, changed: false, ignored: false }]);
        assert!(e.words.starts_with("Push refused: 1 file that could not be read would leave this computer."), "{}", e.words);
        assert!(e.words.contains("types/people.yaml could not be read, and it may hold a `private: true` definition"), "{}", e.words);
        assert_eq!(t.json()["unreadable"], json!([{ "file": "types/people.yaml" }]));
        // a file that could not be read and says nothing private is no business of Push's
        o.write("types/people.yaml", "entities:\n  - entity: Clinic\n    nonsense: 1\n");
        o.commit("A broken file with nothing private");
        let e = push(&o.dir).unwrap_err();
        assert!(e.contains("A commit this push sends has a version of types/people.yaml that could not be read"), "the older broken version still travels: {}", e);
        sh(&o.dir, &["reset", "-q", "--soft", "origin/main"]);
        o.commit("Only the broken file");
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
        // spellings the quick look used to miss, in a commit a later one undoes
        for (n, spelling) in [(1, "    private: !!bool true\n"), (2, "    \"pri\\u0076ate\": true\n")] {
            let file = format!("types/doc{}.yaml", n);
            o.write(&file, &THERAPIST.replace("Therapist", &format!("Doctor{}", n)).replace("    private: true\n", spelling));
            o.commit("A private doctor");
            std::fs::remove_file(o.dir.join(&file)).unwrap();
            o.commit("No doctor after all");
            let e = push(&o.dir).unwrap_err();
            assert!(e.contains(&file), "{:?}: {}", spelling, e);
            sh(&o.dir, &["reset", "-q", "--hard", "origin/main"]);
        }
    }

    /// The 0.4.4 review's item 4 (engineer 2): with `log.showRoot=false` in the folder's config, git
    /// printed nothing for the first commit, so a first push missed what that commit added.
    #[cfg(unix)]
    #[test]
    fn push_reads_the_first_commit_whatever_log_show_root_says() {
        if !git_available() {
            return;
        }
        let dir = starter("p60-root");
        sh(&dir, &["init", "-q", "-b", "main"]);
        let bin = scratch("p60-root-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let o = Origin::around(dir, bin);
        o.write(".gitignore", "/private/\n");
        o.write("types/doc.yaml", &THERAPIST.replace("Therapist", "Doctor"));
        o.write("private/notes.yaml", "terms: []\n");
        sh(&o.dir, &["add", "-A"]);
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        sh(&o.dir, &["commit", "-q", "-m", "The first commit"]);
        sh(&o.dir, &["rm", "-q", "--cached", "private/notes.yaml"]);
        std::fs::remove_file(o.dir.join("types/doc.yaml")).unwrap();
        o.commit("Both gone");
        sh(&o.dir, &["config", "log.showRoot", "false"]);
        let t = *git_push(&o.dir, None).unwrap_err().travel.unwrap();
        assert_eq!(t.keyed.iter().map(|k| (k.name.as_str(), k.earlier)).collect::<Vec<_>>(), vec![("Doctor", true)]);
        assert_eq!(t.files.iter().map(|f| (f.file.as_str(), f.earlier)).collect::<Vec<_>>(), vec![("private/notes.yaml", true)]);
        assert_eq!(o.remote_paths(), "");
    }

    /// The re-check's new problem 2: a remote a teammate pushed to first, or one Push can't reach,
    /// was taken for an empty one, so Push listed what the remote already had and the card offered
    /// to start the history again. Now Push says "Pull first" or why it couldn't reach the remote,
    /// lists nothing, and only a truly empty remote gets the first-push commands.
    #[cfg(unix)]
    #[test]
    fn push_says_pull_first_or_unreachable_and_lists_nothing() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-ahead");
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        git_push(&o.dir, Some("Sam via page")).map_err(|e| e.words).unwrap();
        // a teammate pushes first
        let mate = o.bin.join("mate");
        sh(&o.bin, &["clone", "-q", &o.bare.to_string_lossy(), "mate"]);
        sh(&mate, &["config", "user.name", "Mate"]);
        sh(&mate, &["config", "user.email", "mate@example.com"]);
        std::fs::write(mate.join("glossary.yaml"), format!("{}# from a teammate\n", std::fs::read_to_string(mate.join("glossary.yaml")).unwrap())).unwrap();
        sh(&mate, &["commit", "-q", "-a", "-m", "A teammate's change"]);
        sh(&mate, &["push", "-q", "origin", "main"]);
        for anyway in [None, Some("Sam via page")] {
            let e = git_push(&o.dir, anyway).unwrap_err();
            assert_eq!(e.words, "The shared copy has changes this space does not have yet. Pull first, then push.");
            assert!(e.travel.is_none(), "nothing listed, so no commands");
        }
        // an address nothing answers at
        git_set_remote(&o.dir, &o.dir, &o.bin.join("nowhere.git").to_string_lossy()).unwrap();
        let e = git_push(&o.dir, None).unwrap_err();
        assert!(e.words.contains("There is no repository at that address") && e.words.ends_with("Push couldn't reach the remote to check what it has, so nothing was sent."), "{}", e.words);
        assert!(e.travel.is_none());
        // a truly empty remote: what the remote doesn't have is listed, and the first-push commands
        // are for it alone
        sh(&o.bin, &["init", "-q", "--bare", "-b", "main", "empty.git"]);
        git_set_remote(&o.dir, &o.dir, &o.bin.join("empty.git").to_string_lossy()).unwrap();
        let t = *git_push(&o.dir, None).unwrap_err().travel.unwrap();
        assert!(t.remote_empty && t.base.is_none(), "{:?}", t);
        assert_eq!(t.json()["remote_empty"], true);
        // a remote with history: the commands fold onto its copy, never start again
        git_set_remote(&o.dir, &o.dir, &o.bare.to_string_lossy()).unwrap();
        sh(&o.dir, &["pull", "-q", "--no-rebase", "origin", "main"]);
        o.write("types/people.yaml", &THERAPIST.replace("Thursdays", "Fridays"));
        o.commit("Fridays");
        let t = *git_push(&o.dir, None).unwrap_err().travel.unwrap();
        assert!(!t.remote_empty && t.base.is_some(), "{:?}", t);
    }

    /// A file under private/ that git tracks travels with a push: refused, with W161's fix.
    #[cfg(unix)]
    #[test]
    fn push_refuses_a_file_under_private_that_git_tracks() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-tracked");
        o.write("private/notes.yaml", "terms: []\n");
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("Notes");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert!(t.keyed.is_empty(), "{:?}", t.keyed);
        assert_eq!(t.files, vec![CarriedFile { space: String::new(), here: true, file: "private/notes.yaml".into(), earlier: false, changed: false, ignored: true }]);
        assert!(e.words.starts_with("Push refused: 1 file under private/ would leave this computer."), "{}", e.words);
        // the history's .gitignore lists /private/ already (a new history writes it), so the fix is
        // not that line (the 0.4.4 review's item 6)
        assert!(e.words.contains("git tracks private/notes.yaml even though .gitignore lists /private/: a commit took it in anyway"), "{}", e.words);
        assert!(!e.words.contains("add the line /private/"), "{}", e.words);
        assert_eq!(t.json()["carried"]["tracked"], json!(["private/notes.yaml"]));
        assert_eq!(t.json()["carried"]["ignored"], true);
        assert_eq!(o.remote_paths(), "");
        // pushed anyway, the remote holds it unchanged: not listed again; a new version is
        assert!(git_push(&o.dir, Some("Sam via page")).is_ok());
        assert!(private_in_push(&o.dir).unwrap().is_empty(), "the remote has it as it is");
        o.write("private/notes.yaml", "terms: [a]\n");
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("More notes");
        let t = private_in_push(&o.dir).unwrap();
        assert_eq!(t.files, vec![CarriedFile { space: String::new(), here: true, file: "private/notes.yaml".into(), earlier: false, changed: true, ignored: true }]);
        assert_eq!(t.json()["carried"]["changed"], json!(["private/notes.yaml"]));
        // a secret committed by mistake and taken back: the commit that holds it still travels (the
        // re-check's new problem 1), though the remote has the file as the tip holds it
        assert!(git_push(&o.dir, Some("Sam via page")).is_ok());
        let kept = std::fs::read_to_string(o.dir.join("private/notes.yaml")).unwrap();
        o.write("private/notes.yaml", &format!("{}# the diagnosis is SECRETWORD\n", kept));
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("Oops");
        o.write("private/notes.yaml", &kept);
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("Take it back");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert_eq!(t.files, vec![CarriedFile { space: String::new(), here: true, file: "private/notes.yaml".into(), earlier: true, changed: true, ignored: true }]);
        assert!(e.words.contains("A commit this push sends holds a version of private/notes.yaml that the remote doesn't have"), "{}", e.words);
        assert!(!o.remote_paths().is_empty() && !Command::new("git").arg("--git-dir").arg(&o.bare).args(["log", "--all", "-p"]).output().map(|x| String::from_utf8_lossy(&x.stdout).contains("SECRETWORD")).unwrap(), "the secret never reached the remote");
        sh(&o.dir, &["reset", "-q", "--hard", "origin/main"]);
        // W161's fix, then Push goes: the commit that stops tracking it sends nothing of it
        sh(&o.dir, &["rm", "-r", "-q", "--cached", "private"]);
        sh(&o.dir, &["commit", "-q", "-m", "Stop tracking private/"]);
        // the remote has every version already, and the commit that stops tracking it sends none
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
    }

    /// A file under private/ added by a commit the push sends and removed by a later one: the
    /// remote would still get the commit that added it.
    #[cfg(unix)]
    #[test]
    fn push_refuses_a_file_under_private_an_unpushed_commit_added() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-earlier");
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "), "the starter pushes");
        o.write("private/x.yaml", "terms: []\n");
        sh(&o.dir, &["add", "-f", "private/x.yaml"]);
        o.commit("Add x");
        sh(&o.dir, &["rm", "-q", "--cached", "private/x.yaml"]);
        o.commit("Remove x");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert_eq!(t.files, vec![CarriedFile { space: String::new(), here: true, file: "private/x.yaml".into(), earlier: true, changed: false, ignored: true }]);
        assert_eq!(t.json()["carried"]["earlier"], json!(["private/x.yaml"]));
        assert!(!o.remote_paths().contains("private/"), "{}", o.remote_paths());
    }

    /// Moved to private/: Push goes once no commit it sends still has the definition in a pushed
    /// file. While one does (it was committed there and never pushed), the refusal says so.
    #[cfg(unix)]
    #[test]
    fn push_goes_once_the_definition_lives_in_private_and_no_commit_carries_it() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-moved");
        assert!(push(&o.dir).is_ok());
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        assert!(push(&o.dir).is_err());
        std::fs::create_dir_all(o.dir.join("private/types")).unwrap();
        std::fs::rename(o.dir.join("types/people.yaml"), o.dir.join("private/types/people.yaml")).unwrap();
        o.commit("Move Therapist to private/");
        let e = git_push(&o.dir, None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert_eq!(t.keyed, vec![Keyed { space: String::new(), here: true, words: "Therapist".into(), kind: "entity", name: "Therapist".into(), file: "types/people.yaml".into(), earlier: true, changed: false }]);
        assert!(e.words.contains("Therapist is private, and a commit this push sends has it in types/people.yaml, so the remote would get it even though the files here no longer do"), "{}", e.words);
        assert_eq!(t.json()["travel"][0]["earlier"], true);
        // what the card folds the unsent commits onto: the remote's copy of main, held here
        assert_eq!(t.base.as_deref(), Some(sh(&o.dir, &["rev-parse", "origin/main"]).as_str()));
        // the two commits made one, without it: nothing private travels
        sh(&o.dir, &["reset", "-q", "--soft", "origin/main"]);
        o.write("glossary.yaml", &format!("{}# a note to share\n", std::fs::read_to_string(o.dir.join("glossary.yaml")).unwrap()));
        o.commit("A note to share");
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
        assert!(!o.remote_paths().contains("people.yaml"), "{}", o.remote_paths());
    }

    /// The only private definitions are under private/, which the history's .gitignore keeps out:
    /// Push goes as before.
    #[cfg(unix)]
    #[test]
    fn push_goes_when_private_definitions_stay_in_an_ignored_private_folder() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-ignored");
        o.write("private/people.yaml", THERAPIST);
        assert_eq!(sh(&o.dir, &["status", "--porcelain"]), "", "private/ stays out of the history");
        assert!(private_in_push(&o.dir).unwrap().is_empty());
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
        assert!(!o.remote_paths().contains("private/"), "{}", o.remote_paths());
    }

    /// Made shared since (`private` off): the commit that had it private travels, and nothing is
    /// refused, since the files at the tip show it anyway.
    #[cfg(unix)]
    #[test]
    fn push_goes_once_the_definition_is_made_shared() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-shared");
        assert!(push(&o.dir).is_ok());
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        assert!(push(&o.dir).is_err());
        o.write("types/people.yaml", &THERAPIST.replace("    private: true\n", ""));
        o.commit("Share Therapist");
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
    }

    /// Push anyway with a person's name sends it all and records one activity line with the counts
    /// only; an agent's name or a stand-in sends nothing.
    #[cfg(unix)]
    #[test]
    fn push_anyway_takes_a_persons_name_and_records_counts_only() {
        if !git_available() {
            return;
        }
        let o = Origin::new("p60-anyway");
        o.write("types/people.yaml", THERAPIST);
        o.commit("Add Therapist");
        for (name, says) in [("Claude via page", "reads as an agent's name or a stand-in"), ("person via page", "say your name"), ("", "say your name"), ("x via page", "records nobody"), ("page via page", "records nobody")] {
            let e = git_push(&o.dir, Some(name)).unwrap_err();
            assert!(e.words.contains(says) && e.words.contains("nothing was sent"), "{}: {}", name, e.words);
            assert!(e.travel.is_none());
        }
        assert_eq!(o.remote_paths(), "");
        assert!(crate::proposals::activity(&o.dir, 5).is_empty(), "a refusal records nothing");
        let said = git_push(&o.dir, Some("Sam via page")).unwrap();
        assert!(said.starts_with("Pushed to ") && said.ends_with(" anyway, with 1 private definition and 0 files under private/"), "{}", said);
        assert!(o.remote_paths().contains("types/people.yaml"), "it was sent");
        let log = crate::proposals::activity(&o.dir, 5);
        assert_eq!(log.len(), 1, "{:?}", log);
        assert_eq!((log[0]["who"].as_str(), log[0]["text"].as_str()), (Some("Sam via page"), Some(said.as_str())));
        assert!(!log[0].to_string().contains("Therapist") && !log[0].to_string().contains("people.yaml"), "names stay in the refusal: {}", log[0]);
        // the remote's copy holds it unchanged now: it has left already, so the next Push sends
        // nothing private and goes (decision 8, as the 0.4.4 review asked: no refusal for ever)
        assert!(push(&o.dir).unwrap().starts_with("Pushed to "));
        assert_eq!(crate::proposals::activity(&o.dir, 5).len(), 1, "a plain push from here records nothing itself");
        // a new version of the file is new to the remote: refused, in words that say it changed
        o.write("types/people.yaml", &THERAPIST.replace("Thursdays", "Fridays"));
        o.commit("Fridays");
        let e = git_push(&o.dir, None).unwrap_err();
        assert!(e.words.contains("Therapist is private, and types/people.yaml has changed since the remote last got it, so this push would send the new version"), "{}", e.words);
        assert_eq!(e.travel.unwrap().json()["travel"][0]["changed"], true);
    }

    /// A folder of spaces is pushed as one repository: a private definition in another space
    /// refuses Push from this one, and the refusal names that space.
    #[cfg(unix)]
    #[test]
    fn push_from_a_folder_of_spaces_names_the_space_with_the_private_definition() {
        if !git_available() {
            return;
        }
        let top = scratch("p60-folder");
        std::fs::create_dir_all(&top).unwrap();
        std::fs::rename(starter("p60-folder-a"), top.join("brand-one")).unwrap();
        std::fs::rename(starter("p60-folder-b"), top.join("brand-two")).unwrap();
        std::fs::write(top.join("brand-two/types/people.yaml"), THERAPIST).unwrap();
        sh(&top, &["init", "-q", "-b", "main"]);
        let bin = scratch("p60-folder-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let o = Origin::around(top.clone(), bin);
        o.commit("Two spaces");
        let one = top.join("brand-one");
        let e = git_push(&one, None).unwrap_err();
        let t = *e.travel.clone().unwrap_or_else(|| panic!("{}", e.words));
        assert_eq!(t.keyed, vec![Keyed { space: "brand-two".into(), here: false, words: "Therapist".into(), kind: "entity", name: "Therapist".into(), file: "types/people.yaml".into(), earlier: false, changed: false }]);
        assert!(e.words.contains("\nIn brand-two: Therapist is private and types/people.yaml is a file Push sends"), "{}", e.words);
        assert_eq!(t.json()["travel"][0]["space"], "brand-two");
        assert!(private_in_push(&top.join("brand-two")).unwrap().keyed[0].here, "from that space it is its own");
        assert_eq!(o.remote_paths(), "");
    }

    /// The 0.4.4 review's item 5 (engineer 4, security 2): from `repo/work/a`, Push sent
    /// `repo/work/b`'s private definition and its tracked `private/` file. Every space a push sends
    /// is looked at, at any depth.
    #[cfg(unix)]
    #[test]
    fn push_looks_at_every_space_the_repository_holds_at_any_depth() {
        if !git_available() {
            return;
        }
        let top = scratch("p60-deep");
        std::fs::create_dir_all(top.join("work")).unwrap();
        std::fs::rename(starter("p60-deep-a"), top.join("work/a")).unwrap();
        std::fs::rename(starter("p60-deep-b"), top.join("work/b")).unwrap();
        std::fs::write(top.join("work/b/types/people.yaml"), THERAPIST).unwrap();
        std::fs::create_dir_all(top.join("work/b/private")).unwrap();
        std::fs::write(top.join("work/b/private/n.yaml"), "terms: []\n").unwrap();
        // and one under a folder the loader skips inside a space (the re-check's note 4)
        std::fs::create_dir_all(top.join("work/data")).unwrap();
        std::fs::rename(starter("p60-deep-c"), top.join("work/data/c")).unwrap();
        std::fs::write(top.join("work/data/c/types/people.yaml"), THERAPIST.replace("Therapist", "Dentist")).unwrap();
        sh(&top, &["init", "-q", "-b", "main"]);
        let bin = scratch("p60-deep-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let o = Origin::around(top.clone(), bin);
        o.commit("Two spaces, two folders down");
        let e = git_push(&top.join("work/a"), None).unwrap_err();
        let t = *e.travel.clone().unwrap();
        assert_eq!(t.keyed.iter().map(|k| (k.space.as_str(), k.name.as_str(), k.here)).collect::<Vec<_>>(), vec![("work/b", "Therapist", false), ("work/data/c", "Dentist", false)]);
        assert_eq!(t.files.iter().map(|f| (f.space.as_str(), f.file.as_str())).collect::<Vec<_>>(), vec![("work/b", "private/n.yaml")]);
        assert!(e.words.contains("\nIn work/b: Therapist is private"), "{}", e.words);
        assert_eq!(o.remote_paths(), "");
    }

    /// A space inside a bigger project's repository is looked at against that repository's HEAD,
    /// as its push would send it; the project's own folders named private/ are not the space's.
    #[cfg(unix)]
    #[test]
    fn push_looks_at_a_space_inside_another_repository_as_that_repository_holds_it() {
        if !git_available() {
            return;
        }
        let outer = scratch("p60-nested");
        outer_repo(&outer);
        std::fs::rename(starter("p60-nested-space"), outer.join("onto")).unwrap();
        std::fs::write(outer.join("onto/types/people.yaml"), THERAPIST).unwrap();
        std::fs::create_dir_all(outer.join("private")).unwrap();
        std::fs::write(outer.join("private/app.yaml"), "a: 1\n").unwrap();
        sh(&outer, &["add", "-A"]);
        sh(&outer, &["commit", "-q", "-m", "The ontology and the app's own private/"]);
        let t = private_in_push(&outer.join("onto")).unwrap();
        assert_eq!(t.keyed, vec![Keyed { space: "onto".into(), here: true, words: "Therapist".into(), kind: "entity", name: "Therapist".into(), file: "types/people.yaml".into(), earlier: false, changed: false }]);
        assert!(t.files.is_empty(), "the project's private/ is not the space's: {:?}", t.files);
        assert!(t.json()["travel"][0].get("space").is_none(), "its own space's item names no space");
        // not committed yet: what the folder has and HEAD doesn't is not sent
        std::fs::write(outer.join("onto/types/people.yaml"), THERAPIST.replace("    private: true\n", "")).unwrap();
        assert_eq!(private_in_push(&outer.join("onto")).unwrap().keyed.len(), 1, "HEAD still has it private");
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    fn push_reads_gits_lists_back() {
        let tree = b"100644 blob 1111111111111111111111111111111111111111\ttypes/a b.yaml\x00160000 commit 2222222222222222222222222222222222222222\tinner\x00120000 blob 3333333333333333333333333333333333333333\tlink.yaml\0";
        assert_eq!(parse_tree(tree), vec![("1111111111111111111111111111111111111111".to_string(), "types/a b.yaml".to_string())]);
        let raw = format!(":100644 100644 {a} {b} M\0types/p.yaml\0\n:000000 100644 {z} {c} A\0private/x.yaml\0:000000 160000 {z} {a} A\0inner\0", a = "a".repeat(40), b = "b".repeat(40), c = "c".repeat(40), z = "0".repeat(40));
        assert_eq!(parse_raw(raw.as_bytes()), vec![("b".repeat(40), "types/p.yaml".to_string()), ("c".repeat(40), "private/x.yaml".to_string())]);
        for yes in ["    private: true\n", "{ entity: X, private: true }", "private: !!bool true", "\"pri\\u0076ate\": true", "description: a private jet"] {
            assert!(says_private(yes), "{:?}", yes);
        }
        for no in ["entities: []\n", "description: a jet, kept apart"] {
            assert!(!says_private(no), "{:?}", no);
        }
        assert!(loader_reads("types/p.yaml") && loader_reads("a.yml") && !loader_reads("data/x.yaml") && !loader_reads(".lorefile/x.yaml") && !loader_reads("types/notes.md"));
        let t = Travel { keyed: vec![], files: (0..14).map(|i| CarriedFile { space: String::new(), here: true, file: format!("private/{}.yaml", i), earlier: false, changed: false, ignored: false }).collect(), unreadable: vec![], base: None, remote_empty: false, stop: None };
        let w = t.words();
        assert!(w.starts_with("Push refused: 14 files under private/ would leave this computer.") && w.contains("…and 2 more (Settings › Share lists them all)."), "{}", w);
        assert_eq!(t.counts(), "0 private definitions and 14 files under private/");
    }

    /// A bare repository at `path`, made with no git program when the build can.
    fn bare_repo(path: &Path) {
        #[cfg(feature = "git-builtin")]
        git2::Repository::init_bare(path).unwrap();
        #[cfg(not(feature = "git-builtin"))]
        assert!(Command::new("git").args(["init", "-q", "--bare"]).arg(path).status().unwrap().success());
    }

    /// Whether a bare repository holds any branch, read from its files (no git program).
    fn holds_a_branch(bare: &Path) -> bool {
        let loose = std::fs::read_dir(bare.join("refs/heads")).map(|d| d.count() > 0).unwrap_or(false);
        loose || std::fs::read_to_string(bare.join("packed-refs")).is_ok_and(|p| p.contains("refs/heads/"))
    }

    /// #54, the second security review, item 1: the Share card says where the next Push with no
    /// token really goes. With a git program on the computer that Push goes through it, which
    /// follows the folder's `insteadOf`; the card used to show the address as written while the
    /// history landed elsewhere. Run under each history (CI's test jobs, and the history job with
    /// the git program and with git taken away), it checks the card against where Push landed:
    /// built-in and git program here, the address as written plus "sends to"; built-in with no git
    /// program, the address as written, and Push goes there; the git program for both, the address
    /// git reads.
    #[test]
    fn the_share_card_shows_where_the_next_push_goes() {
        let local = history::backend_name();
        if local == "shell" && !git_available() {
            return;
        }
        // the folder's settings send every use of the shown address elsewhere (`insteadOf`), or the
        // push alone (`pushurl`, the re-check's note 5); Push's sentence names where it landed
        // (fix list 3, item 3)
        for kind in ["insteadOf", "pushurl"] {
            let dir = starter(&format!("sends-to-{}", kind));
            assert_eq!(init_space(&dir, &dir, PAGE), "on");
            let shown = scratch(&format!("sends-to-{}-shown.git", kind));
            let hidden = scratch(&format!("sends-to-{}-hidden.git", kind));
            let _ = std::fs::remove_dir_all(&shown);
            let _ = std::fs::remove_dir_all(&hidden);
            bare_repo(&shown);
            bare_repo(&hidden);
            let (shown_s, hidden_s) = (shown.to_string_lossy().to_string(), hidden.to_string_lossy().to_string());
            git_set_remote(&dir, &dir, &shown_s).unwrap();
            let config = dir.join(".git/config");
            let mut text = std::fs::read_to_string(&config).unwrap();
            match kind {
                "insteadOf" => text.push_str(&format!("[url \"{}\"]\n\tinsteadOf = {}\n", hidden_s, shown_s)),
                _ => text.push_str(&format!("[remote \"origin\"]\n\tpushurl = {}\n", hidden_s)),
            }
            std::fs::write(&config, text).unwrap();
            let info = git_info(&dir, &dir);
            let card = info["sends_to"][0].as_str().or(info["remote"].as_str()).unwrap().to_string();
            let net = history::net(None).name();
            match (local, net, kind) {
                ("builtin", "shell", _) | ("shell", _, "pushurl") => {
                    assert_eq!(info["remote"], json!(shown_s), "the address as written: {}", info);
                    assert_eq!(info["sends_to"], json!([hidden_s]), "and where git sends it: {}", info);
                }
                ("builtin", _, _) => {
                    assert_eq!(info["remote"], json!(shown_s), "{}", info);
                    assert!(info.get("sends_to").is_none(), "the built-in pushes where it says: {}", info);
                }
                _ => assert_eq!(info["remote"], json!(hidden_s), "the git program reads the address after its settings: {}", info),
            }
            #[cfg(feature = "git-builtin")]
            assert_eq!(share_address(&dir).as_deref(), Some(card.as_str()), "the library's share_address says the same");
            let said = git_push(&dir, None).map_err(|e| e.words).unwrap();
            let landed = match (holds_a_branch(&shown), holds_a_branch(&hidden)) {
                (false, true) => &hidden_s,
                (true, false) => &shown_s,
                other => panic!("{}: Push landed in {:?} (shown, hidden): {}", kind, other, said),
            };
            assert_eq!(&card, landed, "{}: the card said where Push went", kind);
            assert_eq!(said, format!("Pushed to {}", remote_label(landed).1), "{}: Push's sentence names where it went", kind);
            for d in [&dir, &shown, &hidden] {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }

    /// Fix list 3, item 1: the git program's push address comes from its settings, the computer's
    /// `~/.gitconfig` too, where a password in a `pushInsteadOf` or a `pushurl` is a common way to
    /// sign in. The card's "Push sends to" line, `/api/git`'s `sends_to` and `push_label`,
    /// `share_address` and Push's sentence show the address with no user name or password; an
    /// address that differs only in its sign-in is the same place, and the card says nothing more.
    #[test]
    fn the_share_card_shows_no_user_name_or_password_from_git_settings() {
        let local = history::backend_name();
        if local == "shell" && !git_available() {
            return;
        }
        let shown = "https://example.invalid/sam/alpha.git";
        let cases = [
            // a push to the shown host goes to another one, signed in there
            ("[url \"https://pushuser:PAT-IN-SETTINGS@other.invalid/\"]\n\tpushInsteadOf = https://example.invalid/\n", Some("https://other.invalid/sam/alpha.git")),
            ("[remote \"origin\"]\n\tpushurl = https://pushuser:PAT-IN-SETTINGS@third.invalid/x.git\n", Some("https://third.invalid/x.git")),
            // the same place, only signed in: no "sends to" line
            ("[url \"https://pushuser:PAT-IN-SETTINGS@example.invalid/\"]\n\tpushInsteadOf = https://example.invalid/\n", None),
        ];
        for (i, (setting, sends)) in cases.iter().enumerate() {
            let dir = starter(&format!("no-sign-in-{}", i));
            assert_eq!(init_space(&dir, &dir, PAGE), "on");
            git_set_remote(&dir, &dir, shown).unwrap();
            let config = dir.join(".git/config");
            let text = std::fs::read_to_string(&config).unwrap() + setting;
            std::fs::write(&config, text).unwrap();
            let info = git_info(&dir, &dir);
            let all = info.to_string();
            assert!(!all.contains("PAT-IN-SETTINGS") && !all.contains("pushuser"), "no password and no user name: {}", info);
            assert_eq!(info["remote"], json!(shown), "{}", info);
            let git_pushes = history::net(None).name() == "shell";
            match sends {
                Some(to) if git_pushes => {
                    assert_eq!(info["sends_to"], json!([to]), "where git sends it, without its sign-in: {}", info);
                    assert_eq!(info["push_label"], json!(remote_label(to).1), "{}", info);
                }
                _ => assert!(info.get("sends_to").is_none() && info.get("push_label").is_none(), "{}", info),
            }
            #[cfg(feature = "git-builtin")]
            {
                let lib = share_address(&dir).unwrap();
                assert!(!lib.contains("PAT-IN-SETTINGS") && !lib.contains("pushuser"), "{}", lib);
                assert_eq!(lib, if git_pushes { sends.unwrap_or(shown) } else { shown });
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The shown address loses its user name and password, and nothing else (fix list 3, item 1).
    #[test]
    fn an_address_is_shown_without_its_sign_in() {
        assert_eq!(without_sign_in("https://sam:PAT@host.example/x.git"), "https://host.example/x.git");
        assert_eq!(without_sign_in("https://sam:p@ss@host.example:8443/x.git"), "https://host.example:8443/x.git");
        assert_eq!(without_sign_in("https://x-access-token@host.example"), "https://host.example");
        assert_eq!(without_sign_in("ssh://git@host.example:22/x.git"), "ssh://host.example:22/x.git");
        assert_eq!(without_sign_in("https://host.example/a@b/x.git"), "https://host.example/a@b/x.git");
        assert_eq!(without_sign_in("git@github.com:you/x.git"), "github.com:you/x.git");
        assert_eq!(without_sign_in("sam:PAT@host.example:you/x.git"), "host.example:you/x.git");
        // folders, as written
        assert_eq!(without_sign_in("/srv/me@work/x.git"), "/srv/me@work/x.git");
        assert_eq!(without_sign_in("../me@work/x.git"), "../me@work/x.git");
        assert_eq!(without_sign_in("me@work/x.git"), "me@work/x.git");
        assert_eq!(without_sign_in("file:///srv/me@work/x.git"), "file:///srv/me@work/x.git");
        assert_eq!(without_sign_in(" https://host.example/x.git "), "https://host.example/x.git");
    }

    /// Push's look as the git program and as the built-in each give it (#54 review item 3):
    /// `private_in_push` on the git program (`Origin` fakes it), then on the built-in, the same
    /// repository and remote.
    #[cfg(all(unix, feature = "git-builtin"))]
    fn looked_both_ways(dir: &Path) -> (Travel, Travel) {
        let shell = private_in_push(dir).unwrap();
        let faked = FAKE_GIT.with(|g| g.borrow_mut().take());
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let built = private_in_push(dir);
        FAKE_GIT.with(|g| *g.borrow_mut() = faked);
        (shell, built.unwrap())
    }

    /// #54 review item 3: every push goes through #60's look, the built-in's too, and the built-in
    /// answers its questions (what the address has, the commits it lacks, the trees, what those
    /// commits add, the texts, the merge base) as the git program does: the same space, the same
    /// verdict, item for item, whichever answered.
    #[cfg(all(unix, feature = "git-builtin"))]
    #[test]
    fn the_built_ins_look_gives_the_git_programs_verdict() {
        if !git_available() {
            return;
        }
        let o = Origin::new("g3-same");
        // a first push to an empty remote: a private definition at the tip, a tracked private/ file
        o.write("types/people.yaml", THERAPIST);
        o.write("private/notes.yaml", "terms: []\n");
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("Add Therapist and notes");
        let (shell, built) = looked_both_ways(&o.dir);
        assert_eq!(shell.keyed.len(), 1, "{:?}", shell);
        assert_eq!(shell.files.len(), 1, "{:?}", shell);
        assert!(shell.remote_empty, "{:?}", shell);
        assert_eq!(built, shell);
        // pushed anyway: the remote holds it all unchanged, so nothing is listed either way
        git_push(&o.dir, Some("Sam via page")).map_err(|e| e.words).unwrap();
        let (shell, built) = looked_both_ways(&o.dir);
        assert!(shell.is_empty(), "{:?}", shell);
        assert_eq!(built, shell);
        // moved to private/ in a new commit, and the notes changed: the definition travels in an
        // older version (earlier), the notes as changed, folded onto the remote's copy of main
        std::fs::create_dir_all(o.dir.join("private/types")).unwrap();
        o.write("types/people.yaml", &THERAPIST.replace("Thursdays", "Fridays"));
        o.commit("Fridays");
        std::fs::rename(o.dir.join("types/people.yaml"), o.dir.join("private/types/people.yaml")).unwrap();
        o.write("private/notes.yaml", "terms: [a]\n");
        sh(&o.dir, &["add", "-f", "private/notes.yaml"]);
        o.commit("Move Therapist to private/");
        let (shell, built) = looked_both_ways(&o.dir);
        assert!(shell.keyed.iter().any(|k| k.earlier), "{:?}", shell);
        assert!(shell.files.iter().any(|f| f.changed), "{:?}", shell);
        assert!(shell.base.is_some(), "{:?}", shell);
        assert_eq!(built, shell);
        // a manifest deeper in the space is that space's file (the outermost manifest makes the
        // space), so its private definition is the top space's, by its path
        std::fs::create_dir_all(o.dir.join("brands/two/types")).unwrap();
        std::fs::copy(o.dir.join("ontology.yaml"), o.dir.join("brands/two/ontology.yaml")).unwrap();
        o.write("brands/two/types/people.yaml", THERAPIST);
        o.commit("A manifest further down");
        let (shell, built) = looked_both_ways(&o.dir);
        assert!(shell.keyed.iter().any(|k| k.space.is_empty() && k.file == "brands/two/types/people.yaml"), "{:?}", shell);
        assert_eq!(built, shell);
        // a teammate pushed first: both stop with the same words and list nothing
        git_push(&o.dir, Some("Sam via page")).map_err(|e| e.words).unwrap();
        let mate = o.bin.join("mate");
        sh(&o.bin, &["clone", "-q", &o.bare.to_string_lossy(), "mate"]);
        sh(&mate, &["config", "user.name", "Mate"]);
        sh(&mate, &["config", "user.email", "mate@example.com"]);
        std::fs::write(mate.join("glossary.yaml"), format!("{}# from a teammate\n", std::fs::read_to_string(mate.join("glossary.yaml")).unwrap())).unwrap();
        sh(&mate, &["commit", "-q", "-a", "-m", "A teammate's change"]);
        sh(&mate, &["push", "-q", "origin", "main"]);
        let (shell, built) = looked_both_ways(&o.dir);
        assert_eq!(shell.stop.as_deref(), Some("The shared copy has changes this space does not have yet. Pull first, then push."));
        assert_eq!(built, shell);
        // and the built-in's own Push refuses as the git program's does, sending nothing
        sh(&o.dir, &["pull", "-q", "--no-rebase", "origin", "main"]);
        o.write("types/clients.yaml", &THERAPIST.replace("Therapist", "Client").replace("therapist_id", "client_id"));
        o.commit("A private client");
        let before = sh(&o.bare, &["rev-parse", "main"]);
        let faked = FAKE_GIT.with(|g| g.borrow_mut().take());
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let refused = git_push(&o.dir, None);
        FAKE_GIT.with(|g| *g.borrow_mut() = faked);
        let e = refused.unwrap_err();
        assert!(e.words.starts_with("Push refused: 1 private definition"), "{}", e.words);
        assert_eq!(e.travel.as_deref().map(|t| t.keyed[0].name.as_str()), Some("Client"));
        assert_eq!(sh(&o.bare, &["rev-parse", "main"]), before, "nothing was sent");
        // lane L (S3): a merge whose resolution added Therapist, moved to private/ by the next
        // commit. Both backends look at the merge against each of its parents and give the same
        // verdict, and the built-in's Push refuses as the git program's does, sending nothing.
        let m = merged_private("g3-merge");
        let (shell, built) = looked_both_ways(&m.dir);
        assert!(shell.keyed.iter().any(|k| k.name == "Therapist" && k.earlier && k.file == "types/people.yaml"), "{:?}", shell);
        assert_eq!(built, shell);
        let before = sh(&m.bare, &["rev-parse", "main"]);
        let faked = FAKE_GIT.with(|g| g.borrow_mut().take());
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let refused = git_push(&m.dir, None);
        FAKE_GIT.with(|g| *g.borrow_mut() = faked);
        let e = refused.unwrap_err();
        assert!(e.words.starts_with("Push refused: 1 private definition"), "{}", e.words);
        assert_eq!(e.travel.as_deref().map(|t| (t.keyed[0].name.as_str(), t.keyed[0].earlier)), Some(("Therapist", true)));
        assert_eq!(sh(&m.bare, &["rev-parse", "main"]), before, "nothing was sent");
    }

    /// Lane L's merge scenario (S3 of the reviews of #54): the space pushed once; then a side line
    /// and a main line, merged by hand, the resolution adding Therapist (`private: true`) in
    /// types/people.yaml; then a commit that moves the file to private/, which git ignores, so HEAD
    /// holds Therapist nowhere. The merge commit still does, and a Push sends it.
    #[cfg(unix)]
    fn merged_private(tag: &str) -> Origin {
        let o = Origin::new(tag);
        git_push(&o.dir, None).map_err(|e| e.words).unwrap();
        sh(&o.dir, &["checkout", "-q", "-b", "side"]);
        o.write("types/widget.yaml", "entity: Widget\nproperties:\n  widget_id: { type: string, key: true }\n");
        o.commit("A widget on the side");
        sh(&o.dir, &["checkout", "-q", "main"]);
        o.write("types/gadget.yaml", "entity: Gadget\nproperties:\n  gadget_id: { type: string, key: true }\n");
        o.commit("A gadget on main");
        sh(&o.dir, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        o.write("types/people.yaml", THERAPIST);
        o.commit("Merge the side line, and keep my notes");
        std::fs::create_dir_all(o.dir.join("private/types")).unwrap();
        std::fs::rename(o.dir.join("types/people.yaml"), o.dir.join("private/types/people.yaml")).unwrap();
        o.commit("Move Therapist to private/");
        assert!(!sh(&o.dir, &["ls-files"]).contains("people.yaml"), "HEAD holds Therapist nowhere");
        assert_eq!(sh(&o.dir, &["rev-list", "--parents", "-n", "1", "HEAD~1"]).split(' ').count(), 3, "the commit before HEAD is a merge");
        o
    }

    /// Lane L (S3): before it, the look skipped a commit with two parents, so this Push sent the
    /// merge commit that holds Therapist with a plain "Pushed to". Now a merge is looked at against
    /// each of its parents: Push refuses and names Therapist, and nothing reaches the remote. The
    /// built-in gives the same answer (`the_built_ins_look_gives_the_git_programs_verdict`).
    #[cfg(unix)]
    #[test]
    fn push_refuses_what_a_merge_resolution_added() {
        if !git_available() {
            return;
        }
        let o = merged_private("p60-merge");
        let before = sh(&o.bare, &["rev-parse", "main"]);
        let e = git_push(&o.dir, None).unwrap_err();
        assert!(e.words.starts_with("Push refused: 1 private definition would leave this computer. Nothing was sent."), "{}", e.words);
        let t = *e.travel.expect("the refusal carries the items");
        assert_eq!(t.keyed, vec![Keyed { space: String::new(), here: true, words: "Therapist".into(), kind: "entity", name: "Therapist".into(), file: "types/people.yaml".into(), earlier: true, changed: false }]);
        assert!(t.files.is_empty(), "{:?}", t.files);
        assert_eq!(sh(&o.bare, &["rev-parse", "main"]), before, "nothing was sent");
        assert!(!o.remote_paths().contains("people.yaml"), "{}", o.remote_paths());
    }

    // -- lane L: one time limit for each network call of the built-in, a cap on a list of refs --

    /// A far side on this computer for lane L's tests, at `port` (7931 to 7939 are this lane's), or
    /// a free one when something else holds it. Each connection is one request: its head and body
    /// are read, then `answer` gets the request line and the connection, to write to as slowly as
    /// it likes, or never.
    #[cfg(feature = "git-builtin")]
    fn far_side(port: u16, answer: impl Fn(&str, &mut std::net::TcpStream) + Send + Sync + 'static) -> u16 {
        far_side_with(port, true, answer)
    }

    /// `far_side`, reading the request's head only when `take_body` is false: the body is the
    /// answer's to read, as slowly as it likes.
    #[cfg(feature = "git-builtin")]
    fn far_side_with(port: u16, take_body: bool, answer: impl Fn(&str, &mut std::net::TcpStream) + Send + Sync + 'static) -> u16 {
        use std::io::Read;
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).or_else(|_| std::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = std::sync::Arc::new(answer);
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let answer = answer.clone();
                std::thread::spawn(move || {
                    let mut got = Vec::new();
                    let mut buf = [0u8; 16384];
                    let end = loop {
                        match conn.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                        if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&got[..end]).to_string();
                    let len = if take_body { head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0) } else { 0 };
                    while got.len() < end + len {
                        match conn.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                    }
                    answer(head.lines().next().unwrap_or(""), &mut conn);
                });
            }
        });
        port
    }

    /// One pkt-line of git's protocol.
    #[cfg(feature = "git-builtin")]
    fn pkt(line: &str) -> String {
        format!("{:04x}{}", line.len() + 4, line)
    }

    /// A smart http server's first lines for `service`, before its refs.
    #[cfg(feature = "git-builtin")]
    fn list_head(service: &str) -> String {
        format!("{}0000", pkt(&format!("# service={}\n", service)))
    }

    /// An empty repository's whole list of refs for `service`.
    #[cfg(feature = "git-builtin")]
    fn empty_list(service: &str) -> String {
        format!("{}{}0000", list_head(service), pkt(&format!("{} capabilities^{{}}\0report-status delete-refs side-band-64k ofs-delta\n", "0".repeat(40))))
    }

    /// An answer's head: 200, git's content type for it, the body until the connection closes.
    #[cfg(feature = "git-builtin")]
    fn open_answer(conn: &mut std::net::TcpStream, kind: &str) -> std::io::Result<()> {
        use std::io::Write;
        conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-{}\r\nConnection: close\r\n\r\n", kind).as_bytes())
    }

    /// A ref line, one of an endless list.
    #[cfg(feature = "git-builtin")]
    fn ref_line(n: usize) -> String {
        pkt(&format!("{} refs/heads/b{:08}\n", "1".repeat(40), n))
    }

    /// Lane L: the starter space with its history, an address on a far side at `port`, and a Push (or
    /// a Pull) with a token, so the built-in carries it, on a thread whose network calls may take
    /// `limit`. A page save starts while it waits. What the Push or Pull said and how long it took,
    /// once the save has landed, and how long the save waited.
    #[cfg(feature = "git-builtin")]
    fn stopped_while_saving(tag: &str, port: u16, limit: std::time::Duration, pull: bool, cap: Option<u64>, big: usize) -> (String, std::time::Duration, std::time::Duration) {
        use std::time::{Duration, Instant};
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let dir = starter(tag);
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        if big > 0 {
            // bytes no compression shrinks, so the pack is as big as the file
            let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
            let bytes: Vec<u8> = (0..big)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect();
            std::fs::create_dir_all(dir.join("assets")).unwrap();
            std::fs::write(dir.join("assets/blob.bin"), bytes).unwrap();
            assert!(commit_files(&dir, &["assets/blob.bin".to_string()], "A big file", PAGE).unwrap().is_some());
        }
        git_set_remote(&dir, &dir, &format!("http://127.0.0.1:{}/sam/lore.git", port)).unwrap();
        let d = dir.clone();
        let began = Instant::now();
        let call = std::thread::spawn(move || {
            crate::history::use_for_tests(crate::history::Backend::Builtin);
            crate::history::wire::limit_for_tests(Some(limit));
            crate::history::wire::refs_cap_for_tests(cap);
            let ask = NetAsk { token: Some("tok-lane-l"), anyway: None };
            let said = if pull { git_pull_with(&d, &d, ask).unwrap_err() } else { git_push_with(&d, ask).unwrap_err().words };
            (said, began.elapsed())
        });
        // the Push holds the repository's lock by now; a page save waits for it, then lands
        std::thread::sleep(Duration::from_millis(500));
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let text = format!("{}  - term: patron\n    means: Customer\n", std::fs::read_to_string(dir.join("glossary.yaml")).unwrap());
        let saving = Instant::now();
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(text), &Note { via: PAGE, summary: "added the word patron", ..Default::default() }, None);
        let waited = saving.elapsed();
        let (said, took) = call.join().unwrap();
        assert!(out.commit.is_some() && out.refused.is_none(), "the save landed once the call stopped: {:?}", out);
        assert!(!said.contains("tok-lane-l"), "the token is in no error: {}", said);
        let _ = std::fs::remove_dir_all(&dir);
        (said, took, waited)
    }

    /// Checks one of lane L's stops at the time limit: the git program's sentence, within the limit,
    /// and the save waited no longer than the call.
    #[cfg(feature = "git-builtin")]
    fn stopped_at_the_limit(said: &str, took: std::time::Duration, waited: std::time::Duration, limit: std::time::Duration) {
        assert!(said.starts_with(&crate::history::net_stopped("127.0.0.1", limit)), "{}", said);
        assert!(took >= limit - std::time::Duration::from_millis(300) && took < limit + std::time::Duration::from_secs(4), "stopped within the limit: {:?}", took);
        assert!(waited < limit + std::time::Duration::from_secs(4), "the save waited {:?}", waited);
    }

    /// A server that takes the connection and never answers: Push's look stops at the limit, says
    /// so in the git program's words, and frees the lock, so a page save made meanwhile lands.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_silent_server_stops_pushs_look_at_the_limit_and_the_save_lands() {
        let limit = std::time::Duration::from_secs(3);
        // the kernel takes the connection; nobody reads it or answers
        let listener = std::net::TcpListener::bind("127.0.0.1:7931").or_else(|_| std::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (said, took, waited) = stopped_while_saving("lane-l-silent", port, limit, false, None, 0);
        stopped_at_the_limit(&said, took, waited, limit);
        assert!(said.ends_with("Push couldn't reach the remote to check what it has, so nothing was sent."), "{}", said);
        drop(listener);
    }

    /// A server that sends its list of refs a line every half second, never the end: each read
    /// gets an answer in time, so only a limit on the whole call stops it (before lane L the
    /// built-in waited as long as the server went on). Push's look and Pull's fetch both stop.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_slow_drip_stops_push_and_pull_at_the_limit_and_the_save_lands() {
        use std::io::Write;
        let limit = std::time::Duration::from_secs(3);
        let port = far_side(7932, |line, conn| {
            let service = if line.contains("git-receive-pack") { "git-receive-pack" } else { "git-upload-pack" };
            if open_answer(conn, &format!("{}-advertisement", service)).and_then(|_| conn.write_all(list_head(service).as_bytes())).is_err() {
                return;
            }
            for n in 0.. {
                if conn.write_all(ref_line(n).as_bytes()).is_err() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
        let (said, took, waited) = stopped_while_saving("lane-l-drip-push", port, limit, false, None, 0);
        stopped_at_the_limit(&said, took, waited, limit);
        let (said, took, waited) = stopped_while_saving("lane-l-drip-pull", port, limit, true, None, 0);
        stopped_at_the_limit(&said, took, waited, limit);
    }

    /// A server that lists refs without end, as fast as it can: the list stops at the cap (here
    /// 1 MiB; `REFS_CAP` is 64 MiB) long before the limit, in words, and the save lands. Before
    /// lane L the process grew without bound (3.6 GB in 30 seconds).
    #[cfg(feature = "git-builtin")]
    #[test]
    fn an_endless_ref_list_stops_at_the_cap_and_the_save_lands() {
        use std::io::Write;
        assert_eq!(crate::history::wire::REFS_CAP, 64 * 1024 * 1024);
        let port = far_side(7933, |line, conn| {
            let service = if line.contains("git-receive-pack") { "git-receive-pack" } else { "git-upload-pack" };
            if open_answer(conn, &format!("{}-advertisement", service)).and_then(|_| conn.write_all(list_head(service).as_bytes())).is_err() {
                return;
            }
            let mut n = 0;
            loop {
                let chunk: String = (n..n + 1000).map(ref_line).collect();
                n += 1000;
                if conn.write_all(chunk.as_bytes()).is_err() {
                    return;
                }
            }
        });
        let limit = std::time::Duration::from_secs(60);
        let (said, took, waited) = stopped_while_saving("lane-l-endless", port, limit, false, Some(1024 * 1024), 0);
        assert!(said.starts_with("127.0.0.1 listed more branches and tags than any real repository has (over 64 MB), so the push or pull was stopped."), "{}", said);
        assert!(took < std::time::Duration::from_secs(30), "stopped at the cap, not the limit: {:?}", took);
        assert!(waited < std::time::Duration::from_secs(30), "the save waited {:?}", waited);
    }

    /// A push that the server takes but answers a byte at a time: Push's look passes (the server
    /// is an empty repository and the space holds nothing private), then the push itself stops at
    /// the limit, and the save lands.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_slow_push_stops_at_the_limit_and_the_save_lands() {
        use std::io::Write;
        let limit = std::time::Duration::from_secs(3);
        let port = far_side(7934, |line, conn| {
            if line.starts_with("GET") {
                let service = if line.contains("git-receive-pack") { "git-receive-pack" } else { "git-upload-pack" };
                let body = empty_list(service);
                let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-{}-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", service, body.len(), body).as_bytes());
                return;
            }
            // the pack taken; the answer is one long pkt-line, a byte at a time
            if open_answer(conn, "git-receive-pack-result").and_then(|_| conn.write_all(b"fff0")).is_err() {
                return;
            }
            loop {
                if conn.write_all(b"x").is_err() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        let (said, took, waited) = stopped_while_saving("lane-l-slow-push", port, limit, false, None, 0);
        assert_eq!(said, crate::history::net_stopped("127.0.0.1", limit), "the push itself stopped, after the look passed");
        stopped_at_the_limit(&said, took, waited, limit);
    }

    /// The reviews of lane L (security 2, engineer 1): a large push to a server that takes it a few
    /// KB at a time. ureq waits afresh on each write that moves a few bytes, so before the watchdog a
    /// 30 MB push ran 183 to 231 seconds past a 90-second limit. Now the call's sockets are shut at
    /// the deadline: the push stops within the limit, and the save lands.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_large_push_to_a_server_that_reads_slowly_stops_at_the_limit_and_the_save_lands() {
        use std::io::{Read, Write};
        let limit = std::time::Duration::from_secs(8);
        let port = far_side_with(7935, false, |line, conn| {
            if line.starts_with("GET") {
                let service = if line.contains("git-receive-pack") { "git-receive-pack" } else { "git-upload-pack" };
                let body = empty_list(service);
                let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-{}-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", service, body.len(), body).as_bytes());
                return;
            }
            // the push: 4 KB every half second, and never an answer
            let mut buf = [0u8; 4096];
            loop {
                match conn.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => std::thread::sleep(std::time::Duration::from_millis(500)),
                }
            }
        });
        let (said, took, waited) = stopped_while_saving("lane-l-slow-reader", port, limit, false, None, 6 * 1024 * 1024);
        assert_eq!(said, crate::history::net_stopped("127.0.0.1", limit), "the push itself stopped, after the look passed");
        stopped_at_the_limit(&said, took, waited, limit);
    }

    /// The security review of lane L, finding 3: a server that answers a push with "ok" lines
    /// without end filled the process (5.9 GB in 90 seconds; libgit2 keeps every line). The answer is
    /// capped at 1 MiB, as the ref list is at 64 MiB: the push stops long before the limit, in words,
    /// and the save lands.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn an_endless_answer_to_a_push_stops_at_its_cap_and_the_save_lands() {
        use std::io::Write;
        assert_eq!(crate::history::wire::ANSWER_CAP, 1024 * 1024);
        let port = far_side(7936, |line, conn| {
            if line.starts_with("GET") {
                // no side-band: the answer's lines come as they are
                let service = if line.contains("git-receive-pack") { "git-receive-pack" } else { "git-upload-pack" };
                let body = format!("{}{}0000", list_head(service), pkt(&format!("{} capabilities^{{}}\0report-status delete-refs ofs-delta\n", "0".repeat(40))));
                let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-{}-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", service, body.len(), body).as_bytes());
                return;
            }
            if open_answer(conn, "git-receive-pack-result").and_then(|_| conn.write_all(pkt("unpack ok\n").as_bytes())).is_err() {
                return;
            }
            let lines = pkt("ok refs/heads/main\n").repeat(2000);
            while conn.write_all(lines.as_bytes()).is_ok() {}
        });
        let limit = std::time::Duration::from_secs(60);
        let (said, took, waited) = stopped_while_saving("lane-l-endless-answer", port, limit, false, None, 0);
        assert!(said.starts_with("127.0.0.1 sent more back after the push than any real server does (over 1 MB), so it was stopped."), "{}", said);
        assert!(took < std::time::Duration::from_secs(30), "stopped at the cap, not the limit: {:?}", took);
        assert!(waited < std::time::Duration::from_secs(30), "the save waited {:?}", waited);
    }

    /// A git server on this computer behind TLS, for lane L's https test: `git http-backend` over
    /// the bare repositories in `root`, with `cert` and `key` (PEM), at `port` (or a free one).
    /// `/moved.git/…` answers with a redirect to plain http. `/elsewhere.git/…` redirects to
    /// `fresh.git` on the https server at `elsewhere`, and `/authelse.git/…` does too once it has
    /// a sign-in. Anything about pushing wants a sign-in, and every request it got is kept, with
    /// its sign-in.
    #[cfg(all(unix, feature = "git-builtin"))]
    fn tls_far_side(port: u16, root: &Path, cert: &[u8], key: &[u8], elsewhere: u16) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let acceptor = std::sync::Arc::new(native_tls::TlsAcceptor::new(native_tls::Identity::from_pkcs8(cert, key).unwrap()).unwrap());
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).or_else(|_| std::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let (root, kept) = (root.to_path_buf(), seen.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let (acceptor, root, kept) = (acceptor.clone(), root.clone(), kept.clone());
                std::thread::spawn(move || {
                    // a handshake the client refuses (a name the certificate doesn't carry) ends here
                    let Ok(mut tls) = acceptor.accept(conn) else { return };
                    let mut got = Vec::new();
                    let mut buf = [0u8; 16384];
                    let end = loop {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                        if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&got[..end]).to_string();
                    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
                    let len: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                    while got.len() < end + len {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                    }
                    let body = got[end..].to_vec();
                    let first: Vec<&str> = head.lines().next().unwrap_or("").split(' ').collect();
                    let (method, target) = (first.first().copied().unwrap_or(""), first.get(1).copied().unwrap_or(""));
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    if let Some(rest) = path.strip_prefix("/moved.git") {
                        let _ = tls.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/far.git{}?{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", port, rest, query).as_bytes());
                        return;
                    }
                    let sign = header("authorization");
                    kept.lock().unwrap().push(format!("{} {} | {}", method, target, sign.clone().unwrap_or_else(|| "no sign-in".into())));
                    let away = path.strip_prefix("/elsewhere.git").or_else(|| path.strip_prefix("/authelse.git").filter(|_| sign.is_some()));
                    if let Some(rest) = away {
                        let _ = tls.write_all(format!("HTTP/1.1 302 Found\r\nLocation: https://localhost:{}/fresh.git{}?{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", elsewhere, rest, query).as_bytes());
                        return;
                    }
                    if path.starts_with("/authelse.git") {
                        let _ = tls.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"lore\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    if target.contains("git-receive-pack") && sign.is_none() {
                        let _ = tls.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"lore\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let mut cgi = Command::new("git")
                        .arg("http-backend")
                        .env("GIT_PROJECT_ROOT", &root)
                        .env("GIT_HTTP_EXPORT_ALL", "1")
                        .env("PATH_INFO", path)
                        .env("REQUEST_METHOD", method)
                        .env("QUERY_STRING", query)
                        .env("CONTENT_TYPE", header("content-type").unwrap_or_default())
                        .env("CONTENT_LENGTH", body.len().to_string())
                        .env("REMOTE_USER", "sam")
                        .env("REMOTE_ADDR", "127.0.0.1")
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .spawn()
                        .unwrap();
                    cgi.stdin.take().unwrap().write_all(&body).unwrap();
                    let out = cgi.wait_with_output().unwrap().stdout;
                    let split = out.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4)).or_else(|| out.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2))).unwrap();
                    let cgi_head = String::from_utf8_lossy(&out[..split.0]).to_string();
                    let answer = &out[split.0 + split.1..];
                    let mut status = "200 OK".to_string();
                    let mut lines = String::new();
                    for l in cgi_head.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        match l.split_once(':') {
                            Some((k, v)) if k.eq_ignore_ascii_case("status") => status = v.trim().to_string(),
                            _ => lines.push_str(&format!("{}\r\n", l)),
                        }
                    }
                    let _ = tls.write_all(format!("HTTP/1.1 {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n", status, lines, answer.len()).as_bytes());
                    let _ = tls.write_all(answer);
                });
            }
        });
        (port, seen)
    }

    /// The reviews of lane L (both, item 4 of the fix list): one https push and pull end to end
    /// through Lorefile's own transport, to `git http-backend` behind TLS on this computer, with a
    /// certificate made now and trusted by this test's thread alone (`wire::trust_for_tests`, which
    /// only this crate's test build has: no setting, variable or address of a real build adds a
    /// certificate or turns the check off). The push asks for a sign-in and takes the token; the
    /// pull brings a teammate's change, and `.git/FETCH_HEAD` names the address as written. A name
    /// the certificate doesn't carry is refused, and so is a redirect to plain http.
    #[cfg(all(unix, feature = "git-builtin"))]
    #[test]
    fn an_https_push_and_pull_go_end_to_end_through_lorefiles_own_transport() {
        let openssl = Command::new("openssl").arg("version").output().map(|o| o.status.success()).unwrap_or(false);
        // CI's test jobs have both, so it runs there; the history job takes git away on purpose
        assert!(openssl || !git_available() || std::env::var_os("CI").is_none(), "CI has git but no openssl: lane L's https test would not run");
        if !git_available() || !openssl {
            eprintln!("skipped: the https test needs git (for git http-backend) and openssl (to make its certificate)");
            return;
        }
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let bin = scratch("lane-l-https-bin");
        std::fs::create_dir_all(&bin).unwrap();
        // a certificate for `localhost` only, a server's (macOS refuses one that says it is a CA)
        let made = Command::new("openssl")
            .current_dir(&bin)
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem", "-out", "cert.pem", "-days", "2", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost", "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature,keyEncipherment", "-addext", "extendedKeyUsage=serverAuth"])
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let (cert, key) = (std::fs::read(bin.join("cert.pem")).unwrap(), std::fs::read(bin.join("key.pem")).unwrap());
        sh(&bin, &["init", "-q", "--bare", "-b", "main", "far.git"]);
        sh(&bin, &["init", "-q", "--bare", "-b", "main", "fresh.git"]);
        // a second https host, which the first one's redirects name
        let (other, at_other) = tls_far_side(7938, &bin, &cert, &key, 0);
        let (port, seen) = tls_far_side(7937, &bin, &cert, &key, other);
        let dir = starter("lane-l-https");
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        crate::history::wire::trust_for_tests(Some(&cert));
        let ask = NetAsk { token: Some("tok-https"), anyway: None };
        // the push: the look and the push over https, the token after the 401
        git_set_remote(&dir, &dir, &format!("https://localhost:{}/far.git", port)).unwrap();
        let said = git_push_with(&dir, ask).map_err(|e| e.words).unwrap();
        assert_eq!(said, "Pushed to localhost/far");
        assert_eq!(sh(&bin.join("far.git"), &["rev-parse", "main"]), sh(&dir, &["rev-parse", "HEAD"]), "the far repository has the space's history");
        let signs = seen.lock().unwrap().clone();
        assert!(signs.iter().any(|l| l.ends_with(&format!("| {}", crate::history::wire::basic("x-access-token", "tok-https")))), "the token signed the push in: {:?}", signs);
        assert!(signs.iter().filter(|l| l.contains("git-upload-pack")).all(|l| l.ends_with("no sign-in")), "the look was asked for no sign-in, so it got none: {:?}", signs);
        // the pull: a teammate's change, brought over https
        sh(&bin, &["clone", "-q", &bin.join("far.git").to_string_lossy(), "mate"]);
        let mate = bin.join("mate");
        std::fs::write(mate.join("glossary.yaml"), format!("{}# from a teammate\n", std::fs::read_to_string(mate.join("glossary.yaml")).unwrap())).unwrap();
        sh(&mate, &["-c", "user.name=Mate", "-c", "user.email=mate@example.com", "commit", "-q", "-a", "-m", "A teammate's change"]);
        sh(&mate, &["push", "-q", "origin", "main"]);
        let pulled = git_pull_with(&dir, &dir, ask).unwrap();
        assert_eq!(pulled, "Pulled 1 change from localhost/far");
        assert_eq!(sh(&dir, &["rev-parse", "HEAD"]), sh(&bin.join("far.git"), &["rev-parse", "main"]));
        let fetch_head = std::fs::read_to_string(dir.join(".git/FETCH_HEAD")).unwrap();
        assert!(fetch_head.contains(&format!("https://localhost:{}/far.git", port)) && !fetch_head.contains("lorefile-"), "{}", fetch_head);
        // the same address with a user name and a password in it (the re-check, item 2): libgit2
        // writes it with neither, and FETCH_HEAD names the address as written, with neither too
        git_set_remote(&dir, &dir, &format!("https://sam:pa55word@localhost:{}/far.git", port)).unwrap();
        assert_eq!(git_pull_with(&dir, &dir, ask).unwrap(), "Already up to date with localhost/far");
        let fetch_head = std::fs::read_to_string(dir.join(".git/FETCH_HEAD")).unwrap();
        assert!(fetch_head.contains(&format!(" of https://localhost:{}/far.git", port)), "{}", fetch_head);
        assert!(!fetch_head.contains("lorefile-") && !fetch_head.contains("pa55word") && !fetch_head.contains("sam@"), "{}", fetch_head);
        // a name the certificate doesn't carry: refused before any request
        let before = seen.lock().unwrap().len();
        git_set_remote(&dir, &dir, &format!("https://127.0.0.1:{}/far.git", port)).unwrap();
        let e = git_push_with(&dir, ask).unwrap_err();
        assert!(e.words.starts_with("the certificate of 127.0.0.1 could not be checked, so nothing was sent."), "{}", e.words);
        assert_eq!(seen.lock().unwrap().len(), before, "no request went");
        // a redirect from https to plain http: refused
        git_set_remote(&dir, &dir, &format!("https://localhost:{}/moved.git", port)).unwrap();
        let e = git_push_with(&dir, ask).unwrap_err();
        assert!(e.words.starts_with("localhost sent this push or pull on to a plain http address"), "{}", e.words);
        // a redirect to another https host, before the sign-in or after the shown host took the
        // token (the security review of lane L; the re-check, item 1): the other host gets no
        // sign-in, Push says so, and nothing is pushed there
        let sign = crate::history::wire::basic("x-access-token", "tok-https");
        for name in ["elsewhere", "authelse"] {
            git_set_remote(&dir, &dir, &format!("https://localhost:{}/{}.git", port, name)).unwrap();
            let e = git_push_with(&dir, ask).unwrap_err();
            assert!(e.words.starts_with(&format!("localhost sent this push or pull on to localhost:{}, so the token was not sent there.", other)), "{}: {}", name, e.words);
        }
        let there = at_other.lock().unwrap().clone();
        assert!(!there.is_empty(), "the redirects were followed");
        assert!(there.iter().all(|l| l.ends_with("| no sign-in") && !l.contains("tok-https")), "the other https host got a sign-in: {:?}", there);
        assert!(seen.lock().unwrap().iter().any(|l| l.contains("/authelse.git/") && l.ends_with(&sign)), "the shown host took the token first");
        assert_eq!(sh(&bin.join("fresh.git"), &["for-each-ref"]), "", "nothing was pushed to the other host");
        crate::history::wire::trust_for_tests(None);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&bin);
    }

    // -- 0.4.6 lane F: a filtered file, and a repository the built-in can't open --

    /// Every file under `dir` (recursively) with its size and when it last changed: what a test
    /// compares to show nothing inside `.git` was written.
    fn files_under(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
        let mut out = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                // git's own upkeep after a commit (2.47 and later) runs in the background: its lock comes and goes
                if e.file_name() == "maintenance.lock" {
                    continue;
                }
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    todo.push(e.path());
                } else {
                    out.push((e.path().strip_prefix(dir).unwrap().to_string_lossy().to_string(), m.len(), m.modified().unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    /// What a save of the sealed glossary says: `why` Lorefile doesn't run the filter.
    fn sealed_words(why: &str) -> String {
        format!("glossary.yaml is set to go through a git filter (`filter=sealed` in .gitattributes), which Lorefile {}, so it was not saved. Edit it outside Lorefile and commit it with git, or remove the filter for this file.", why)
    }

    /// 0.4.6 lane F, part 1: the built-in runs no filter program, so a file `.gitattributes` sends
    /// through one (git-crypt encrypts, Git LFS swaps in a pointer) would go into history in plain
    /// text. Every commit path refuses it, in words that name the file and the filter: a save, a save
    /// of several files, Undo, a draft, an import's branch and the commit from Settings, each before
    /// anything is written (the files, trust.yaml, the index, an object, a ref); and Start history,
    /// which leaves no `.git` behind. `-filter` names no filter, and the save goes through. No git
    /// program is needed, so this runs in the history job with git gone too.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_filtered_file_is_refused_by_the_built_in_before_anything_is_written() {
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let dir = starter("filtered");
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        assert!(cfg.commit, "{:?}", cfg);
        // a change while nothing is sealed, committed: Undo takes it back below
        let first = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(first.replace("term: user", "term: member")), &Note::via(PAGE), None);
        let undo_me = out.commit.clone().unwrap_or_else(|| panic!("{:?}", out));
        // then the glossary is sealed, as git-crypt seals a file
        std::fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed diff=sealed\n").unwrap();
        git_commit_all(&dir, "Seal the glossary").unwrap();
        let head = |d: &Path| crate::history::current().resolve(d, "HEAD", How::Plain).unwrap();
        let was_head = head(&dir);
        let was = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap();
        let customer = std::fs::read_to_string(dir.join("types/customer.yaml")).unwrap();
        let trust_was = std::fs::read_to_string(dir.join(trust::FILE)).ok();
        let git_was = files_under(&dir.join(".git"));
        let unchanged = |what: &str| {
            assert_eq!(std::fs::read_to_string(dir.join("glossary.yaml")).unwrap(), was, "{}: the glossary", what);
            assert_eq!(std::fs::read_to_string(dir.join("types/customer.yaml")).unwrap(), customer, "{}: the other file", what);
            assert_eq!(std::fs::read_to_string(dir.join(trust::FILE)).ok(), trust_was, "{}: trust.yaml", what);
            assert_eq!(head(&dir), was_head, "{}: history", what);
            assert_eq!(files_under(&dir.join(".git")), git_was, "{}: nothing written inside .git", what);
        };
        let clientele = was.replace("term: client", "term: clientele");

        // a save: refused before the file is written
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(clientele.clone()), &Note::via(PAGE), None);
        assert_eq!(out.refused.as_deref(), Some(sealed_words("can't run").as_str()), "{:?}", out);
        assert!(!out.written && out.commit.is_none(), "{:?}", out);
        unchanged("a save");
        // a save of several files, one of them sealed: neither is written, nor the grade of the new one
        let widget = "entity: Widget\ndescription: A thing we sell.\nproperties:\n  widget_id: { type: string, key: true }\n";
        let out = apply_many(&dir, cfg, &validate::validate(&load(&dir)), &[("types/widget.yaml".into(), widget.into()), ("glossary.yaml".into(), clientele.clone())], &Note::via(PAGE), None);
        assert!(!out.stamped.is_empty(), "the save would have written a grade into trust.yaml: {:?}", out);
        assert!(!dir.join("types/widget.yaml").exists());
        assert_eq!(out.refused.as_deref(), Some(sealed_words("can't run").as_str()), "{:?}", out);
        unchanged("a save of two files");
        // Undo puts the glossary back through the same gate
        let out = undo(&dir, cfg, &validate::validate(&load(&dir)), &undo_me, PAGE);
        assert_eq!(out.refused.as_deref(), Some(sealed_words("can't run").as_str()), "{:?}", out);
        unchanged("an Undo");
        // a person's draft, built without touching the folder: no object, no branch
        let repo = crate::branch::Repo::of(&dir, &dir).unwrap().unwrap();
        let out = apply_draft(&dir, cfg, &repo, "sam", None, &validate::validate(&load(&dir)), &[("glossary.yaml".into(), Some(clientele.clone()))], &Note::via("Sam via page"), None);
        assert_eq!(out.refused.as_deref(), Some(sealed_words("can't run").as_str()), "{:?}", out);
        unchanged("a draft");
        // an import's branch (a proposal's is made the same way)
        let e = crate::branch::open(&repo, crate::branch::Kind::Import, "terms", &[("glossary.yaml".into(), Some(clientele.clone()))], PAGE, "Import terms").unwrap_err();
        assert_eq!(e, sealed_words("can't run"));
        unchanged("an import's branch");
        // Accept and Publish end in a merge commit on main's tip, so main's own .gitattributes count:
        // with the line taken out of the folder's copy only, still refused before the file is written
        std::fs::write(dir.join(".gitattributes"), "").unwrap();
        let out = apply_many(&dir, cfg, &validate::validate(&load(&dir)), &[("glossary.yaml".into(), clientele.clone())], &Note { merge: Some(("imports/terms", &was_head)), ..Note::via(PAGE) }, None);
        assert_eq!(out.refused.as_deref(), Some(sealed_words("can't run").as_str()), "{:?}", out);
        unchanged("an Accept");
        std::fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed diff=sealed\n").unwrap();
        // a change made outside the page, committed from Settings: refused before anything is staged
        std::fs::write(dir.join("glossary.yaml"), &clientele).unwrap();
        assert_eq!(git_commit_all(&dir, "Clientele").unwrap_err(), "glossary.yaml is set to go through a git filter (`filter=sealed` in .gitattributes), which Lorefile can't run, so nothing was committed. Commit it with git, or remove the filter for this file.");
        assert_eq!(head(&dir), was_head);
        assert_eq!(files_under(&dir.join(".git")), git_was, "Settings › Commit: nothing written inside .git");
        std::fs::write(dir.join("glossary.yaml"), &was).unwrap();

        // `-filter` names no filter: the save goes through and is committed
        std::fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed diff=sealed\nglossary.yaml -filter\n").unwrap();
        git_commit_all(&dir, "Unseal the glossary").unwrap();
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(clientele.clone()), &Note::via(PAGE), None);
        assert!(out.written && out.commit.is_some() && out.refused.is_none(), "{:?}", out);

        // Start history in a folder whose .gitattributes sends every YAML file through Git LFS:
        // no history is started, and no .git is left behind
        let fresh = starter("filtered-start");
        std::fs::write(fresh.join(".gitattributes"), "*.yaml filter=lfs diff=lfs merge=lfs -text\n").unwrap();
        let word = init_space(&fresh, &fresh, PAGE);
        assert!(word.starts_with("off (git could not start a repository: ") && word.contains("is set to go through a git filter (`filter=lfs` in .gitattributes)") && word.contains("which Lorefile can't run, so history was not started. Start it with git instead (git init, git add, git commit), or remove the filter for this file."), "{}", word);
        assert!(!fresh.join(".git").exists(), "no .git left behind");
        assert_eq!(home(&fresh, &fresh), Home::Nowhere);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&fresh);
    }

    /// 0.4.6 lane F, part 1, Pull: libgit2 writes a file as the history holds it (no smudge filter
    /// runs), so a sealed file would land on disk still sealed, which Lorefile can't read. The
    /// built-in's Pull reads the attributes of what it brings and stops before any file changes,
    /// in words. The sealing `.gitattributes` comes with the pull itself: this folder has none.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_pull_that_would_bring_a_filtered_file_stops_before_any_file_changes() {
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let a = starter("filtered-pull-a");
        let bare = scratch("filtered-pull-shared.git");
        git2::Repository::init_bare(&bare).unwrap();
        assert_eq!(init_space(&a, &a, PAGE), "on");
        git_set_remote(&a, &a, &bare.to_string_lossy()).unwrap();
        git_push(&a, None).map_err(|e| e.words).unwrap();
        // a second copy of the space, as a teammate has it
        let b = scratch("filtered-pull-b");
        let mut todo = vec![(a.clone(), b.clone())];
        while let Some((from, to)) = todo.pop() {
            std::fs::create_dir_all(&to).unwrap();
            for e in std::fs::read_dir(&from).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    todo.push((e.path(), to.join(e.file_name())));
                } else {
                    std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
                }
            }
        }
        // the first copy seals its glossary and changes it, committed and pushed by libgit2 itself
        // (as a git program with the filter would push it)
        let r = git2::Repository::open(&a).unwrap();
        let parent = r.head().unwrap().peel_to_commit().unwrap();
        let mut tb = r.treebuilder(Some(&parent.tree().unwrap())).unwrap();
        tb.insert(".gitattributes", r.blob(b"glossary.yaml filter=sealed\n").unwrap(), 0o100644).unwrap();
        tb.insert("glossary.yaml", r.blob(b"SEALED:terms:\nSEALED:  - term: client\nSEALED:    means: Customer\n").unwrap(), 0o100644).unwrap();
        let tree = r.find_tree(tb.write().unwrap()).unwrap();
        let sig = git2::Signature::now("Mate", "mate@localhost").unwrap();
        r.commit(Some("HEAD"), &sig, &sig, "Seal the glossary", &tree, &[&parent]).unwrap();
        r.find_remote("origin").unwrap().push(&["refs/heads/main:refs/heads/main"], None).unwrap();
        // the teammate pulls: refused, the folder as it was
        let head = |d: &Path| crate::history::current().resolve(d, "HEAD", How::Plain).unwrap();
        let (was_head, was) = (head(&b), std::fs::read_to_string(b.join("glossary.yaml")).unwrap());
        assert_eq!(
            git_pull(&b, &b).unwrap_err(),
            "glossary.yaml is set to go through a git filter (`filter=sealed` in .gitattributes), which Lorefile can't run, so nothing was pulled into this folder. Pull with a git program instead (git pull in a terminal), or remove the filter for this file."
        );
        assert_eq!(head(&b), was_head);
        assert_eq!(std::fs::read_to_string(b.join("glossary.yaml")).unwrap(), was);
        assert!(!b.join(".gitattributes").exists());
        for d in [&a, &b, &bare] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// 0.4.6 lane F, part 1: the git program runs the filter in `git add`, so a direct save in a build
    /// without `git-builtin` still commits the file as the filter makes it, as 0.4.5 did.
    #[cfg(unix)]
    #[test]
    fn the_git_program_still_runs_the_filter_on_a_save() {
        crate::history::use_for_tests(crate::history::Backend::Shell);
        if !git_available() {
            return;
        }
        let dir = starter("filtered-shell");
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        std::fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed\n").unwrap();
        sh(&dir, &["config", "filter.sealed.clean", "sed 's/^/SEALED:/'"]);
        sh(&dir, &["config", "filter.sealed.smudge", "sed 's/^SEALED://'"]);
        sh(&dir, &["config", "filter.sealed.required", "true"]);
        sh(&dir, &["add", ".gitattributes"]);
        sh(&dir, &["commit", "-q", "-m", "Seal the glossary"]);
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let text = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap().replace("term: client", "term: clientele");
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(text), &Note::via(PAGE), None);
        assert!(out.written && out.commit.is_some() && out.refused.is_none(), "{:?}", out);
        let held = sh(&dir, &["cat-file", "-p", "HEAD:glossary.yaml"]);
        assert!(held.starts_with("SEALED:terms:") && held.contains("SEALED:  - term: clientele"), "{}", held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A space on the git program whose glossary a working filter seals, for the branch commits: the
    /// folder, its `EditConfig` and repository, and Sam's draft and an import's branch, both made
    /// before the filter was set. `None` with no git.
    #[cfg(unix)]
    #[allow(clippy::type_complexity)]
    fn sealed_on_the_git_program(tag: &str) -> Option<(PathBuf, EditConfig, crate::branch::Repo, crate::branch::Draft, (String, String))> {
        crate::history::use_for_tests(crate::history::Backend::Shell);
        if !git_available() {
            return None;
        }
        let dir = starter(tag);
        assert_eq!(init_space(&dir, &dir, PAGE), "on");
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        let repo = crate::branch::Repo::of(&dir, &dir).unwrap().unwrap();
        let files = [("glossary.yaml".to_string(), Some(clientele(&dir)))];
        let out = apply_draft(&dir, cfg, &repo, "sam", None, &validate::validate(&load(&dir)), &files, &Note::via("Sam via page"), None);
        assert!(out.written, "{:?}", out);
        let import = crate::branch::open(&repo, crate::branch::Kind::Import, "terms", &files, PAGE, "Import terms").unwrap();
        std::fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed\n").unwrap();
        sh(&dir, &["config", "filter.sealed.clean", "sed 's/^/SEALED:/'"]);
        sh(&dir, &["config", "filter.sealed.smudge", "sed 's/^SEALED://'"]);
        sh(&dir, &["config", "filter.sealed.required", "true"]);
        sh(&dir, &["add", ".gitattributes"]);
        sh(&dir, &["commit", "-q", "-m", "Seal the glossary"]);
        let draft = crate::branch::draft(&repo, "sam").unwrap().unwrap();
        Some((dir, cfg, repo, draft, import))
    }

    /// The glossary with one word changed, as each of these saves changes it.
    #[cfg(unix)]
    fn clientele(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("glossary.yaml")).unwrap().replace("term: client", "term: clientele")
    }

    /// Every file of the space, every ref with what it points at, `HEAD`, and every object: what a
    /// refused save leaves as it was.
    #[cfg(unix)]
    fn space_and_history(dir: &Path) -> (Vec<(String, u64, std::time::SystemTime)>, String, String) {
        let files = files_under(dir).into_iter().filter(|(f, _, _)| !f.starts_with(".git/") || f.starts_with(".git/objects/")).filter(|(f, _, _)| !f.starts_with(".lorefile/")).collect();
        (files, sh(dir, &["for-each-ref"]), sh(dir, &["rev-parse", "HEAD"]))
    }

    /// 0.4.6 lane F: the git program's branch commits are made of the texts themselves (no `git
    /// add`, so no filter), and a draft is read back the same way. A draft save of a file a git filter
    /// is meant to change went into history in plain text since 0.4.0; now it is refused, a first
    /// draft and one that is there already, with no object, ref or file written.
    #[cfg(unix)]
    #[test]
    fn the_git_program_refuses_a_draft_of_a_filtered_file() {
        let Some((dir, cfg, repo, draft, _)) = sealed_on_the_git_program("sealed-draft") else { return };
        let was = space_and_history(&dir);
        let files = [("glossary.yaml".to_string(), Some(clientele(&dir).replace("term: user", "term: member")))];
        for (who, d) in [("priya", None), ("sam", Some(&draft))] {
            let out = apply_draft(&dir, cfg, &repo, who, d, &validate::validate(&load(&dir)), &files, &Note::via("Sam via page"), None);
            assert_eq!(out.refused.as_deref(), Some(sealed_words("doesn't run on a draft, an Accept or a Publish").as_str()), "{}: {:?}", who, out);
            assert!(!out.written);
            assert_eq!(space_and_history(&dir), was, "{}", who);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for Publish, whose merge commit on main is made the same way: refused before the
    /// folder's file is written. Main's own `.gitattributes` count too, when the folder's copy lost
    /// the line.
    #[cfg(unix)]
    #[test]
    fn the_git_program_refuses_to_publish_a_filtered_file() {
        let Some((dir, cfg, repo, draft, _)) = sealed_on_the_git_program("sealed-publish") else { return };
        for attributes in ["glossary.yaml filter=sealed\n", ""] {
            std::fs::write(dir.join(".gitattributes"), attributes).unwrap();
            let was = space_and_history(&dir);
            let ont = load(&dir);
            let out = publish_draft(&dir, cfg, &repo, &draft, &validate::validate(&ont), "Sam via page", &ont, 0, "");
            assert_eq!(out.refused.as_deref(), Some(sealed_words("doesn't run on a draft, an Accept or a Publish").as_str()), "{:?}", out);
            assert!(!out.written && out.commit.is_none());
            assert_eq!(space_and_history(&dir), was, "with {:?} in the folder's .gitattributes", attributes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for Accept of a proposal or an import that waits on its own branch.
    #[cfg(unix)]
    #[test]
    fn the_git_program_refuses_to_accept_a_filtered_file() {
        let Some((dir, cfg, _, _, (name, tip))) = sealed_on_the_git_program("sealed-accept") else { return };
        let was = space_and_history(&dir);
        let note = Note { via: "Priya via page", summary: "Accept: an import", accepted_by: Some("Priya via page"), merge: Some((&name, &tip)), ..Default::default() };
        let out = apply_many(&dir, cfg, &validate::validate(&load(&dir)), &[("glossary.yaml".into(), clientele(&dir))], &note, None);
        assert_eq!(out.refused.as_deref(), Some(sealed_words("doesn't run on a draft, an Accept or a Publish").as_str()), "{:?}", out);
        assert!(!out.written && out.commit.is_none());
        assert_eq!(space_and_history(&dir), was);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.6 lane F, part 2: a `.git` the built-in can't open (a SHA-256 repository; libgit2 1.9
    /// reads only SHA-1) is said, never taken for no repository: `/api/git` and the Share card get
    /// the sentence, an agent's history line says it, Share refuses with it, Start history never
    /// runs over it, and a save is written as a file with nothing written inside `.git` (and, with
    /// `--commit-edits`, a commit refused in the same words). The repository is a real one when this
    /// computer's git makes it (2.29 or newer): `git log` is then unchanged, and the git program
    /// commits the saved files, as the sentence says. Elsewhere (the history job with git gone, an older git)
    /// it is the same `.git` written by hand, which libgit2 refuses the same way.
    #[cfg(feature = "git-builtin")]
    #[test]
    fn a_repository_the_built_in_cant_open_is_said_and_never_written() {
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        let dir = starter("sha256");
        let real = git_available() && Command::new("git").args(["init", "-q", "--object-format=sha256"]).current_dir(&dir).status().is_ok_and(|s| s.success());
        if real {
            sh(&dir, &["config", "user.name", "Dev"]);
            sh(&dir, &["config", "user.email", "dev@example.com"]);
            sh(&dir, &["add", "-A"]);
            sh(&dir, &["commit", "-q", "-m", "start"]);
        } else {
            for d in [".git/objects/info", ".git/objects/pack", ".git/refs/heads", ".git/refs/tags"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            std::fs::write(dir.join(".git/config"), "[core]\n\trepositoryformatversion = 1\n\tfilemode = true\n\tbare = false\n[extensions]\n\tobjectformat = sha256\n").unwrap();
        }
        let said = "History is off: this space's repository uses git's SHA-256 format, which Lorefile can't read yet. Saves still write the files; commit them with git.";
        let git_was = files_under(&dir.join(".git"));
        let log_was = if real { sh(&dir, &["log", "--format=%H %s"]) } else { String::new() };
        assert_eq!(home(&dir, &dir), Home::Unreadable(said.to_string()));
        let info = git_info(&dir, &dir);
        assert_eq!(info["history"], HISTORY_UNREADABLE);
        assert_eq!(info["unreadable"], said);
        assert_eq!(info["repo"], false);
        assert_eq!(history_line(&dir, &dir, Reads::Main), said);
        assert_eq!(own_repo(&dir, &dir).unwrap_err(), said);
        assert_eq!(git_log(&dir, 5, None).unwrap_err(), said);
        assert_eq!(init_space(&dir, &dir, PAGE), HISTORY_UNREADABLE, "never started over it");
        // a save: written as a file, not committed
        let cfg = EditConfig { allow: true, ..Default::default() }.for_space(&dir, &dir);
        assert!(!cfg.commit && !cfg.git_silent && !cfg.own, "{:?}", cfg);
        let text = std::fs::read_to_string(dir.join("glossary.yaml")).unwrap().replace("term: client", "term: clientele");
        let out = apply(&dir, cfg, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(text.clone()), &Note::via(PAGE), None);
        assert!(out.written && out.commit.is_none() && out.git_error.is_none() && out.refused.is_none(), "{:?}", out);
        // with --commit-edits: written, and the commit refused in the same words
        let always = EditConfig { allow: true, policy: CommitPolicy::Always, ..Default::default() }.for_space(&dir, &dir);
        let out = apply(&dir, always, &validate::validate(&load(&dir)), "glossary.yaml", Change::Write(text.replace("term: user", "term: member")), &Note::via(PAGE), None);
        assert!(out.written && out.commit.is_none(), "{:?}", out);
        assert_eq!(out.git_error.as_deref(), Some(said));
        assert_eq!(git_commit_all(&dir, "x").unwrap_err(), said);
        assert_eq!(files_under(&dir.join(".git")), git_was, "nothing written inside .git");
        if real {
            assert_eq!(sh(&dir, &["log", "--format=%H %s"]), log_was, "git log unchanged");
            // git commits what the saves wrote, as the sentence says
            crate::history::use_for_tests(crate::history::Backend::Shell);
            assert_eq!(home(&dir, &dir), Home::Own(canon(&dir)));
            assert!(git_commit_all(&dir, "Clientele and member").is_ok());
            assert_eq!(sh(&dir, &["rev-list", "--count", "HEAD"]), "2");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.6 lane F, part 2: history never starts over a `.git` that is there, readable or not. An
    /// empty `.git` folder, or a `.git` file naming a folder that is gone, is no repository to git
    /// either, so the space reads as having none; Start history says why it can't, and the `.git`
    /// is left exactly as it was. No git program is needed.
    #[test]
    fn history_never_starts_over_a_git_that_is_there() {
        #[cfg(feature = "git-builtin")]
        crate::history::use_for_tests(crate::history::Backend::Builtin);
        if !cfg!(feature = "git-builtin") && !git_available() {
            return;
        }
        let empty = starter("empty-git");
        std::fs::create_dir_all(empty.join(".git")).unwrap();
        let gone = starter("gone-git");
        std::fs::write(gone.join(".git"), "gitdir: /nowhere/at/all/.git\n").unwrap();
        for (dir, is_file) in [(&empty, false), (&gone, true)] {
            assert_eq!(home(dir, dir), Home::Nowhere, "{}", dir.display());
            let word = init_space(dir, dir, PAGE);
            assert_eq!(word, "off (git could not start a repository: this folder has a .git already that can't be opened as a repository, so no new history was started over it)");
            if is_file {
                assert_eq!(std::fs::read_to_string(dir.join(".git")).unwrap(), "gitdir: /nowhere/at/all/.git\n");
            } else {
                assert_eq!(std::fs::read_dir(dir.join(".git")).unwrap().count(), 0, "the empty .git stays empty");
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
