//! Events for a host (#74): a typed record of what happened in a space, beside the activity log.
//!
//! The code that writes `.lorefile/activity.jsonl` (`proposals::log`) emits an [`Event`] beside
//! each line about a proposal (`emit`); a save emits [`Event::SpaceChanged`] where it writes
//! (`edit::apply`, `apply_files`, `grade`); a check emits once its answer is built
//! (`mcp::Server::call_tool`); a server emits `token_used` and a change made outside
//! (`spaces::Slot`). Nothing is told while it happens: `emit` only collects, on this thread, into
//! the innermost `scoped` call, and the events are told to the host's callback once that call is
//! done (a library call, an MCP message, an HTTP request after its answer was sent), so a callback
//! never runs inside a lock Lorefile holds and never before the write or answer is complete.
//! With no scope open (the command line, a test) an event goes nowhere.
//!
//! An event reads the space as a caller who may not see private definitions reads it, whoever
//! caused it (0.4.5 review, security 2): the receiver is a log or a collector, not that caller. A
//! constructor that carries words (a summary, a file, an action) is given the space, and a
//! `Masker` reads them as that caller would, unless the listener asked for private detail
//! (`Hook::private`, `--events-private`).
//!
//! `tests/events_sites.rs` pairs every `proposals::log(` with an `events::emit(` beside it, or
//! with a `// event:` note saying where its event comes from or why it has none.

use crate::api::{Actor, Event};
use crate::ontology::Ontology;
use crate::private::{PrivateSet, Scrub, PLACEHOLDER};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The host's callback.
pub type Sink = Arc<dyn Fn(&Event) + Send + Sync>;

/// How a scope names the space an event happened in, from the space's folder; `None` falls back
/// to the folder's name.
pub type Namer = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// A host's callback and whether it asked for private detail (off unless asked). A type deriving
/// `Debug` can hold it (`McpOptions`).
#[derive(Clone)]
pub struct Hook {
    pub sink: Sink,
    pub private: bool,
}

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a callback{}", if self.private { " (with private detail)" } else { "" })
    }
}

struct Scope {
    hook: Hook,
    namer: Option<Namer>,
    pending: Vec<(PathBuf, Event)>,
}

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

/// What sentence a summary that would name a private definition reads instead.
pub const PRIVATE_CHANGE: &str = "a change to a private definition";

/// Collect `ev`, which happened in the space at `root`, for the innermost scope on this thread.
pub fn emit(root: &Path, ev: Event) {
    let _ = SCOPES.try_with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(top) = s.last_mut() {
                top.pending.push((root.to_path_buf(), ev));
            }
        }
    });
}

/// How much the innermost scope has collected: where to go back to (`back_to`).
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub fn mark() -> usize {
    SCOPES.with(|s| s.borrow().last().map_or(0, |top| top.pending.len()))
}

/// Forget what was collected since `mark`: it was put back (a save a bucket did not take, #110). That a
/// token was used stays true.
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub fn back_to(mark: usize) {
    SCOPES.with(|s| {
        if let Some(top) = s.borrow_mut().last_mut() {
            let since = top.pending.split_off(mark.min(top.pending.len()));
            top.pending.extend(since.into_iter().filter(|(_, e)| matches!(e, Event::TokenUsed { .. })));
        }
    });
}

/// Whether a scope is open on this thread: building an event that costs something (a check's,
/// read back from its answer) is skipped when nobody would be told.
pub fn listening() -> bool {
    SCOPES.try_with(|s| s.try_borrow().is_ok_and(|s| !s.is_empty())).unwrap_or(false)
}

/// Whether the innermost scope's listener asked for private detail.
fn wants_private() -> bool {
    SCOPES.try_with(|s| s.try_borrow().ok().and_then(|s| s.last().map(|t| t.hook.private)).unwrap_or(false)).unwrap_or(false)
}

/// Run `f` collecting what it emits, then tell the hook each event, in order. With no hook, `f`
/// runs as it is (what it emits goes to a scope around it, if any). A panic in `f` drops what was
/// collected.
pub fn scoped<T>(hook: Option<&Hook>, namer: Option<Namer>, f: impl FnOnce() -> T) -> T {
    let Some(hook) = hook else { return f() };
    SCOPES.with(|s| s.borrow_mut().push(Scope { hook: hook.clone(), namer, pending: Vec::new() }));
    struct Pop(bool);
    impl Drop for Pop {
        fn drop(&mut self) {
            if !self.0 {
                let _ = SCOPES.try_with(|s| s.borrow_mut().pop());
            }
        }
    }
    let mut guard = Pop(false);
    let out = f();
    let scope = SCOPES.with(|s| s.borrow_mut().pop());
    guard.0 = true;
    if let Some(scope) = scope {
        tell(&scope.hook, scope.namer.as_ref(), scope.pending);
    }
    out
}

/// Tell what the innermost scope has collected so far, now: `serve_lines` calls it after each
/// reply, so a session that runs for hours tells each message's events as it goes.
pub fn flush() {
    let taken = SCOPES.with(|s| s.borrow_mut().last_mut().map(|top| (top.hook.clone(), top.namer.clone(), std::mem::take(&mut top.pending))));
    if let Some((hook, namer, pending)) = taken {
        tell(&hook, namer.as_ref(), pending);
    }
}

fn tell(hook: &Hook, namer: Option<&Namer>, pending: Vec<(PathBuf, Event)>) {
    for ev in settle(pending, namer, hook.private) {
        (hook.sink)(&ev);
    }
}

/// The events as they are told: without private detail, a file under `private/` reads
/// `(private)` (a `Masker` has read the rest at each site); one [`Event::SpaceChanged`] per space
/// per scope for its saves (an accept that also wrote grades is one save: the first save's summary
/// and commit, every file), and one for a change made outside; each named by its space.
pub fn settle(pending: Vec<(PathBuf, Event)>, namer: Option<&Namer>, private: bool) -> Vec<Event> {
    let mut out: Vec<(PathBuf, Event)> = Vec::new();
    for (root, mut ev) in pending {
        if let Some(files) = ev.files_mut() {
            let mut shown: Vec<String> = Vec::new();
            for f in files.iter() {
                let f = if !private && crate::private::under_private(f) { PLACEHOLDER.to_string() } else { f.clone() };
                if !shown.contains(&f) {
                    shown.push(f);
                }
            }
            *files = shown;
        }
        if let Event::SpaceChanged { outside, files, summary, commit, .. } = &ev {
            let same = out.iter_mut().find(|(r, e)| *r == root && matches!(e, Event::SpaceChanged { outside: o, .. } if o == outside));
            if let Some((_, Event::SpaceChanged { files: had, summary: said, commit: made, .. })) = same {
                for f in files {
                    if !had.contains(f) {
                        had.push(f.clone());
                    }
                }
                if said.is_none() {
                    *said = summary.clone();
                }
                if made.is_none() {
                    *made = commit.clone();
                }
                continue;
            }
        }
        out.push((root, ev));
    }
    out.into_iter()
        .map(|(root, mut ev)| {
            let name = namer.and_then(|n| n(&root)).unwrap_or_else(|| folder_name(&root));
            ev.set_space(&name);
            ev
        })
        .collect()
}

/// A space folder's own name (`examples/ecommerce` → `ecommerce`), as the library names a space.
pub fn folder_name(root: &Path) -> String {
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty());
    named(root).filter(|n| n != "." && n != "..").or_else(|| root.canonicalize().ok().and_then(|p| named(&p))).unwrap_or_else(|| "ontology".into())
}

fn now() -> String {
    crate::proposals::now()
}

/// What a space keeps private, to read an event as a caller who may not see it reads it.
pub struct Masker {
    set: PrivateSet,
    scrub: Scrub,
}

/// The `Masker` for `ont` when the listener did not ask for private detail; `None` when it did, or
/// when nobody listens (then nothing is worked out).
pub fn masker(ont: &Ontology) -> Option<Masker> {
    if !listening() || wants_private() {
        return None;
    }
    let set = PrivateSet::of(ont);
    let scrub = Scrub::new(ont, &set);
    Some(Masker { set, scrub })
}

impl Masker {
    /// Whether a text names a private definition (Lorefile's own words, as the last guard reads them).
    fn names(&self, t: &str) -> bool {
        !self.set.is_empty() && self.scrub.generated(t) != t
    }

    /// Whether a file holds or names a private definition, today or with `text` (the file as a
    /// change writes it: a new file may make a definition private).
    fn hides_file(&self, f: &str, text: Option<&str>) -> bool {
        crate::private::under_private(f) || !crate::private::in_file(&self.set, f).is_empty() || self.names(f) || text.is_some_and(|t| crate::private::marks_private(t) || self.names(t))
    }

    /// Read `ev` as a caller who may not see private definitions: each file that holds or names
    /// one reads `(private)`, a summary beside such a file (or naming one) reads
    /// [`PRIVATE_CHANGE`], and a private action reads `(private)`. `texts` are the files' new texts,
    /// when the event is about a change.
    pub fn mask(&self, ev: &mut Event, texts: &[(String, String)]) {
        let text_of = |f: &str| texts.iter().find(|(p, _)| p == f).map(|(_, t)| t.as_str());
        let mut hid = false;
        if let Some(files) = ev.files_mut() {
            for f in files.iter_mut() {
                if f != PLACEHOLDER && self.hides_file(f, text_of(f)) {
                    *f = PLACEHOLDER.to_string();
                    hid = true;
                }
            }
        }
        match ev {
            Event::ProposalCreated { summary, .. } | Event::BranchSaved { summary, .. } => {
                if hid || self.names(summary) {
                    *summary = PRIVATE_CHANGE.to_string();
                }
            }
            Event::SpaceChanged { summary: Some(summary), .. } => {
                if hid || self.names(summary) {
                    *summary = PRIVATE_CHANGE.to_string();
                }
            }
            // a person's words (0.4.23): held back whole when they name a private definition, as a flag's note is
            Event::ReviewAsked { says: note, .. } | Event::ReviewAnswered { why: note, .. } => {
                if self.names(note) {
                    *note = crate::flags::PRIVATE_NOTE.to_string();
                }
            }
            Event::CheckBlocked { action, requires_approval_from, .. } | Event::CheckPassed { action, requires_approval_from, .. } => {
                if self.set.is_private(crate::private::Kind::Action, action) || self.names(action) {
                    *action = PLACEHOLDER.to_string();
                }
                if self.names(requires_approval_from) {
                    *requires_approval_from = self.scrub.generated(requires_approval_from);
                }
            }
            _ => {}
        }
    }
}

/// `ev` read by each masker given (the space before and after a save may differ).
fn masked(mut ev: Event, onts: &[&Ontology], texts: &[(String, String)]) -> Event {
    for ont in onts {
        if let Some(m) = masker(ont) {
            m.mask(&mut ev, texts);
        }
    }
    ev
}

/// Who did something, from the author the activity log records (`agent via MCP (token
/// "nightly", made 5 Dec) as support-agent`, `Kim via page`).
pub fn actor(who: &str) -> Actor {
    let (label, bound) = crate::mcp::split_via(who);
    let quoted = |after: &str| label.split(after).nth(1).and_then(|r| r.split('"').next()).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let (via, token) = if label.starts_with(&format!("{} (token \"", crate::mcp::VIA)) {
        ("token", quoted("(token \""))
    } else if label.starts_with(&format!("{} (connection \"", crate::mcp::VIA)) {
        ("connection", quoted("(connection \""))
    } else if label.starts_with(&format!("{} (host \"", crate::mcp::VIA)) {
        ("host", quoted("(host \""))
    } else if label.starts_with("agent via API") {
        ("api", None)
    } else if label.starts_with(crate::mcp::VIA) {
        ("client", None)
    } else if label.starts_with(crate::mcp::LIBRARY_VIA) || label.contains(" via library") {
        ("library", None)
    } else if label.ends_with(" via page") || label == crate::edit::PAGE {
        ("page", None)
    } else if label.ends_with(" via CLI") {
        ("cli", None)
    } else {
        ("other", None)
    };
    let name = match bound {
        Some(n) => n.to_string(),
        None if label.starts_with("agent via ") || label == "agent" => {
            let n = crate::review::agent_label(label);
            if n == "An agent" { "agent".to_string() } else { n }
        }
        // a person: `Kim via page`, `Sam via library (assistant)`, `Sam via CLI`, `Sam`
        None => label.split(" via ").next().unwrap_or(label).trim().to_string(),
    };
    Actor { name, via: via.into(), token, label: label.to_string(), known_by: if bound.is_some() { "connection" } else { "said" }.into() }
}

/// A person flagged an answer as wrong ("This answer is wrong"): the definitions it names, each `kind name`, read
/// by `ont`'s masker as every event's words are. Never the note.
pub fn answer_flagged(id: &str, by: &str, about: &[(String, String)], ont: &Ontology) -> Event {
    let mut ev = Event::AnswerFlagged { space: String::new(), id: id.to_string(), by: actor(by), about: about.iter().map(|(k, n)| format!("{} {}", k, n)).collect(), at: now() };
    if let (Some(m), Event::AnswerFlagged { about: said, .. }) = (masker(ont), &mut ev) {
        for (s, (k, n)) in said.iter_mut().zip(about) {
            let private = crate::flags::kind_of(k).and_then(crate::private::of_listed).is_some_and(|k| m.set.is_private(k, n));
            if private || m.names(n) {
                *s = PLACEHOLDER.to_string();
            }
        }
    }
    ev
}

/// A person closed a flag: `fixed`, `right` or `aside`.
pub fn flag_closed(id: &str, by: &str, state: &str) -> Event {
    Event::FlagClosed { space: String::new(), id: id.to_string(), by: actor(by), state: state.to_string(), at: now() }
}

/// A person marked a release (named releases): its name and note read by `ont`'s masker as every event's words
/// are, so a name that names a private definition reads `(private)` and such a note is left out.
pub fn release_marked(r: &crate::releases::Release, by: &str, ont: &Ontology) -> Event {
    let r = release_read(r, ont);
    Event::ReleaseMarked { space: String::new(), name: r.name, id: r.id, commit: r.of, by: actor(by), note: Some(r.note).filter(|n| !n.trim().is_empty()), at: now() }
}

/// A person removed a release's name.
pub fn release_removed(r: &crate::releases::Release, by: &str, ont: &Ontology) -> Event {
    let r = release_read(r, ont);
    Event::ReleaseRemoved { space: String::new(), name: r.name, id: r.id, by: actor(by), at: now() }
}

/// A release as a caller who may not see private definitions reads it: a name that names one reads
/// `(private)`, and so does its id; such a note is left out.
fn release_read(r: &crate::releases::Release, ont: &Ontology) -> crate::releases::Release {
    match masker(ont) {
        Some(m) => r.shown(&|t: &str| if m.names(t) { PLACEHOLDER.to_string() } else { t.to_string() }),
        None => r.clone(),
    }
}

/// A proposal queued, read from its record; `fallback` says what it changes when it has no
/// summary. `ont` is the space it was queued on.
pub fn created(p: &crate::proposals::Proposal, fallback: &str, ont: &Ontology) -> Event {
    let parts: Vec<(String, String)> = p.parts().into_iter().map(|(f, t, _)| (f, t)).collect();
    let files: Vec<String> = parts.iter().map(|(f, _)| f.clone()).collect();
    let files = if files.is_empty() && !p.file.is_empty() { vec![p.file.clone()] } else { files };
    let summary = if p.summary.trim().is_empty() { fallback.to_string() } else { p.summary.clone() };
    // who it waits for (0.4.23): worked out only when somebody listens, since it lays the change over the space
    let waits_for = if listening() { crate::needs::suggestion_waits_for(ont, p).into_iter().map(|(w, _)| w.name).collect() } else { Vec::new() };
    let mut ev = masked(Event::ProposalCreated { space: String::new(), id: p.id.clone(), actor: actor(&p.via), files, summary, waits_for, page: format!("#review/{}", p.id), at: now() }, &[ont], &parts);
    // an event about a private definition names no owner
    if let Event::ProposalCreated { files, summary, waits_for, .. } = &mut ev {
        if files.iter().any(|f| f == PLACEHOLDER) || summary == PRIVATE_CHANGE {
            waits_for.clear();
        }
    }
    ev
}

/// Ask for review (0.4.23): `who` asked for a review of their branch (`draft`, holding `saves` saves) and said
/// `says`. It waits for everyone who may accept it but them, so `for` is empty. A note that names a private
/// definition is held back, as a flag's is.
pub fn review_asked(draft: &str, who: &str, saves: usize, says: &str, ont: &Ontology) -> Event {
    let id = crate::asks::id_of(draft);
    masked(Event::ReviewAsked { space: String::new(), page: crate::needs::branch_page(&id), id, person: crate::trust::who_said(who), by: actor(who), saves, says: says.trim().to_string(), waits_for: Vec::new(), at: now() }, &[ont], &[])
}

/// A reviewer's answer to an Ask for review (0.4.23): `accepted`, `part` (`left` saves stayed) or `not_now`, with
/// why. It waits for the person who asked (`asker`, as the ask records them), by the name the space writes for them.
pub fn review_answered(draft: &str, asker: &str, by: &str, answer: &str, left: usize, why: &str, ont: &Ontology) -> Event {
    let person = crate::trust::who_said(asker);
    let named = crate::needs::person(ont, asker).name;
    let page = if answer == "accepted" { "#history" } else { "#publish" };
    masked(Event::ReviewAnswered { space: String::new(), id: crate::asks::id_of(draft), person, by: actor(by), answer: answer.to_string(), left, why: why.trim().to_string(), waits_for: vec![named], page: page.into(), at: now() }, &[ont], &[])
}

/// A save on a person's branch (My branch): `files` as the save wrote them, on `ont` (the person's view).
pub fn branch_saved(save: &str, via: &str, person: &str, files: &[(String, String)], summary: &str, ont: &Ontology) -> Event {
    masked(Event::BranchSaved { space: String::new(), save: save.to_string(), actor: actor(via), person: person.to_string(), files: files.iter().map(|(f, _)| f.clone()).collect(), summary: summary.to_string(), at: now() }, &[ont], files)
}

/// A proposal accepted and written: `files` as written, on `ont` (the space before the accept).
pub fn accepted(id: &str, by: &str, commit: Option<String>, files: &[(String, String)], partial: bool, ont: &Ontology) -> Event {
    masked(Event::ProposalAccepted { space: String::new(), id: id.to_string(), by: actor(by), commit, files: files.iter().map(|(f, _)| f.clone()).collect(), partial, at: now() }, &[ont], files)
}

/// One approver of several (preview `origin-policy@1`).
pub fn approved(id: &str, by: &str, approvals: usize, needed: usize) -> Event {
    Event::ProposalApproved { space: String::new(), id: id.to_string(), by: actor(by), approvals, needed, at: now() }
}

/// Set aside ("Not now").
pub fn dismissed(id: &str, by: &str) -> Event {
    Event::ProposalDismissed { space: String::new(), id: id.to_string(), by: actor(by), at: now() }
}

/// Waiting again ("Look again").
pub fn reopened(id: &str, by: &str) -> Event {
    Event::ProposalReopened { space: String::new(), id: id.to_string(), by: actor(by), at: now() }
}

/// An accept undone ("Take it back"): the files it put back, on `ont` (the space before).
pub fn taken_back(id: &str, by: &str, commit: Option<String>, files: Vec<String>, ont: &Ontology) -> Event {
    masked(Event::ProposalTakenBack { space: String::new(), id: id.to_string(), by: actor(by), commit, files, at: now() }, &[ont], &[])
}

/// A save Lorefile made: who, which files (with their new texts), what in a sentence, the commit;
/// read on the space before the save (when known) and after it.
pub fn saved(by: &str, files: &[(String, Option<String>)], summary: &str, commit: Option<String>, onts: &[&Ontology]) -> Event {
    let texts: Vec<(String, String)> = files.iter().filter_map(|(f, t)| t.clone().map(|t| (f.clone(), t))).collect();
    let summary = Some(summary.trim().to_string()).filter(|s| !s.is_empty());
    masked(Event::SpaceChanged { space: String::new(), files: files.iter().map(|(f, _)| f.clone()).collect(), by: Some(actor(by)), summary, commit, outside: false, at: now() }, onts, &texts)
}

/// A change made outside Lorefile, noticed.
pub fn outside() -> Event {
    Event::SpaceChanged { space: String::new(), files: Vec::new(), by: None, summary: None, commit: None, outside: true, at: now() }
}

/// A named token or OAuth connection in use: `via` is `token` or `connection`.
pub fn token_used(token: &str, via: &str, level: &str) -> Event {
    Event::TokenUsed { token: token.to_string(), via: via.to_string(), level: level.to_string(), at: now() }
}

/// Who opens which space changed (access per space, Part 8): `by` is the author, `Dana via page`.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn access_changed(person: &str, by: &str, spaces: &[String], said: &str) -> Event {
    Event::AccessChanged { person: person.to_string(), by: actor(by), spaces: spaces.to_vec(), said: said.to_string(), at: now() }
}

/// A branch that changes the workspace's spaces was published (changing spaces on a branch, Part 6), by `by`:
/// what it made, moved, merged, renamed and archived, in words.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
#[cfg(feature = "serve")]
pub fn structure_published(r: &crate::structure::Record, renamed: &[(String, String, String)], by: &str) -> Event {
    Event::StructurePublished {
        person: r.person.clone(),
        by: actor(by),
        said: crate::structure::card::headline(r, renamed),
        made: r.spaces.iter().map(|s| s.id.clone()).collect(),
        moved: r.moves.iter().map(|m| format!("{} {}: {} → {}{}", crate::structure::kind_words(&m.kind), m.name, m.from, m.to, m.renamed.as_ref().map(|n| format!(" (as {})", n)).unwrap_or_default())).collect(),
        merged: r.merges.iter().map(|m| format!("{} → {}", m.from, m.into)).collect(),
        renamed: renamed.iter().map(|(id, _, now)| format!("{}: {}", id, now)).collect(),
        archived: r.merges.iter().map(|m| m.from.clone()).collect(),
        at: now(),
    }
}

/// A call of one of the team's other tools, from its line in their log.
#[cfg(feature = "team-tools")]
pub fn team_tool_called(line: &serde_json::Value) -> Event {
    let text = |k: &str| line[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let names = line["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
    Event::TeamToolCalled { who: text("who").unwrap_or_default(), app: text("app"), mcp: text("mcp"), tool: text("tool"), ended: text("ended").unwrap_or_default(), why: text("why"), args: names, ms: line["ms"].as_u64().unwrap_or(0), at: now() }
}

/// The owner changed what the team's other tools are, or who may use them.
#[cfg(feature = "team-tools")]
pub fn team_tools_changed(by: &str, said: &str) -> Event {
    Event::TeamToolsChanged { by: by.to_string(), said: said.to_string(), at: now() }
}

/// A customer key made, by `by` (`acme-onboarding via API`, `Dana via page`): the key's name and the space it reads.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn key_made(key: &str, reads: &str, by: &str) -> Event {
    Event::KeyMade { key: key.to_string(), reads: reads.to_string(), by: actor(by), at: now() }
}

/// A customer key revoked, by `by`.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn key_revoked(key: &str, reads: &str, by: &str) -> Event {
    Event::KeyRevoked { key: key.to_string(), reads: reads.to_string(), by: actor(by), at: now() }
}

/// A key-making key made, by `by` (`Dana via page`): its name, and its own list of spaces (`None`: every space that
/// isn't internal; an empty list: none).
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn key_maker_made(key: &str, spaces: Option<&[String]>, by: &str) -> Event {
    Event::KeyMakerMade { key: key.to_string(), spaces: spaces.map(<[String]>::to_vec), by: actor(by), at: now() }
}

/// A key-making key revoked, by `by`.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn key_maker_revoked(key: &str, spaces: Option<&[String]>, by: &str) -> Event {
    Event::KeyMakerRevoked { key: key.to_string(), spaces: spaces.map(<[String]>::to_vec), by: actor(by), at: now() }
}

/// A space archived, or restored (Part 14), by `by` (`Dana via page`); its space is named when it is told.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn space_archived(by: &str, restored: bool) -> Event {
    if restored {
        Event::SpaceRestored { space: String::new(), by: actor(by), at: now() }
    } else {
        Event::SpaceArchived { space: String::new(), by: actor(by), at: now() }
    }
}

/// A space deleted for good (Part 14), by `by`; named by its id, as its folder is gone.
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub fn space_deleted(id: &str, by: &str) -> Event {
    Event::SpaceDeleted { space: id.to_string(), by: actor(by), at: now() }
}

/// The webhook dropped `count` events.
#[cfg_attr(not(feature = "webhook"), allow(dead_code))]
pub fn dropped(count: u64) -> Event {
    Event::EventsDropped { count, at: now() }
}

/// A check's event, from its answer, asked by `who` (the author label of the caller) on `ont`:
/// `None` for an answer that is no check.
pub fn check(answer: &serde_json::Value, who: &str, ont: &Ontology) -> Option<Event> {
    let verdict = answer.get("verdict")?.as_str()?.to_string();
    let action = answer.get("action")?.as_str()?.to_string();
    let (mut failed, mut warned): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for r in answer.get("results").and_then(|r| r.as_array()).into_iter().flatten() {
        let missed = r["passed"].as_bool() == Some(false) || !r["error"].is_null();
        let id = r["id"].as_str().unwrap_or("").to_string();
        let list = match r["severity"].as_str() {
            Some("block") => &mut failed,
            Some("warn") => &mut warned,
            // a rule that could not be worked out blocks whatever it says (the verdict is unknown)
            _ if !r["error"].is_null() => &mut failed,
            _ => continue,
        };
        if missed && !id.is_empty() && !list.contains(&id) {
            list.push(id);
        }
    }
    let caller = answer.get("caller").filter(|c| c.is_object());
    let caller_name = caller.and_then(|c| c["name"].as_str()).map(str::to_string);
    let known_by = caller.and_then(|c| c["known_by"].as_str()).map(str::to_string);
    let requires_approval_from = answer["requires_approval_from"].as_str().unwrap_or("").to_string();
    let at = now();
    let space = String::new();
    let actor = actor(who);
    let ev = if matches!(verdict.as_str(), "fail" | "unknown") {
        Event::CheckBlocked { space, action, actor, caller: caller_name, known_by, verdict, failed, warned, requires_approval_from, at }
    } else {
        Event::CheckPassed { space, action, actor, caller: caller_name, known_by, verdict, failed, warned, requires_approval_from, at }
    };
    Some(masked(ev, &[ont], &[]))
}

/// `lorefile serve --events-log <file>`: the file is opened once at start (made if it isn't
/// there, readable by this user only, never through a link), so a log that can't be written stops
/// the start with the reason instead of staying empty (0.4.5 review, engineer 1). Then one JSON
/// line per event, appended, the file opened again for each line (so it may be rotated while the
/// server runs), never through a link. A line that can't be written is said once on stderr, and
/// once more when lines are written again; the server answers on.
pub fn jsonl(path: PathBuf) -> Result<Sink, String> {
    open_log(&path).map_err(|e| format!("--events-log {}: {}", path.display(), e))?;
    let failing = std::sync::Mutex::new(false);
    Ok(Arc::new(move |e: &Event| {
        let Ok(line) = serde_json::to_string(e) else { return };
        let mut failing = failing.lock().unwrap_or_else(|p| p.into_inner());
        let wrote = open_log(&path).and_then(|mut f| {
            use std::io::Write;
            writeln!(f, "{}", line)
        });
        match (wrote, *failing) {
            (Err(why), false) => {
                crate::notice(&format!("warn  the events log {} can't be written ({}): events are not recorded until it can", path.display(), why));
                *failing = true;
            }
            (Ok(()), true) => {
                crate::notice(&format!("note  the events log {} is written again", path.display()));
                *failing = false;
            }
            _ => {}
        }
    }))
}

/// The events log opened for one append: never through a link, made readable by this user only.
fn open_log(path: &Path) -> std::io::Result<std::fs::File> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::Error::other("it is a link; give the file itself"));
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// `Err` when anyone but this user may change the file (group or others may write it): a file
/// that says where events go, or how they are signed, is the owner's alone. Nothing to check off
/// Unix.
pub fn file_others_may_write(path: &Path) -> Result<(), String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if m.permissions().mode() & 0o022 != 0 {
            return Err("others may change this file: make it the owner's alone (chmod 600)".into());
        }
    }
    if !m.is_file() {
        return Err("not a file".into());
    }
    Ok(())
}

/// Several sinks as one, each told every event in turn.
pub fn fan_out(sinks: Vec<Sink>) -> Option<Sink> {
    match sinks.len() {
        0 => None,
        1 => sinks.into_iter().next(),
        _ => Some(Arc::new(move |e: &Event| {
            for s in &sinks {
                s(e);
            }
        })),
    }
}

/// Where `--events-log` may write: anywhere outside the served folder, or `events.jsonl` in a
/// `.lorefile/` folder inside it; never one of Lorefile's own files there (`tokens.json`,
/// `activity.jsonl`, …: a line appended would break it), never a space's file (Share would push
/// it), and never a link (a folder someone sent may hold one where the log goes).
pub fn log_path_refusal(served: &Path, log: &Path) -> Option<String> {
    if std::fs::symlink_metadata(log).is_ok_and(|m| m.file_type().is_symlink()) {
        return Some(format!("--events-log {} is a link: give the file itself, outside the served folder or as .lorefile/events.jsonl", log.display()));
    }
    if let Some(dir) = log.parent().filter(|d| d.file_name().is_some_and(|n| n == ".lorefile") && std::fs::symlink_metadata(d).is_ok_and(|m| m.file_type().is_symlink())) {
        return Some(format!("--events-log {}: {} is a link, and Lorefile writes none of its own files through a link. Remove the link, or put the log outside the folder", log.display(), dir.display()));
    }
    let served = resolved(served);
    let log = resolved(log);
    if log.is_dir() {
        return Some(format!("--events-log {} is a folder; give it a file", log.display()));
    }
    let Ok(inside) = log.strip_prefix(&served) else { return None };
    let parts: Vec<String> = inside.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    let in_lorefile = parts.len() >= 2 && parts[parts.len() - 2] == ".lorefile";
    if in_lorefile && parts.last().is_some_and(|n| n == "events.jsonl") {
        return None;
    }
    if parts.iter().any(|p| p == ".lorefile") {
        return Some(format!("--events-log {}: under .lorefile/ the events log is events.jsonl only (.lorefile/events.jsonl), so it never lands on one of Lorefile's own files there; or put it outside the folder", log.display()));
    }
    Some(format!("--events-log {} is inside the served folder {}, where it would sit beside the space's files (Share would push it): put it outside the folder, or name it .lorefile/events.jsonl", log.display(), served.display()))
}

/// A path made absolute, its `.` and `..` taken out, and the part of it that exists resolved
/// (links included), so two spellings of one place compare equal.
fn resolved(p: &Path) -> PathBuf {
    use std::path::Component;
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf()) };
    let mut norm = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                norm.pop();
            }
            Component::CurDir => {}
            other => norm.push(other),
        }
    }
    let mut existing = norm.clone();
    let mut rest = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(n) => {
                rest.push(n.to_owned());
                existing.pop();
            }
            None => break,
        }
    }
    let mut out = existing.canonicalize().unwrap_or(existing);
    for n in rest.iter().rev() {
        out.push(n);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::private::marks_private;
    use std::sync::Mutex;

    fn catch_hook(private: bool) -> (Hook, Arc<Mutex<Vec<Event>>>) {
        let got: Arc<Mutex<Vec<Event>>> = Arc::default();
        let g = got.clone();
        (Hook { sink: Arc::new(move |e: &Event| g.lock().unwrap().push(e.clone())), private }, got)
    }

    fn catch() -> (Hook, Arc<Mutex<Vec<Event>>>) {
        catch_hook(false)
    }

    /// A space with a private entity (`Patron`, its own file), a private word in `private/`, a
    /// private action and a private field on a shown entity.
    fn private_space(tag: &str) -> (PathBuf, Ontology) {
        let dir = std::env::temp_dir().join(format!("lorefile-events-private-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::create_dir_all(dir.join("actions")).unwrap();
        std::fs::create_dir_all(dir.join("private")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: consultant\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/patron.yaml"), "entity: Patron\ndescription: Who pays quietly.\nprivate: true\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n").unwrap();
        std::fs::write(dir.join("types/engagement.yaml"), "entity: Engagement\ndescription: One piece of work.\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\n  margin_secret: { type: number, description: The margin., private: true }\n").unwrap();
        std::fs::write(dir.join("actions/bill_quietly.yaml"), "action: bill_quietly\ndescription: Bill without a line on the invoice.\nprivate: true\ninputs:\n  engagement: { type: Engagement }\n").unwrap();
        std::fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: quiet hours\n    means: Engagement\n    description: Hours never invoiced.\n").unwrap();
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        (dir, ont)
    }

    #[test]
    fn nothing_is_told_until_the_scope_ends_and_nothing_without_one() {
        emit(Path::new("/x/shop"), outside());
        assert!(!listening());
        let (hook, got) = catch();
        let seen_inside = scoped(Some(&hook), None, || {
            assert!(listening());
            emit(Path::new("/x/shop"), dismissed("p-1", "Sam via page"));
            got.lock().unwrap().len()
        });
        assert_eq!(seen_inside, 0, "told only once the call is done");
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1, "the event emitted with no scope went nowhere");
        assert_eq!(got[0].space(), Some("shop"));
        assert_eq!(got[0].kind(), "proposal_dismissed");
    }

    #[test]
    fn a_scope_tells_one_space_changed_per_space_and_names_no_private_file() {
        let (hook, got) = catch();
        let empty = Ontology::default();
        scoped(Some(&hook), Some(Arc::new(|_: &Path| Some("acme-shop".to_string()))), || {
            emit(Path::new("/x/shop"), saved("Sam via page", &[("types/order.yaml".into(), None)], "Accept: a word for Order", Some("abc1234".into()), &[&empty]));
            emit(Path::new("/x/shop"), accepted("p-1", "Sam via page", None, &[("types/order.yaml".into(), String::new()), ("private/secret.yaml".into(), String::new())], false, &empty));
            emit(Path::new("/x/shop"), saved("Sam via page", &[("trust.yaml".into(), None), ("private/a.yaml".into(), None), ("private/b.yaml".into(), None)], "Graded", Some("def5678".into()), &[&empty]));
            emit(Path::new("/x/shop"), outside());
        });
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 3, "{:?}", got);
        match &got[0] {
            Event::SpaceChanged { space, files, by, summary, commit, outside, .. } => {
                assert_eq!(space, "acme-shop");
                assert_eq!(files, &["types/order.yaml", "trust.yaml", "(private)"]);
                assert_eq!(by.as_ref().map(|a| (a.name.as_str(), a.via.as_str())), Some(("Sam", "page")));
                assert_eq!((summary.as_deref(), commit.as_deref()), (Some("Accept: a word for Order"), Some("abc1234")), "the first save's");
                assert!(!outside);
            }
            e => panic!("{:?}", e),
        }
        match &got[1] {
            Event::ProposalAccepted { files, .. } => assert_eq!(files, &["types/order.yaml", "(private)"]),
            e => panic!("{:?}", e),
        }
        assert!(matches!(&got[2], Event::SpaceChanged { outside: true, by: None, summary: None, .. }));
    }

    /// 0.4.22: a flag's event names its definitions, a private one as `(private)`, and never the person's note.
    #[test]
    fn a_flags_event_hides_a_private_definitions_name() {
        let (dir, ont) = private_space("flag");
        let about = [("entity".to_string(), "Patron".to_string()), ("entity".to_string(), "Engagement".to_string()), ("word".to_string(), "quiet hours".to_string())];
        let (hook, got) = catch();
        scoped(Some(&hook), None, || {
            emit(&dir, answer_flagged("f-20261216-1", "Priya Shah via page", &about, &ont));
            emit(&dir, flag_closed("f-20261216-1", "Sam Lee via page", "fixed"));
        });
        let got = got.lock().unwrap().clone();
        assert!(matches!(&got[0], Event::AnswerFlagged { about, by, .. } if about == &["(private)", "entity Engagement", "(private)"] && by.name == "Priya Shah" && by.via == "page"), "{:?}", got[0]);
        assert_eq!((got[1].kind(), got[0].kind()), ("flag_closed", "answer_flagged"));
        let (hook, got) = catch_hook(true);
        scoped(Some(&hook), None, || emit(&dir, answer_flagged("f-20261216-1", "Priya Shah via page", &about, &ont)));
        assert!(matches!(&got.lock().unwrap()[0], Event::AnswerFlagged { about, .. } if about[0] == "entity Patron"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_event_reads_the_space_as_a_caller_without_private_unless_private_detail_is_asked() {
        let (dir, ont) = private_space("mask");
        let leaks = |e: &Event| {
            let line = serde_json::to_string(e).unwrap();
            ["Patron", "patron", "quiet hours", "bill_quietly", "margin_secret", "private/glossary"].into_iter().filter(|w| line.contains(w)).map(str::to_string).collect::<Vec<_>>()
        };
        let p = |file: &str, content: &str, summary: &str| crate::proposals::Proposal { id: "p-1".into(), via: "agent via MCP (token \"nightly\", made 5 Dec)".into(), summary: summary.into(), files: vec![crate::proposals::ProposedFile { file: file.into(), content: content.into(), before: String::new(), summary: String::new() }], ..Default::default() };
        let answer = |action: &str| serde_json::json!({ "action": action, "verdict": "fail", "results": [{ "id": "EN-009", "severity": "block", "passed": false }], "requires_approval_from": "" });
        let make = || {
            vec![
                // a private entity, by key
                created(&p("types/patron.yaml", "entity: Patron\ndescription: Who pays, quietly.\nprivate: true\n", "described Patron"), "", &ont),
                // a private word, in private/
                created(&p("private/glossary.yaml", "terms:\n  - term: quiet hours\n", "added the word \"quiet hours\" for Engagement"), "", &ont),
                // a private field on a shown entity, and a new private definition no set knows yet
                created(&p("types/engagement.yaml", "entity: Engagement\nproperties:\n  margin_secret: { type: number, private: true }\n", "described margin_secret"), "", &ont),
                created(&p("types/fee.yaml", "entity: Fee\nprivate: true\n", "added the entity Fee"), "", &ont),
                // a private action's check
                check(&answer("bill_quietly"), "agent via MCP (token \"nightly\", made 5 Dec)", &ont).unwrap(),
                // a save of a file holding a private definition
                saved("Kim via page", &[("types/patron.yaml".into(), Some("entity: Patron\nprivate: true\n".into()))], "Changed the entity Patron", None, &[&ont]),
            ]
        };
        let (hook, got) = catch();
        scoped(Some(&hook), None, || {
            for e in make() {
                emit(&dir, e);
            }
        });
        let got = got.lock().unwrap().clone();
        assert_eq!(got.len(), 6);
        for e in &got {
            assert!(leaks(e).is_empty(), "{:?} in {}", leaks(e), serde_json::to_string(e).unwrap());
        }
        assert!(matches!(&got[0], Event::ProposalCreated { files, summary, .. } if files == &["(private)"] && summary == PRIVATE_CHANGE), "{:?}", got[0]);
        assert!(matches!(&got[3], Event::ProposalCreated { files, summary, .. } if files == &["(private)"] && summary == PRIVATE_CHANGE), "a new private definition: {:?}", got[3]);
        assert!(matches!(&got[4], Event::CheckBlocked { action, failed, .. } if action == "(private)" && failed == &["EN-009"]), "{:?}", got[4]);
        assert!(matches!(&got[5], Event::SpaceChanged { files, summary: Some(s), .. } if files == &["(private)"] && s == PRIVATE_CHANGE), "{:?}", got[5]);
        // asked for: the words as written
        let (hook, got) = catch_hook(true);
        scoped(Some(&hook), None, || {
            for e in make() {
                emit(&dir, e);
            }
        });
        let got = got.lock().unwrap().clone();
        assert!(matches!(&got[0], Event::ProposalCreated { files, summary, .. } if files == &["types/patron.yaml"] && summary == "described Patron"));
        assert!(matches!(&got[1], Event::ProposalCreated { files, .. } if files == &["private/glossary.yaml"]));
        assert!(matches!(&got[4], Event::CheckBlocked { action, .. } if action == "bill_quietly"));
        // a shown definition reads as written either way
        let (hook, got) = catch();
        scoped(Some(&hook), None, || emit(&dir, created(&p("types/client.yaml", "entity: Client\ndescription: Who we work for.\n", "added the entity Client"), "", &ont)));
        assert!(matches!(&got.lock().unwrap()[0], Event::ProposalCreated { files, summary, .. } if files == &["types/client.yaml"] && summary == "added the entity Client"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_private_definition_is_masked_however_its_yaml_spells_private() {
        // re-check of the 0.4.5 review, 1: every spelling Lorefile reads as private
        let spellings = [
            ("types/shadow.yaml", "entity: Shadow\n\"private\": true\nproperties:\n  shadow_id: { type: string, key: true }\n"),
            ("types/gloom.yaml", "entity: Gloom\nprivate:  true # keep it home\n"),
            ("actions/skim_cash.yaml", "action: skim_cash\n'private': true\ninputs:\n  engagement: { type: Engagement }\n"),
            ("types/murk.yaml", "{entity: Murk, description: Dark.,   private:   true, properties: {murk_id: {type: string, key: true}}}\n"),
            ("types/dusk.yaml", "entity: Dusk\nprivate: True\n"),
            ("types/fog.yaml", "entity: Fog\nproperties:\n  fee: { type: number, \"private\" : true }\n"),
        ];
        for (_, text) in &spellings {
            assert!(marks_private(text), "{}", text);
        }
        for text in ["entity: Open\ndescription: We keep it private.\n", "entity: Open\nprivate: false\n", "entity: Open\n"] {
            assert!(!marks_private(text), "{}", text);
        }
        assert!(marks_private("entity: [unclosed\nprivate stuff"), "a text that isn't YAML and says private counts");
        let (dir, ont) = private_space("spellings");
        let (hook, got) = catch();
        scoped(Some(&hook), None, || {
            for (file, text) in &spellings {
                let p = crate::proposals::Proposal { id: "p-1".into(), via: "agent via MCP (token \"nightly\", made 5 Dec)".into(), summary: format!("changed {}", file), files: vec![crate::proposals::ProposedFile { file: file.to_string(), content: text.to_string(), before: String::new(), summary: String::new() }], ..Default::default() };
                emit(&dir, created(&p, "", &ont));
                emit(&dir, accepted("p-1", "Sam via page", None, &[(file.to_string(), text.to_string())], false, &ont));
            }
        });
        let got = got.lock().unwrap();
        assert_eq!(got.len(), spellings.len() * 2);
        for e in got.iter() {
            let line = serde_json::to_string(e).unwrap();
            for (file, _) in &spellings {
                assert!(!line.contains(file), "{} in {}", file, line);
            }
            assert!(line.contains("\"files\":[\"(private)\"]"), "{}", line);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_panic_drops_what_was_collected_and_the_next_scope_is_clean() {
        let (hook, got) = catch();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scoped(Some(&hook), None, || {
                emit(Path::new("/x/shop"), outside());
                panic!("boom");
            })
        }));
        assert!(r.is_err());
        scoped(Some(&hook), None, || emit(Path::new("/x/shop"), reopened("p-2", "Sam via page")));
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind(), "proposal_reopened");
    }

    #[test]
    fn a_callback_may_call_back_in() {
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let g = got.clone();
        let inner = Hook { sink: Arc::new(move |e: &Event| g.lock().unwrap().push(format!("inner {}", e.kind()))), private: false };
        let g = got.clone();
        let outer = Hook {
            sink: Arc::new(move |e: &Event| {
                g.lock().unwrap().push(format!("outer {}", e.kind()));
                // the host's callback calls the library again: its own scope, told at its own end
                scoped(Some(&inner), None, || emit(Path::new("/x/shop"), outside()));
            }),
            private: false,
        };
        scoped(Some(&outer), None, || emit(Path::new("/x/shop"), dismissed("p-3", "Sam via page")));
        assert_eq!(*got.lock().unwrap(), ["outer proposal_dismissed", "inner space_changed"]);
    }

    #[test]
    fn an_actor_names_how_it_came_and_its_token_beside_the_whole_label() {
        let a = actor("agent via MCP (token \"nightly\", made 5 Dec) as support-agent");
        assert_eq!((a.name.as_str(), a.via.as_str(), a.token.as_deref(), a.known_by.as_str()), ("support-agent", "token", Some("nightly"), "connection"));
        assert_eq!(a.label, "agent via MCP (token \"nightly\", made 5 Dec)");
        let a = actor("agent via MCP (token \"nightly\", made 5 Dec)");
        assert_eq!((a.name.as_str(), a.via.as_str(), a.known_by.as_str()), ("nightly", "token", "said"));
        let a = actor("agent via MCP (connection \"ChatGPT\", approved 27 Nov)");
        assert_eq!((a.name.as_str(), a.via.as_str(), a.token.as_deref()), ("ChatGPT", "connection", Some("ChatGPT")));
        assert_eq!((actor("agent via MCP (Claude Code)").name.as_str(), actor("agent via MCP (Claude Code)").via.as_str()), ("Claude Code", "client"));
        assert_eq!((actor("agent via MCP").name.as_str(), actor("agent via MCP").via.as_str()), ("agent", "client"));
        assert_eq!((actor("agent via library (shop-assistant)").name.as_str(), actor("agent via library (shop-assistant)").via.as_str()), ("shop-assistant", "library"));
        assert_eq!((actor("Sam via library (assistant)").name.as_str(), actor("Sam via library (assistant)").via.as_str()), ("Sam", "library"));
        assert_eq!((actor("Kim via page").name.as_str(), actor("Kim via page").via.as_str(), actor("Kim via page").token), ("Kim", "page", None));
        assert_eq!(actor("person via page").via, "page");
        assert_eq!(actor("Sam via CLI").via, "cli");
        assert_eq!(actor("agent via API").via, "api");
    }

    #[test]
    fn a_check_event_says_who_asked_and_splits_what_failed_from_what_warned() {
        let j = serde_json::json!({ "action": "refund_order", "verdict": "fail", "requires_approval_from": "Finance lead",
            "caller": { "name": "support-agent", "known_by": "connection", "allowed": true },
            "results": [
                { "id": "RT-002", "severity": "block", "passed": false },
                { "id": "RT-002", "severity": "block", "passed": false },
                { "id": "RT-003", "severity": "warn", "passed": false },
                { "id": "RT-004", "severity": "info", "passed": false },
                { "id": "RT-005", "severity": "block", "passed": true },
                { "id": "RT-006", "severity": "block", "passed": false, "error": "no rows" }
            ] });
        let ont = Ontology::default();
        match check(&j, "agent via MCP (token \"reader\", made 5 Dec)", &ont).unwrap() {
            Event::CheckBlocked { action, actor, caller, known_by, verdict, failed, warned, requires_approval_from, .. } => {
                assert_eq!(action, "refund_order");
                assert_eq!((actor.via.as_str(), actor.token.as_deref()), ("token", Some("reader")));
                assert_eq!(caller.as_deref(), Some("support-agent"));
                assert_eq!(known_by.as_deref(), Some("connection"));
                assert_eq!(verdict, "fail");
                assert_eq!(failed, ["RT-002", "RT-006"]);
                assert_eq!(warned, ["RT-003"]);
                assert_eq!(requires_approval_from, "Finance lead");
            }
            e => panic!("{:?}", e),
        }
        for (verdict, kind) in [("pass", "check_passed"), ("warn", "check_passed"), ("unknown", "check_blocked")] {
            assert_eq!(check(&serde_json::json!({ "action": "a", "verdict": verdict, "results": [] }), "person via page", &ont).unwrap().kind(), kind);
        }
        assert!(check(&serde_json::json!({ "error": "no" }), "agent via MCP", &ont).is_none());
    }

    #[test]
    fn an_event_serializes_with_its_kind_first() {
        let mut e = created(&crate::proposals::Proposal { id: "p-1".into(), file: "types/order.yaml".into(), via: "agent via MCP (Claude Code)".into(), summary: "proposed a note on Order".into(), ..Default::default() }, "", &Ontology::default());
        e.set_space("acme-shop");
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.starts_with(r##"{"kind":"proposal_created","space":"acme-shop","id":"p-1","actor":{"name":"Claude Code","via":"client","token":null,"label":"agent via MCP (Claude Code)","known_by":"said"},"files":["types/order.yaml"],"summary":"proposed a note on Order","for":[],"page":"#review/p-1","at":""##), "{}", line);
    }

    #[test]
    fn the_events_log_goes_outside_the_folder_or_in_lorefile_as_events_jsonl_and_never_through_a_link() {
        let dir = std::env::temp_dir().join(format!("lorefile-events-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shop/.lorefile")).unwrap();
        let shop = dir.join("shop");
        assert!(log_path_refusal(&shop, &dir.join("events.jsonl")).is_none());
        assert!(log_path_refusal(&shop, &shop.join(".lorefile/events.jsonl")).is_none());
        assert!(log_path_refusal(&shop, &shop.join("events.jsonl")).unwrap().contains("inside the served folder"));
        assert!(log_path_refusal(&shop, &shop.join("types/../events.jsonl")).is_some());
        assert!(log_path_refusal(&shop, &shop).is_some());
        // Lorefile's own files under .lorefile/ (0.4.5 review, security 6)
        for own in ["tokens.json", "auth.toml", "oauth.json", "activity.jsonl", "events.json"] {
            assert!(log_path_refusal(&shop, &shop.join(".lorefile").join(own)).unwrap().contains("events.jsonl only"), "{}", own);
        }
        // a link planted where the log goes, even one that leads outside the folder
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("marker.txt"), shop.join(".lorefile/events.jsonl")).unwrap();
            assert!(log_path_refusal(&shop, &shop.join(".lorefile/events.jsonl")).unwrap().contains("is a link"));
            assert!(jsonl(shop.join(".lorefile/events.jsonl")).is_err());
            assert!(!dir.join("marker.txt").exists(), "nothing written through the link");
            // `.lorefile` itself a link (0.4.8)
            std::fs::create_dir_all(dir.join("other")).unwrap();
            std::os::unix::fs::symlink(&dir, dir.join("other/.lorefile")).unwrap();
            assert!(log_path_refusal(&dir.join("other"), &dir.join("other/.lorefile/events.jsonl")).unwrap().contains(".lorefile is a link"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_events_log_that_cant_be_opened_stops_the_start_and_one_that_can_is_this_users_only() {
        let dir = std::env::temp_dir().join(format!("lorefile-events-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(jsonl(dir.join("no/such/folder/events.jsonl")).is_err());
        let sink = jsonl(dir.join("events.jsonl")).unwrap();
        assert!(dir.join("events.jsonl").is_file(), "made at start, before any event");
        sink(&outside());
        assert_eq!(std::fs::read_to_string(dir.join("events.jsonl")).unwrap().lines().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join("events.jsonl")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// 0.4.23: a suggestion's event says who it waits for and where it is on the page; one on an unowned entity
    /// falls to its area's people; one about a private definition names no owner, unless private detail was asked.
    #[test]
    fn a_suggestion_says_who_it_waits_for_and_a_private_one_names_nobody() {
        let dir = crate::needs::acme_for_tests("events");
        let ont = crate::load_ontology(&dir).unwrap().0;
        let sams = crate::needs::suggestion_for_tests(&dir, "p-20261215-1", "logic/metrics.yaml", "Impressions in a week.", "Impressions in a week, Monday to Sunday.");
        let unowned = crate::needs::suggestion_for_tests(&dir, "p-20261215-2", "types/campaign.yaml", "One ad campaign.", "One ad campaign, on one network.");
        let secret = crate::needs::suggestion_for_tests(&dir, "p-20261215-3", "logic/secret.yaml", "What we keep on a campaign.", "What we keep, after fees.");
        let (hook, got) = catch();
        scoped(Some(&hook), None, || {
            for p in [&sams, &unowned, &secret] {
                emit(&dir, created(p, "", &ont));
            }
        });
        let got = got.lock().unwrap().clone();
        let line = serde_json::to_value(&got[0]).unwrap();
        assert_eq!((line["for"].clone(), line["page"].as_str()), (serde_json::json!(["Sam Lee"]), Some("#review/p-20261215-1")), "{}", line);
        assert!(matches!(&got[1], Event::ProposalCreated { waits_for, .. } if waits_for == &["Priya Shah", "Dana Reyes"]), "{:?}", got[1]);
        assert!(matches!(&got[2], Event::ProposalCreated { waits_for, summary, .. } if waits_for.is_empty() && summary == PRIVATE_CHANGE), "{:?}", got[2]);
        let (hook, got) = catch_hook(true);
        scoped(Some(&hook), None, || emit(&dir, created(&secret, "", &ont)));
        assert!(matches!(&got.lock().unwrap()[0], Event::ProposalCreated { waits_for, .. } if waits_for == &["Sam Lee"]));
        // nobody listening: nothing is laid over the space for it
        assert!(matches!(created(&sams, "", &ont), Event::ProposalCreated { waits_for, .. } if waits_for.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.23: Ask for review and its answer, each one event; a note that names a private definition is held back.
    #[test]
    fn a_review_asked_and_answered_says_whom_it_waits_for_and_keeps_private_words_out() {
        let dir = crate::needs::acme_for_tests("review");
        let ont = crate::load_ontology(&dir).unwrap().0;
        let (hook, got) = catch();
        scoped(Some(&hook), None, || {
            emit(&dir, review_asked("priyashah", "Priya Shah via page", 3, "Partner link and the weekly number, for the board pack.", &ont));
            emit(&dir, review_answered("priyashah", "samlee at acme.example via page", "Priya Shah via page", "part", 1, "margin_secret is not ours to change", &ont));
            emit(&dir, review_answered("priyashah", "Priya Shah via page", "Sam Lee via page", "not_now", 3, "", &ont));
        });
        let got = got.lock().unwrap().clone();
        let asked = serde_json::to_value(&got[0]).unwrap();
        assert_eq!(asked["kind"], "review_asked");
        assert_eq!((asked["id"].as_str(), asked["person"].as_str(), asked["saves"].as_u64(), asked["page"].as_str(), asked["for"].clone()), (Some("draft-priyashah"), Some("Priya Shah"), Some(3), Some("#publish/of:priyashah"), serde_json::json!([])), "{}", asked);
        assert_eq!(asked["says"], "Partner link and the weekly number, for the board pack.");
        let part = serde_json::to_value(&got[1]).unwrap();
        assert_eq!((part["answer"].as_str(), part["left"].as_u64(), part["page"].as_str()), (Some("part"), Some(1), Some("#publish")));
        // the asker signed in as the person the space names: `for` says the name, `person` the sign-in
        assert_eq!((part["for"].clone(), part["person"].as_str()), (serde_json::json!(["Sam Lee"]), Some("samlee at acme.example")), "{}", part);
        assert_eq!(part["why"], crate::flags::PRIVATE_NOTE, "{}", part);
        assert!(!serde_json::to_string(&got).unwrap().contains("margin_secret"));
        assert!(matches!(&got[2], Event::ReviewAnswered { answer, waits_for, by, .. } if answer == "not_now" && waits_for == &["Priya Shah"] && by.name == "Sam Lee"));
        let (hook, got) = catch_hook(true);
        scoped(Some(&hook), None, || emit(&dir, review_answered("priyashah", "Priya Shah", "Sam Lee", "part", 1, "margin_secret is not ours to change", &ont)));
        assert!(matches!(&got.lock().unwrap()[0], Event::ReviewAnswered { why, .. } if why.contains("margin_secret")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
