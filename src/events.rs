//! Events for a host (#74): a typed record of what happened in a space, beside the activity log.
//!
//! The code that writes `.lorefile/activity.jsonl` (`proposals::log`) emits an [`Event`] beside
//! each line about a proposal (`emit`); a save emits [`Event::SpaceChanged`] where it writes
//! (`edit::apply`, `apply_files`, `grade`); a check emits once its answer is scrubbed for the caller
//! (`mcp::Server::call_tool`); a server emits `token_used` and a change made outside
//! (`spaces::Slot`). Nothing is told while it happens: `emit` only collects, on this thread, into
//! the innermost `scoped` call, and the events are told to the host's callback once that call is
//! done (a library call, an MCP message, an HTTP request after its answer was sent), so a callback
//! never runs inside a lock Lorefile holds and never before the write or answer is complete.
//! With no scope open (the command line, a test) an event goes nowhere.
//!
//! `tests/events_sites.rs` pairs every `proposals::log(` with an `events::emit(` beside it, or
//! with a `// event:` note saying where its event comes from or why it has none.

use crate::api::{Actor, Event};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The host's callback.
pub type Sink = Arc<dyn Fn(&Event) + Send + Sync>;

/// How a scope names the space an event happened in, from the space's folder; `None` falls back
/// to the folder's name.
pub type Namer = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// A callback that a type deriving `Debug` can hold (`McpOptions`).
#[derive(Clone)]
pub struct Hook(pub Sink);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a callback")
    }
}

struct Scope {
    sink: Sink,
    namer: Option<Namer>,
    pending: Vec<(PathBuf, Event)>,
}

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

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

/// Whether a scope is open on this thread: building an event that costs something (a check's,
/// read back from its answer) is skipped when nobody would be told.
pub fn listening() -> bool {
    SCOPES.try_with(|s| s.try_borrow().is_ok_and(|s| !s.is_empty())).unwrap_or(false)
}

/// Run `f` collecting what it emits, then tell `sink` each event, in order. With no sink, `f`
/// runs as it is (what it emits goes to a scope around it, if any). A panic in `f` drops what was
/// collected.
pub fn scoped<T>(sink: Option<&Sink>, namer: Option<Namer>, f: impl FnOnce() -> T) -> T {
    let Some(sink) = sink else { return f() };
    SCOPES.with(|s| s.borrow_mut().push(Scope { sink: sink.clone(), namer, pending: Vec::new() }));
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
        tell(&scope.sink, scope.namer.as_ref(), scope.pending);
    }
    out
}

/// Tell what the innermost scope has collected so far, now: `serve_lines` calls it after each
/// reply, so a session that runs for hours tells each message's events as it goes.
pub fn flush() {
    let taken = SCOPES.with(|s| s.borrow_mut().last_mut().map(|top| (top.sink.clone(), top.namer.clone(), std::mem::take(&mut top.pending))));
    if let Some((sink, namer, pending)) = taken {
        tell(&sink, namer.as_ref(), pending);
    }
}

fn tell(sink: &Sink, namer: Option<&Namer>, pending: Vec<(PathBuf, Event)>) {
    for ev in settle(pending, namer) {
        sink(&ev);
    }
}

/// The events as they are told: a file under `private/` read as `(private)`; one
/// [`Event::SpaceChanged`] per space per scope for its saves (an accept that also wrote grades is
/// one save), and one for a change made outside; each named by its space.
pub fn settle(pending: Vec<(PathBuf, Event)>, namer: Option<&Namer>) -> Vec<Event> {
    let mut out: Vec<(PathBuf, Event)> = Vec::new();
    for (root, mut ev) in pending {
        if let Some(files) = ev.files_mut() {
            let mut shown: Vec<String> = Vec::new();
            for f in files.iter() {
                let f = if crate::private::under_private(f) { crate::private::PLACEHOLDER.to_string() } else { f.clone() };
                if !shown.contains(&f) {
                    shown.push(f);
                }
            }
            *files = shown;
        }
        if let Event::SpaceChanged { outside, files, .. } = &ev {
            let same = out.iter_mut().find(|(r, e)| *r == root && matches!(e, Event::SpaceChanged { outside: o, .. } if o == outside));
            if let Some((_, Event::SpaceChanged { files: had, .. })) = same {
                for f in files {
                    if !had.contains(f) {
                        had.push(f.clone());
                    }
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

/// Who proposed something, from the author the activity log records (`agent via MCP (token
/// "nightly", made 5 Dec) as support-agent`).
pub fn actor(who: &str) -> Actor {
    let (label, bound) = crate::mcp::split_via(who);
    match bound {
        Some(name) => Actor { name: name.to_string(), via: label.to_string(), known_by: "connection".into() },
        None => {
            let name = if label.starts_with("agent via ") || label == "agent" {
                let n = crate::review::agent_label(label);
                if n == "An agent" { "agent".to_string() } else { n }
            } else {
                // a person's import: `Sam via library (assistant)`, `Sam via CLI`, `Sam`
                label.split(" via ").next().unwrap_or(label).trim().to_string()
            };
            Actor { name, via: label.to_string(), known_by: "said".into() }
        }
    }
}

/// A proposal queued, read from its record; `fallback` says what it changes when it has no summary.
pub fn created(p: &crate::proposals::Proposal, fallback: &str) -> Event {
    let files: Vec<String> = p.parts().into_iter().map(|(f, _, _)| f).collect();
    let files = if files.is_empty() && !p.file.is_empty() { vec![p.file.clone()] } else { files };
    let summary = if p.summary.trim().is_empty() { fallback.to_string() } else { p.summary.clone() };
    Event::ProposalCreated { space: String::new(), id: p.id.clone(), actor: actor(&p.via), files, summary, at: now() }
}

/// A proposal accepted and written.
pub fn accepted(id: &str, by: &str, commit: Option<String>, files: Vec<String>, partial: bool) -> Event {
    Event::ProposalAccepted { space: String::new(), id: id.to_string(), by: by.to_string(), commit, files, partial, at: now() }
}

/// One approver of several (preview `origin-policy@1`).
pub fn approved(id: &str, by: &str, approvals: usize, needed: usize) -> Event {
    Event::ProposalApproved { space: String::new(), id: id.to_string(), by: by.to_string(), approvals, needed, at: now() }
}

/// Set aside (`reopened: false`), or waiting again (`true`).
pub fn dismissed(id: &str, by: &str, reopened: bool) -> Event {
    Event::ProposalDismissed { space: String::new(), id: id.to_string(), by: by.to_string(), reopened, at: now() }
}

/// A save Lorefile made: who and which files.
pub fn saved(by: &str, files: Vec<String>) -> Event {
    Event::SpaceChanged { space: String::new(), files, by: Some(by.to_string()), outside: false, at: now() }
}

/// A change made outside Lorefile, noticed.
pub fn outside() -> Event {
    Event::SpaceChanged { space: String::new(), files: Vec::new(), by: None, outside: true, at: now() }
}

/// A named token or OAuth connection in use: `via` is `token` or `connection`.
pub fn token_used(token: &str, via: &str, level: &str) -> Event {
    Event::TokenUsed { token: token.to_string(), via: via.to_string(), level: level.to_string(), at: now() }
}

/// The webhook dropped `count` events.
#[cfg_attr(not(feature = "webhook"), allow(dead_code))]
pub fn dropped(count: u64) -> Event {
    Event::EventsDropped { count, at: now() }
}

/// A check's event, from its answer as the caller got it (scrubbed of what they may not see):
/// `None` for an answer that is no check.
pub fn check(answer: &serde_json::Value) -> Option<Event> {
    let verdict = answer.get("verdict")?.as_str()?.to_string();
    let action = answer.get("action")?.as_str()?.to_string();
    let mut rules: Vec<String> = Vec::new();
    for r in answer.get("results").and_then(|r| r.as_array()).into_iter().flatten() {
        let failed = r["passed"].as_bool() == Some(false) || !r["error"].is_null();
        let counts = !r["error"].is_null() || matches!(r["severity"].as_str(), Some("block") | Some("warn"));
        let id = r["id"].as_str().unwrap_or("").to_string();
        if failed && counts && !id.is_empty() && !rules.contains(&id) {
            rules.push(id);
        }
    }
    let caller = answer.get("caller").filter(|c| c.is_object());
    let caller_name = caller.and_then(|c| c["name"].as_str()).map(str::to_string);
    let known_by = caller.and_then(|c| c["known_by"].as_str()).map(str::to_string);
    let requires_approval_from = answer["requires_approval_from"].as_str().unwrap_or("").to_string();
    let at = now();
    let space = String::new();
    Some(if matches!(verdict.as_str(), "fail" | "unknown") {
        Event::CheckBlocked { space, action, caller: caller_name, known_by, verdict, rules, requires_approval_from, at }
    } else {
        Event::CheckPassed { space, action, caller: caller_name, known_by, verdict, rules, requires_approval_from, at }
    })
}

/// `lorefile serve --events-log <file>`: one JSON line per event, appended (as `activity.jsonl`
/// is), the file opened for each event so it may be rotated while the server runs. A line that
/// can't be written is skipped: the log is the owner's, and the server answers on.
pub fn jsonl(path: PathBuf) -> Sink {
    let one = std::sync::Mutex::new(());
    Arc::new(move |e: &Event| {
        let Ok(line) = serde_json::to_string(e) else { return };
        let _held = one.lock().unwrap_or_else(|p| p.into_inner());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write;
            let _ = writeln!(f, "{}", line);
        }
    })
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

/// Where `--events-log` may write: anywhere outside the served folder, or under a `.lorefile/`
/// folder inside it, never as a file of a space (Share would push it, and git would see it).
pub fn log_path_refusal(served: &Path, log: &Path) -> Option<String> {
    let served = resolved(served);
    let log = resolved(log);
    if log.is_dir() {
        return Some(format!("--events-log {} is a folder; give it a file", log.display()));
    }
    let Ok(inside) = log.strip_prefix(&served) else { return None };
    if inside.components().any(|c| c.as_os_str() == ".lorefile") {
        return None;
    }
    Some(format!("--events-log {} is inside the served folder {}, where it would sit beside the space's files (Share would push it): put it outside the folder, or under its .lorefile/", log.display(), served.display()))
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
    use std::sync::Mutex;

    fn catch() -> (Sink, Arc<Mutex<Vec<Event>>>) {
        let got: Arc<Mutex<Vec<Event>>> = Arc::default();
        let g = got.clone();
        (Arc::new(move |e: &Event| g.lock().unwrap().push(e.clone())), got)
    }

    #[test]
    fn nothing_is_told_until_the_scope_ends_and_nothing_without_one() {
        emit(Path::new("/x/shop"), outside());
        assert!(!listening());
        let (sink, got) = catch();
        let seen_inside = scoped(Some(&sink), None, || {
            assert!(listening());
            emit(Path::new("/x/shop"), dismissed("p-1", "Sam", false));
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
        let (sink, got) = catch();
        scoped(Some(&sink), Some(Arc::new(|_: &Path| Some("acme-shop".to_string()))), || {
            emit(Path::new("/x/shop"), saved("Sam", vec!["types/order.yaml".into()]));
            emit(Path::new("/x/shop"), accepted("p-1", "Sam", None, vec!["types/order.yaml".into(), "private/secret.yaml".into()], false));
            emit(Path::new("/x/shop"), saved("Sam", vec!["trust.yaml".into(), "private/a.yaml".into(), "private/b.yaml".into()]));
            emit(Path::new("/x/shop"), outside());
        });
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 3, "{:?}", got);
        match &got[0] {
            Event::SpaceChanged { space, files, by, outside, .. } => {
                assert_eq!(space, "acme-shop");
                assert_eq!(files, &["types/order.yaml", "trust.yaml", "(private)"]);
                assert_eq!(by.as_deref(), Some("Sam"));
                assert!(!outside);
            }
            e => panic!("{:?}", e),
        }
        match &got[1] {
            Event::ProposalAccepted { files, .. } => assert_eq!(files, &["types/order.yaml", "(private)"]),
            e => panic!("{:?}", e),
        }
        assert!(matches!(&got[2], Event::SpaceChanged { outside: true, by: None, .. }));
    }

    #[test]
    fn a_panic_drops_what_was_collected_and_the_next_scope_is_clean() {
        let (sink, got) = catch();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scoped(Some(&sink), None, || {
                emit(Path::new("/x/shop"), outside());
                panic!("boom");
            })
        }));
        assert!(r.is_err());
        scoped(Some(&sink), None, || emit(Path::new("/x/shop"), dismissed("p-2", "Sam", true)));
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind(), "proposal_dismissed");
    }

    #[test]
    fn a_callback_may_call_back_in() {
        let got: Arc<Mutex<Vec<String>>> = Arc::default();
        let g = got.clone();
        let inner: Sink = Arc::new(move |e: &Event| g.lock().unwrap().push(format!("inner {}", e.kind())));
        let g = got.clone();
        let outer: Sink = Arc::new(move |e: &Event| {
            g.lock().unwrap().push(format!("outer {}", e.kind()));
            // the host's callback calls the library again: its own scope, told at its own end
            scoped(Some(&inner), None, || emit(Path::new("/x/shop"), outside()));
        });
        scoped(Some(&outer), None, || emit(Path::new("/x/shop"), dismissed("p-3", "Sam", false)));
        assert_eq!(*got.lock().unwrap(), ["outer proposal_dismissed", "inner space_changed"]);
    }

    #[test]
    fn an_actor_is_the_bound_caller_else_the_agents_own_name() {
        let a = actor("agent via MCP (token \"nightly\", made 5 Dec) as support-agent");
        assert_eq!((a.name.as_str(), a.via.as_str(), a.known_by.as_str()), ("support-agent", "agent via MCP (token \"nightly\", made 5 Dec)", "connection"));
        let a = actor("agent via MCP (token \"nightly\", made 5 Dec)");
        assert_eq!((a.name.as_str(), a.known_by.as_str()), ("nightly", "said"));
        assert_eq!(actor("agent via library (shop-assistant)").name, "shop-assistant");
        assert_eq!(actor("agent via MCP (connection \"ChatGPT\", approved 27 Nov)").name, "ChatGPT");
        assert_eq!(actor("agent via MCP").name, "agent");
        assert_eq!(actor("Sam via library (assistant)").name, "Sam");
    }

    #[test]
    fn a_check_event_is_blocked_for_fail_and_unknown_and_lists_each_rule_once() {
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
        match check(&j).unwrap() {
            Event::CheckBlocked { action, caller, known_by, verdict, rules, requires_approval_from, .. } => {
                assert_eq!(action, "refund_order");
                assert_eq!(caller.as_deref(), Some("support-agent"));
                assert_eq!(known_by.as_deref(), Some("connection"));
                assert_eq!(verdict, "fail");
                assert_eq!(rules, ["RT-002", "RT-003", "RT-006"]);
                assert_eq!(requires_approval_from, "Finance lead");
            }
            e => panic!("{:?}", e),
        }
        for (verdict, kind) in [("pass", "check_passed"), ("warn", "check_passed"), ("unknown", "check_blocked")] {
            assert_eq!(check(&serde_json::json!({ "action": "a", "verdict": verdict, "results": [] })).unwrap().kind(), kind);
        }
        assert!(check(&serde_json::json!({ "error": "no" })).is_none());
    }

    #[test]
    fn an_event_serializes_with_its_kind_first() {
        let mut e = created(&crate::proposals::Proposal { id: "p-1".into(), file: "types/order.yaml".into(), via: "agent via MCP (Claude Code)".into(), summary: "proposed a note on Order".into(), ..Default::default() }, "");
        e.set_space("acme-shop");
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.starts_with(r#"{"kind":"proposal_created","space":"acme-shop","id":"p-1","actor":{"name":"Claude Code","via":"agent via MCP (Claude Code)","known_by":"said"},"files":["types/order.yaml"],"summary":"proposed a note on Order","at":""#), "{}", line);
    }

    #[test]
    fn the_events_log_goes_outside_the_folder_or_under_its_lorefile() {
        let dir = std::env::temp_dir().join(format!("lorefile-events-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shop/.lorefile")).unwrap();
        let shop = dir.join("shop");
        assert!(log_path_refusal(&shop, &dir.join("events.jsonl")).is_none());
        assert!(log_path_refusal(&shop, &shop.join(".lorefile/events.jsonl")).is_none());
        assert!(log_path_refusal(&shop, &shop.join("events.jsonl")).unwrap().contains("inside the served folder"));
        assert!(log_path_refusal(&shop, &shop.join("types/../events.jsonl")).is_some());
        assert!(log_path_refusal(&shop, &shop).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
