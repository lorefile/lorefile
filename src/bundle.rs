//! Many files as one proposal (specs/2026-11-28-readiness-build-spec.md, Part 7 "A bundle", and
//! Part 8: an import is a branch).
//!
//! Two things make one: the MCP tool `propose_bundle` (a list of files with their full text, up to
//! 500 files and 5 MB, plus a reason) and `lorefile import` onto a space that already has content.
//! Either way the whole set is compiled and checked as one first, then queued as **one** proposal,
//! committed on its own `imports/<id>` branch from `main`'s tip where the space's history is its
//! own (`crate::branch`). `main` and the folder stay as they are until a person accepts it in the
//! page; Accept merges the branch, as it does a proposal's.

use crate::edit::{self, Outcome};
use crate::ontology::{grouped, Ontology};
use crate::proposals::{self, Proposal, ProposedFile};
use crate::validate::{self, Level, Report};
use serde_json::{json, Value as Json};
use std::collections::HashSet;
use std::path::{Component, Path};

/// The most files one bundle holds.
pub const MAX_FILES: usize = 500;
/// The most text one bundle holds, all files together, unless a server allows more
/// (`lorefile serve --max-upload-mb`, #128: `check_size_within`, `queue_within`).
pub const MAX_BYTES: usize = 5 * 1024 * 1024;

/// A proposal made by `lorefile import`: it may carry `people.yaml` (the owners as teams).
pub const IMPORT: &str = "import";
/// A proposal made by `propose_bundle`.
pub const BUNDLE: &str = "bundle";

/// What queueing made.
pub struct Queued {
    pub proposal: Proposal,
    pub files: usize,
    pub warnings: usize,
    /// The warnings it adds, in words (0.4.14): what `propose_bundle`'s answer shows the agent, so it
    /// can fix them before a person reads the suggestion.
    pub added: Vec<validate::Diag>,
    /// The warnings that were already there in the files it sends and are still there (0.4.15): what an
    /// agent rewriting a definition has to hear too.
    pub still_open: Vec<validate::Diag>,
    /// Sent with `replaces` (0.4.18): questions it still asks are said as asked once, never "send it again".
    pub resent: bool,
    /// The same kind of warnings in definitions it doesn't touch (`elsewhere`, one line).
    pub elsewhere: Vec<validate::Diag>,
    /// The codes of the warnings the space had that it fixes (0.4.19), one per warning.
    pub fixes: Vec<&'static str>,
    pub stats: crate::ontology::Stats,
    /// The one-line summary: what the bundle adds.
    pub summary: String,
    /// The sentence saying the bundle gives `ontology.yaml` a higher `format:` (0.3.5), when it does.
    pub format: Option<String>,
    /// What it stops that went through before (0.4.34, `review::stops_more`): said in the answer, never warned.
    pub stops_more: Vec<String>,
    /// What the shapes its kinds build on say, and the rules elsewhere about the fields it writes about (0.4.35,
    /// `clash::check`): said in the answer, never warned.
    pub clash: crate::clash::Said,
    /// What it changes as a list, and what to do next (0.4.38), as every save's answer has them.
    pub changelist: Json,
    pub next_steps: Vec<Json>,
}

impl Queued {
    /// The title its maker gave it heads its list.
    pub fn titled(&mut self, title: &str) {
        if !title.trim().is_empty() && self.changelist.is_object() {
            self.changelist["title"] = json!(title.trim());
        }
    }
}

/// The size limits, in words, before anything is read further: at most `MAX_FILES` files and
/// `max_bytes` of text (`MAX_BYTES`, unless the server allows more, #128).
pub fn check_size_within(files: &[(String, String)], max_bytes: usize) -> Result<(), String> {
    if files.is_empty() {
        return Err("the bundle has no files".into());
    }
    if files.len() > MAX_FILES {
        return Err(format!("the bundle has {} files; one bundle holds at most {}. Split it into bundles of {} or fewer (by area works well), each its own proposal; nothing was queued", files.len(), MAX_FILES, MAX_FILES));
    }
    let bytes: usize = files.iter().map(|(_, t)| t.len()).sum();
    if bytes > max_bytes {
        return Err(format!("the bundle's files hold {:.1} MB of text together; one bundle holds at most {}. Split it into smaller bundles; nothing was queued", bytes as f64 / (1024.0 * 1024.0), size_words(max_bytes)));
    }
    Ok(())
}

/// `5 MB`, `512 KB`, `1.5 MB`: a limit as a person reads it.
pub fn size_words(bytes: usize) -> String {
    const MB: usize = 1024 * 1024;
    match bytes {
        b if b % MB == 0 => format!("{} MB", b / MB),
        b if b < MB && b % 1024 == 0 => format!("{} KB", b / 1024),
        b => format!("{:.1} MB", b as f64 / MB as f64),
    }
}

/// Each path relative to the space and inside it: no `..`, no absolute path, no `.git` or other
/// hidden part, no symbolic link on the way, only the YAML files a space holds, and never
/// `trust.yaml` (and `people.yaml` only for an import, which writes the owners as teams).
pub fn check_paths(root: &Path, files: &[(String, String)], people_ok: bool) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    // a space kept in a store (#72) has no folder, so no link on the way: its paths are fenced alone
    let bound = crate::store::is_bound(root);
    let root_c = if bound { root.to_path_buf() } else { root.canonicalize().map_err(|e| format!("the space's folder {}: {}", root.display(), e))? };
    for (path, text) in files {
        let raw = path.trim();
        if Path::new(raw).is_absolute() || raw.starts_with('/') || raw.starts_with('~') {
            return Err(format!("`{}`: paths are relative to the space, like types/gate.yaml", raw));
        }
        if Path::new(raw).components().any(|c| matches!(c, Component::ParentDir)) || raw.split(['/', '\\']).any(|p| p == "..") {
            return Err(format!("`{}`: a path may not contain `..`; it must stay inside the space", raw));
        }
        if raw.split(['/', '\\']).any(|p| p.eq_ignore_ascii_case(".git")) {
            return Err(format!("`{}`: nothing in a bundle goes into .git", raw));
        }
        let rel = edit::safe_rel_path(raw).map_err(|e| format!("`{}`: {}", raw, e))?;
        if edit::is_trust_file(&rel) {
            return Err(format!("`{}`: the grades file is written by Lorefile only; a person grades in the page", rel));
        }
        if edit::is_people_file(&rel) && !people_ok {
            return Err(format!("`{}`: people.yaml is written by Lorefile only (the People screen)", rel));
        }
        // no symbolic link anywhere on the way, even one that points back inside
        let mut probe = root_c.clone();
        for part in rel.split('/').filter(|_| !bound) {
            probe = probe.join(part);
            if std::fs::symlink_metadata(&probe).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                return Err(format!("`{}`: {} is a symbolic link; a bundle never writes through one", rel, probe.strip_prefix(&root_c).map(|p| p.display().to_string()).unwrap_or_default()));
            }
        }
        if !bound {
            edit::resolve_in_root(root, &rel).map_err(|e| format!("`{}`: {}", rel, e))?;
        }
        if text.trim().is_empty() {
            return Err(format!("`{}`: the file's text is empty", rel));
        }
        if !seen.insert(rel.clone()) {
            return Err(format!("`{}` is in the bundle twice", rel));
        }
        out.push((rel, text.clone()));
    }
    crate::onename::check(root, &Default::default(), out.iter().map(|(f, _)| f.as_str()))?;
    Ok(out)
}

/// "+12 entities · +1,046 links · −1 guardrail": what the bundle changes, counted.
fn change_words(before: &crate::ontology::Stats, after: &crate::ontology::Stats) -> String {
    let pairs = [
        ("entities", before.types, after.types),
        ("links", before.relationships, after.relationships),
        ("guardrails", before.constraints, after.constraints),
        ("actions", before.actions, after.actions),
        ("metrics", before.metrics, after.metrics),
        ("functions", before.functions, after.functions),
        ("words", before.glossary_terms, after.glossary_terms),
        ("sources", before.sources, after.sources),
    ];
    let parts: Vec<String> = pairs
        .iter()
        .filter(|(_, b, a)| a != b)
        .map(|(w, b, a)| if a > b { format!("+{} {}", grouped(a - b), w) } else { format!("−{} {}", grouped(b - a), w) })
        .collect();
    parts.join(" · ")
}

/// Compile the space with these files laid over it, check it as a whole, and queue it as one
/// proposal (kind `IMPORT` or `BUNDLE`), on an `imports/<id>` branch from `main`'s tip when
/// `branch` and the space's history is its own. Refused, with nothing queued, when the files
/// bring new errors.
#[allow(clippy::too_many_arguments)] // the space, the files, and who and why; a struct would only rename them
pub fn queue(ont: &Ontology, before: &Report, spaces_root: &Path, files: &[(String, String)], reason: &str, via: &str, summary: &str, kind: &str, branch: bool) -> Result<Queued, String> {
    queue_within(ont, before, spaces_root, files, reason, via, summary, kind, branch, MAX_BYTES, None, None)
}

/// `queue`, with at most `max_bytes` of text in the bundle (#128): a server that allows larger uploads. `hide`: the
/// private definitions its caller may not read, which what it stops (`stops_more`) never names (0.4.34 review), nor
/// what it may contradict (`parent_says`, `see_also`, 0.4.35). `around`: the other spaces its caller may open.
#[allow(clippy::too_many_arguments)] // `queue`'s, the limit and who asks
pub fn queue_within(ont: &Ontology, before: &Report, spaces_root: &Path, files: &[(String, String)], reason: &str, via: &str, summary: &str, kind: &str, branch: bool, max_bytes: usize, hide: Option<&crate::private::PrivateSet>, around: Option<&crate::clash::Around>) -> Result<Queued, String> {
    let root = ont.root.as_path();
    check_size_within(files, max_bytes)?;
    let files = check_paths(root, files, kind == IMPORT)?;
    // ontology.yaml with the format the space then needs, so the branch holds exactly what Accept writes
    let mut files = files;
    let mut raised = None;
    let (after_ont, after) = edit::compile_import_raised(root, &mut files, &mut raised).map_err(|e| format!("{:#}", e))?;
    let had = |d: &validate::Diag| before.diags.iter().any(|b| b.level == Level::Error && crate::validate::same(b, d));
    let new_errors: Vec<&validate::Diag> = after.errors().into_iter().filter(|d| !had(d)).collect();
    if !new_errors.is_empty() {
        let lines = crate::sheets::error_lines(&new_errors, &files);
        let more = if new_errors.len() > lines.len() { format!("\n… and {} more", new_errors.len() - lines.len()) } else { String::new() };
        return Err(format!("the space with these {} files does not compile, so nothing was queued ({} new error{}):\n{}{}", files.len(), new_errors.len(), if new_errors.len() == 1 { "" } else { "s" }, lines.join("\n"), more));
    }
    let rels: Vec<String> = files.iter().map(|(f, _)| f.clone()).collect();
    let existed = |d: &validate::Diag| before.diags.iter().any(|b| crate::validate::same(b, d) && b.file == d.file);
    let diagnostics: Vec<validate::Diag> = after.diags.iter().filter(|d| !existed(d)).cloned().collect();
    let warnings = diagnostics.iter().filter(|d| d.level == Level::Warning).count();
    let counted = change_words(&ont.stats(), &after_ont.stats());
    let summary = if summary.trim().is_empty() {
        if counted.is_empty() { format!("a bundle of {} files", grouped(files.len())) } else { format!("a bundle of {} files: {}", grouped(files.len()), counted) }
    } else {
        summary.to_string()
    };
    let out = Outcome { file: rels[0].clone(), files: rels.clone(), kind: kind.to_string(), name: format!("{} files", rels.len()), ok: true, diagnostics, fixes: edit::fixed_codes(before, &after), ..Default::default() };
    let parts: Vec<ProposedFile> = files.iter().map(|(f, t)| ProposedFile { file: f.clone(), content: t.clone(), before: crate::store::read(root, f).unwrap_or_default(), summary: String::new() }).collect();
    // what the space's policy asks of it, kept on the record as a single-file proposal keeps it, so
    // the answer can say it (re-check of 0.4.4 lane D, 2); Accept judges it again on today's files
    let asks = if crate::policy::guards(ont) { crate::policy::note(&crate::policy::judge(ont, &after_ont, kind != IMPORT)) } else { None };
    // what it adds by name, for an agent's error that names one (`review::waiting_hint`)
    let mut names: Vec<String> = after_ont.types.keys().filter(|n| ont.type_(n).is_none()).cloned().collect();
    names.extend(after_ont.metrics.keys().filter(|n| !ont.metrics.contains_key(*n)).cloned());
    names.extend(after_ont.sources.keys().filter(|n| !ont.sources.contains_key(*n)).cloned());
    let had: HashSet<String> = ont.relationships.iter().map(|r| r.qualified()).collect();
    names.extend(after_ont.relationships.iter().filter(|r| !had.contains(&r.qualified())).map(|r| r.name.clone()));
    names.sort();
    names.dedup();
    let whole = crate::review::compare_whole(ont, &after_ont);
    let loosens = !crate::review::lets_through(ont, &after_ont, &whole).is_empty();
    // a bundle always waits for a person: what it stops, it stops once accepted
    // and what it may contradict (0.4.35): what the shapes its kinds build on say, the rules elsewhere about its fields.
    // What its caller may not read is worked out once for both
    let held = crate::mcp::Server::held_for(&after_ont, hide);
    let stops_more = crate::review::stops_more(ont, &after_ont, &whole, crate::review::StopsFor { takes: crate::review::Takes::Accepted, hide: held.as_ref(), page: false });
    let clash = crate::mcp::Server::clash_of(ont, &after_ont, &files, held.as_ref(), around);
    let (changelist, next_steps) = crate::mcp::Server::list_and_steps(ont, &after_ont, &whole, &after.diags, held.as_ref(), around);
    // its counts the review's way, for Needs you (0.4.14): the review counts this same list
    let tally = crate::review::tally(&whole);
    let mut p = proposals::store_many(root, &parts, reason, via, &out, &summary, |p| {
        p.kind = kind.to_string();
        p.name = format!("{} files", rels.len());
        p.policy = asks;
        p.names = names;
        p.loosens = Some(loosens);
        p.tally = Some(tally);
        // its headline as its review gives it (0.4.16), so every place that names it says the same
        p.headline = Some(crate::review::policy_headline(p, ont, &after_ont, &whole).unwrap_or_else(|| crate::review::headline(p, &whole)));
    })?;
    if branch {
        proposals::open_branch_kind(root, spaces_root, &mut p, crate::branch::Kind::Import);
    }
    let why = if reason.trim().is_empty() { String::new() } else { format!(": {}", reason.trim()) };
    proposals::log(root, via, &format!("proposed {} (waiting for review){}", summary, why), &rels[0]);
    crate::events::emit(root, crate::events::created(&p, &summary, ont));
    let mut added: Vec<validate::Diag> = out.diagnostics.iter().filter(|d| d.level == Level::Warning).cloned().collect();
    // what it leaves out of date or says twice, against the space as it was (0.4.18, W177 to W180), counted too
    let asked = crate::self_check::of_change(ont, &after_ont);
    let warnings = warnings + asked.len();
    added.extend(asked);
    // already there, in what it sends, and still there: kept apart from what it adds (0.4.15)
    let was = |d: &validate::Diag| before.diags.iter().any(|b| crate::validate::same(b, d));
    let listed = |d: &validate::Diag| out.diagnostics.iter().any(|x| x.code == d.code && x.message == d.message);
    let touched = edit::Touched::Files(rels.clone());
    let mut still_open: Vec<validate::Diag> = after.diags.iter().filter(|d| d.level == Level::Warning && validate::agent_fixes(d) && was(d) && !listed(d) && touched.has(d)).cloned().collect();
    still_open.sort_by(|a, b| a.code.cmp(b.code));
    // the same kind in what it didn't touch, said in one line
    let elsewhere: Vec<validate::Diag> = validate::open_in_model(ont).into_iter().filter(|d| !touched.has(d)).collect();
    let fixes = out.fixes.clone();
    Ok(Queued { proposal: p, files: rels.len(), warnings, added, still_open, elsewhere, fixes, stats: after_ont.stats(), summary, format: raised.map(|r| r.words), resent: false, stops_more, clash, changelist, next_steps })
}

/// `propose_bundle`'s answer: what was queued, where, and what a person does next.
pub fn answer(q: &Queued, review: Option<String>, edit: edit::EditConfig) -> Json {
    let p = &q.proposal;
    let own = edit.reviewed && crate::review::person_behind(&p.via).is_some();
    let note = match (&p.policy, &p.branch) {
        // a change the space's policy denies: Accept can't land it, so the answer never says a person accepts it
        (Some(n), _) if !n.denied.is_empty() => {
            let said: Vec<&str> = n.denied.iter().map(|d| d.split(". A person can").next().unwrap_or(d).trim_end_matches('.')).collect();
            let on = p.branch.as_ref().map(|b| format!(", on its own branch {}", b)).unwrap_or_default();
            format!("the space's policy says so ({}): queued as one proposal, {}{}. Nothing was written, and Accept can't land it while the space's policy denies it; a person can make it their own decision by editing it on the page", said.join("; "), p.id, on)
        }
        (_, b) if own => format!("queued for review as one proposal, {}{}: nothing was written to main, which is what agents read; {}", p.id, b.as_ref().map(|b| format!(", on its own branch {}", b)).unwrap_or_default(), crate::mcp::Server::who_accepts(edit, p)),
        (_, Some(b)) => format!("queued for review as one proposal, {}, on its own branch {}: nothing was written to main, which is what agents read. A person accepts it in the web page (Agents › To review, or History › Branches); Accept merges it", p.id, b),
        (_, None) => format!("queued for review as one proposal, {}: nothing was written. A person accepts it in the web page (Agents › To review)", p.id),
    };
    // approvers the policy asks for: one Accept is not enough
    let note = match p.policy.as_ref().filter(|n| n.denied.is_empty()).and_then(|n| n.says.as_deref()) {
        Some(says) => format!("{}. {}", note, says.trim_end_matches('.')),
        None => note,
    };
    let mut j = json!({
        "ok": true,
        "written": false,
        "queued": p.id,
        "branch": p.branch,
        "files": q.files,
        "summary": q.summary,
        "warnings": q.warnings,
        "note": note,
    });
    if let Some(r) = review {
        j["review_at"] = json!(r);
    }
    if let Some(f) = &q.format {
        j["format"] = json!(f);
    }
    // what it fixes of the warnings the space had (0.4.19)
    if let Some(w) = edit::fixes_words(&q.fixes) {
        j["fixes"] = json!(w);
    }
    // what it stops that went through before (0.4.34, experimental): only when there is any
    if !q.stops_more.is_empty() {
        j["stops_more"] = json!(edit::stops_shown(&q.stops_more));
    }
    // what it may contradict (0.4.35, experimental): only when there is any
    q.clash.put(&mut j);
    // what it changes as a list, and what to do next (0.4.38, experimental)
    if !q.changelist.is_null() {
        j["changelist"] = crate::changelist::with_to_fix(&q.changelist, q.added.iter());
        j["show_user"] = json!(crate::changelist::markdown(&j["changelist"]));
    }
    if !q.next_steps.is_empty() {
        j["next_steps"] = json!(q.next_steps);
    }
    // the warnings it adds, in words (0.4.14): a count alone told an agent nothing to fix
    if !q.added.is_empty() {
        j["diagnostics"] = json!(q.added.iter().take(SHOWN_WARNINGS).map(edit::with_fix).collect::<Vec<_>>());
        if q.added.len() > SHOWN_WARNINGS {
            j["more_warnings"] = json!(q.added.len() - SHOWN_WARNINGS);
        }
        let asks = q.added.iter().filter(|d| crate::self_check::asks(d)).count();
        j["fix_first"] = if asks == q.added.len() {
            // only questions about what it means (W177 to W180, 0.4.18 review): looked at, never silenced
            json!(crate::self_check::asks_words(asks, if q.resent { None } else { Some(p.id.as_str()) }))
        } else {
            json!(format!(
                "{}. Fix each one you can from what you were told, never by inventing a table or a name: send the corrected files with propose_bundle again, with `replaces: \"{}\"`, so the person reviews only the corrected one. Tell the user which you left, and why.",
                match q.added.len() {
                    1 => "1 warning above".to_string(),
                    n if n <= SHOWN_WARNINGS => format!("{} warnings above", n),
                    n => format!("{} warnings: the first {} above, the rest counted in `more_warnings`", n, SHOWN_WARNINGS),
                },
                p.id
            ))
        };
    }
    // what was already wrong in the files it sends and is still there (0.4.15), apart from what it adds
    if !q.still_open.is_empty() {
        j["still_open"] = json!(q.still_open.iter().take(edit::SHOWN_STILL_OPEN).map(edit::with_fix).collect::<Vec<_>>());
        if q.still_open.len() > edit::SHOWN_STILL_OPEN {
            j["more_still_open"] = json!(q.still_open.len() - edit::SHOWN_STILL_OPEN);
        }
        let resend = format!("Send the corrected files with propose_bundle again, with `replaces: \"{}\"`, so the person reviews one suggestion.", p.id);
        j["fix_first"] = json!(match j["fix_first"].as_str() {
            // both kinds: one instruction, not two
            Some(_) => format!("{} warning{} above that it adds, and {} {} already in these files and still there (`still_open`). Fix each one you can from what you were told (each one's `fix` says how), never by inventing a table, a field, a key or a name, and tell the user which you left, and why. {}", q.added.len(), if q.added.len() == 1 { "" } else { "s" }, q.still_open.len(), if q.still_open.len() == 1 { "warning was" } else { "warnings were" }, resend),
            None => format!("{} {}", edit::still_open_words(q.still_open.len()), resend),
        });
        j["note"] = json!(format!("{}; {} already in these files {} still there (`still_open`): fix {} before you tell the user it is done", j["note"].as_str().unwrap_or("").trim_end_matches('.'), q.still_open.len(), if q.still_open.len() == 1 { "is" } else { "are" }, if q.still_open.len() == 1 { "it" } else { "them" }));
    }
    if let Some(w) = edit::elsewhere_line(&q.elsewhere) {
        j["elsewhere"] = json!(w);
    }
    j
}

/// How many of a bundle's warnings its answer lists: the rest are counted (`more_warnings`).
pub const SHOWN_WARNINGS: usize = 20;

#[cfg(test)]
mod tests {
    use super::*;

    fn space(tag: &str) -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-bundle-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        crate::spaces::write_starter(&dir).unwrap();
        dir
    }

    #[test]
    fn paths_stay_inside_the_space_and_are_yaml() {
        let dir = space("paths");
        let ok = |p: &str| check_paths(&dir, &[(p.to_string(), "entity: X\n".to_string())], false);
        assert!(ok("types/x.yaml").is_ok());
        for bad in ["../x.yaml", "/etc/x.yaml", "types/../../x.yaml", ".git/config.yaml", "types/.git/x.yaml", "types/x.txt", "data/x.yaml", "trust.yaml", "people.yaml", "~/x.yaml", ".hidden/x.yaml", "types\\x.yaml"] {
            assert!(ok(bad).is_err(), "{} must be refused", bad);
        }
        assert!(check_paths(&dir, &[("people.yaml".into(), "people: []\n".into())], true).is_ok(), "an import may write the owners as teams");
        assert!(check_paths(&dir, &[("types/x.yaml".into(), "a".into()), ("types/x.yaml".into(), "b".into())], false).is_err(), "twice");
        #[cfg(unix)]
        {
            let outside = dir.with_extension("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, dir.join("linked")).unwrap();
            let e = ok("linked/x.yaml").unwrap_err();
            assert!(e.contains("symbolic link"), "{}", e);
            std::os::unix::fs::symlink(dir.join("types"), dir.join("inside")).unwrap();
            assert!(ok("inside/x.yaml").unwrap_err().contains("symbolic link"), "not even one that points back inside");
            let _ = std::fs::remove_dir_all(&outside);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_are_written_with_thousands_separators() {
        let st = |types: usize, relationships: usize, constraints: usize| crate::ontology::Stats { types, relationships, constraints, actions: 0, sources: 0, glossary_terms: 0, metrics: 0, functions: 0, files: 0 };
        assert_eq!(change_words(&st(10, 5, 1200), &st(322, 1051, 1)), "+312 entities · +1,046 links · −1,199 guardrails");
        let mut counts: indexmap::IndexMap<&'static str, usize> = indexmap::IndexMap::new();
        counts.insert("entities", 1512);
        counts.insert("links", 1046);
        assert_eq!(crate::sheets::summary_line("sheets", &counts), "Import from sheets: 1,512 entities · 1,046 links");
        assert_eq!(crate::review::plural(1977, "change"), "1,977 changes", "the review's headline and History's Accept line");
        assert_eq!(crate::review::plural(1, "change"), "1 change");
    }

    #[test]
    fn the_limits_are_said_in_words() {
        let many: Vec<(String, String)> = (0..501).map(|i| (format!("types/t{}.yaml", i), format!("entity: T{}\n", i))).collect();
        let e = check_size_within(&many, MAX_BYTES).unwrap_err();
        assert!(e.contains("501 files") && e.contains("at most 500"), "{}", e);
        let big = vec![("types/a.yaml".to_string(), "x".repeat(MAX_BYTES + 1))];
        let e = check_size_within(&big, MAX_BYTES).unwrap_err();
        assert!(e.contains("at most 5 MB"), "{}", e);
        assert!(check_size_within(&[], MAX_BYTES).is_err());
        // a server that allows more (#128)
        assert!(check_size_within(&big, 8 * 1024 * 1024).is_ok());
        assert_eq!((size_words(5 * 1024 * 1024), size_words(16 * 1024), size_words(1536 * 1024)), ("5 MB".to_string(), "16 KB".to_string(), "1.5 MB".to_string()));
    }

    #[test]
    fn a_bundle_with_errors_is_never_queued() {
        let dir = space("errors");
        let (ont, rep) = crate::load_ontology(&dir).unwrap();
        let files = vec![("types/x.yaml".to_string(), "entity: X\nrelationships:\n  to_nowhere: { to: Nowhere }\n".to_string())];
        let e = queue(&ont, &rep, &dir, &files, "", "agent via MCP", "", BUNDLE, false).err().unwrap();
        assert!(e.contains("does not compile") && e.contains("Nowhere"), "{}", e);
        assert!(proposals::list(&dir).is_empty(), "nothing queued");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
