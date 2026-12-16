//! A person's decision on a proposal: Accept and Set aside, as the page makes them
//! (specs/2026-11-27-review-flow.md, Part 3), in one place. The page (`serve.rs`, signed in, with
//! `--allow-edit`) and the library (`Space::accept`, `Space::dismiss`, #31) call the same functions,
//! so the two never drift. The caller holds the space's decision lock and reads the space under it;
//! nothing here reads it again or prints anything.

use crate::edit::{self, EditConfig, Note, Outcome};
use crate::patch;
use crate::proposals;
use crate::review;
use crate::spaces::Loaded;
use serde_json::{json, Value as Json};
use std::path::Path;

/// What a decision answered: the HTTP status the page gives and the JSON it sends, whether the
/// space's files were written, and what the page says on stderr (a merged branch that stays).
pub struct Decided {
    pub status: u16,
    pub body: Json,
    pub written: bool,
    pub notes: Vec<String>,
}

/// What the person's screen sent with Accept: the fingerprint of what it showed, the fixes it
/// offered, and the run's claims left out. The library sends the fingerprint alone.
#[derive(Default)]
pub struct AcceptAsk<'a> {
    pub seen: &'a str,
    pub fixes: &'a [Json],
    pub leave_out: Option<&'a Json>,
    /// Who verified the person who accepts (#73, the library's `Decider::verified`): kept on the
    /// record and said in the activity line. The page sends none.
    pub verified_by: Option<&'a str>,
    /// The server requires a review (#108): a fix typed by the person who accepts would be a change of
    /// their own that nobody else read, so none rides along.
    pub no_fixes: bool,
}

/// " (verified by acme-sign-in)", the activity line's words for a person a host verified (#73).
fn verified_words(verified_by: Option<&str>) -> String {
    verified_by.map(|i| format!(" (verified by {})", i)).unwrap_or_default()
}

/// An answer that wrote nothing.
fn answer(status: u16, body: Json) -> Decided {
    Decided { status, body, written: false, notes: vec![] }
}

fn str_field<'a>(body: &'a Json, key: &str) -> &'a str {
    body.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// Accept: fresh or replayed, the person's fixes on top, then the save gate. `now` is the space as
/// its files are now, read under the decision lock; nothing here reads it again. After a written
/// save the answer's `trust` (and, but for a check, `git` and `stats`) are left null, in their
/// places, for the page to fill from the space read again.
#[allow(clippy::too_many_arguments)] // the space, the decision and who made it; a struct would only rename them
pub fn accept(now: &Loaded, edit: EditConfig, spaces_root: &Path, p: &proposals::Proposal, ask: &AcceptAsk, by: &str, name: &str) -> Decided {
    if p.status != "pending" {
        return answer(409, json!({ "error": format!("{} is {}.", p.id, p.state_words()), "state": p.status }));
    }
    // an agent's report of a check: the person's click makes it checked, in their name
    if let Some(c) = &p.check {
        let note = format!("{} (reported by {})", c.note, if p.via.is_empty() { "an agent" } else { p.via.as_str() });
        let op = edit::find_graded(&now.ont, crate::trust::Kind::parse(&c.kind), &c.name).and_then(|(kind, n)| {
            // the agent compared one recipe; if the definition changed since, that comparison says nothing about the new one
            let now = crate::trust::things(&now.ont, kind).get(&n).map(crate::trust::fingerprint).unwrap_or_default();
            if c.of.is_empty() || c.of != now {
                return Err(format!("{} has changed since the agent compared it, so this report is about an older definition; set it aside and ask the agent to compare again", kind.name_words(&n)));
            }
            Ok(edit::GradeOp::Check { kind, name: n, against: c.against.clone(), note })
        });
        let out = match op {
            Ok(op) => edit::grade(&now.dir, edit, &now.report, &op, by),
            Err(e) => Outcome { file: crate::trust::FILE.into(), refused: Some(e), ..Default::default() },
        };
        if out.written {
            let _ = proposals::mark_accepted(&now.dir, &p.id, by, vec![], None, out.commit.clone(), vec![]);
            if let Some(verified_by) = ask.verified_by {
                let _ = proposals::mark_verified(&now.dir, &p.id, verified_by);
            }
            proposals::log(&now.dir, by, &format!("{}{} confirmed the check of {} {} against {} reported by {}", name, verified_words(ask.verified_by), if c.kind == "question" { "known question" } else { c.kind.as_str() }, c.name, c.against, review::agent_name(&p.via)), crate::trust::FILE);
            crate::events::emit(&now.dir, crate::events::accepted(&p.id, by, out.commit.clone(), &[(crate::trust::FILE.to_string(), String::new())], false, &now.ont));
        }
        let mut j = out.to_json();
        j["proposal_id"] = json!(p.id);
        if out.written {
            j["summary"] = json!(format!("Marked {} {} as checked", if c.kind == "question" { "known question" } else { c.kind.as_str() }, c.name));
            j["trust"] = Json::Null;
            j["by"] = json!(by);
        }
        return Decided { status: out.status(), body: j, written: out.written, notes: vec![] };
    }
    // a run's claims the person left out (0.3.6, #11): the kept claims planned again on today's files.
    // Anything but a list of the claims' numbers is refused, never read as "leave nothing out" (review, S8)
    let left_out: Vec<usize> = match ask.leave_out {
        None | Some(Json::Null) => vec![],
        Some(Json::Array(a)) => {
            let mut ns: Vec<usize> = Vec::new();
            for v in a {
                match v.as_u64().filter(|_| v.is_u64()).map(|n| n as usize).filter(|n| p.run.as_ref().is_some_and(|r| r.claims.iter().any(|c| c.n == *n))) {
                    Some(n) if !ns.contains(&n) => ns.push(n),
                    Some(_) => {}
                    None => return answer(400, json!({ "error": format!("leave_out is a list of this proposal's claim numbers, like [2]; {} is not one of them, so nothing was written", v) })),
                }
            }
            ns
        }
        Some(other) => return answer(400, json!({ "error": format!("leave_out is a list of this proposal's claim numbers, like [2], not {}; nothing was written", other) })),
    };
    // a run's claims are always planned again, signed by the person who accepts them (review, S5). A
    // run needs that person's name: never the name the agent gave (re-check, R4)
    let replanned = p.run.is_some();
    let signer = Some(name).filter(|n| !n.trim().is_empty() && crate::trust::who_said(by) != "a person");
    if replanned && signer.is_none() {
        return answer(400, json!({ "error": "Type your name first: each thing a run teaches is recorded with the name of the person who accepts it." }));
    }
    // a run's screen showed today's files: if one the run touches changed since, review it again, with
    // or without Leave out (re-check, R3)
    if replanned {
        let seen = ask.seen;
        match review::prepare(&now.ont, p) {
            review::Prepared::Fresh { files, .. } if !seen.is_empty() && seen != review::run_fingerprint(&now.dir, &files) => return answer(409, json!({ "error": "The space changed while you were looking. Review it again.", "stale": true })),
            review::Prepared::Replayed { files, .. } if seen != review::run_fingerprint(&now.dir, &files) => return answer(409, json!({ "error": "The space changed since this was proposed, and the screen you accepted from is older than that. Review it again.", "stale": true })),
            review::Prepared::Stale { why, .. } => return answer(409, json!({ "error": why, "stale": true })),
            _ => {}
        }
    }
    // 3. fresh, or changed since: replayed on today's files, or refused in words. A run's claim another
    // run's Accept put in the space since is left out, never written twice (polish after the 0.3.6 re-check)
    let mut known: Vec<usize> = Vec::new();
    let files = if replanned {
        match review::kept_files(&now.ont, p, &left_out, signer) {
            Ok(k) => {
                known = k.known;
                k.files
            }
            Err(e) => return answer(409, json!({ "error": e })),
        }
    } else { match review::prepare(&now.ont, p) {
        review::Prepared::Fresh { files, .. } => files,
        review::Prepared::Replayed { files, .. } => {
            // the person accepts exactly what the screen showed them
            if ask.seen != review::fingerprint(&files) {
                return answer(409, json!({ "error": "The space changed since this was proposed, and the screen you accepted from is older than that. Review it again.", "stale": true }));
            }
            files
        }
        review::Prepared::Stale { why, .. } => return answer(409, json!({ "error": why, "stale": true })),
    } };
    let seen = ask.seen;
    // a run's screen shows its claims, not these files (they now carry who accepts): the seen check is the claims'
    if !replanned && !seen.is_empty() && seen != review::fingerprint(&files) {
        return answer(409, json!({ "error": "The space changed while you were looking. Review it again.", "stale": true }));
    }
    // 4. the fixes the screen offered, planned on top
    let mut fix_words: Vec<String> = Vec::new();
    // "different on purpose" goes to trust.yaml after the save, not into a file
    let mut distinct: Vec<(String, String, String)> = Vec::new();
    let files = match Some(ask.fixes).filter(|f| !f.is_empty()) {
        None => files,
        Some(fixes) => {
            let ov: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
            let Some((after, after_report)) = review::overlay(&now.dir, &ov) else {
                return answer(400, json!({ "error": "the proposed files do not load" }));
            };
            let (qs, _, _) = review::questions(&now.report, &after, &after_report, p);
            let mut ops = Vec::new();
            for f in fixes {
                match review::fix_op(f, &qs, &after) {
                    Ok((op, words)) if op["op"] == "distinct" => {
                        if crate::trust::who_said(by) == "a person" {
                            return answer(400, json!({ "error": "Type your name first: saying two things differ on purpose needs one." }));
                        }
                        distinct.push((str_field(&op, "a").to_string(), str_field(&op, "b").to_string(), str_field(&op, "why").to_string()));
                        fix_words.push(words);
                    }
                    Ok((op, words)) => {
                        ops.push(op);
                        fix_words.push(words);
                    }
                    Err(e) => return answer(400, json!({ "error": format!("That fix can't ride along with Accept: {}.", e) })),
                }
            }
            if ask.no_fixes && !ops.is_empty() {
                return answer(409, json!({ "error": "This server requires a review, so a fix of your own can't ride along with Accept: another person has to read it too. Accept this as it is, then make the fix on your branch and ask for a review.", "review_required": true }));
            }
            if ops.is_empty() {
                files
            } else {
                match patch::plan_many_over(&now.ont, &files, &ops) {
                    Ok(plan) => plan.files,
                    Err(e) => return answer(400, json!({ "error": format!("That fix does not apply: {}.", e) })),
                }
            }
        }
    };
    // 4b. the space's policy (preview origin-policy, #76), judged on exactly what this Accept writes,
    // under the decision lock the caller holds (two people clicking at once take turns): a denied
    // change stays pending with the reason; one that needs N approvers records each different
    // person's Accept until the Nth, which writes. A policy never accepts anything by itself
    let mut policy_need: Option<usize> = None;
    let mut policy_says = String::new();
    if crate::policy::guards(&now.ont) {
        let ov: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
        if let Some((after, _)) = review::overlay(&now.dir, &ov) {
            let judged = crate::policy::judge(&now.ont, &after, crate::policy::agent_proposed(p));
            if !judged.denied.is_empty() {
                return answer(409, json!({ "error": judged.denied.join(" "), "policy": crate::policy::card(&judged, &p.approvals) }));
            }
            if let Some((need, says)) = &judged.approvers {
                if crate::trust::who_said(by) == "a person" || crate::policy::person_key(name).is_empty() {
                    return answer(400, json!({ "error": format!("Type your name first: {} Each one is a different person, by name.", says) }));
                }
                let have: Vec<&str> = p.approvals.iter().map(|a| a.by.as_str()).collect();
                // one person, however the name is typed: "Sam" and "Sam." are one (0.4.4 review, security 3)
                if have.iter().any(|h| crate::policy::one_person(h, name)) {
                    return answer(409, json!({ "error": format!("{} has already approved this. {} {} of {} so far: {}. It waits for another person.", name, says, have.len(), need, have.join(", ")), "policy": crate::policy::card(&judged, &p.approvals) }));
                }
                if have.len() + 1 < *need {
                    if let Some(why) = proposals::approval_would_not_count(&now.dir, p) {
                        return answer(409, json!({ "error": why, "policy": crate::policy::card(&judged, &[]) }));
                    }
                    let q = match proposals::add_approval(&now.dir, &p.id, name) {
                        Ok(q) => q,
                        Err(e) => return answer(500, json!({ "error": e })),
                    };
                    let n = q.approvals.len();
                    let what = review::object_words(p, &review::compare(&now.ont, &after));
                    proposals::log(&now.dir, by, &format!("{}{} approved {} ({} of {})", name, verified_words(ask.verified_by), what, n, need), &p.file);
                    crate::events::emit(&now.dir, crate::events::approved(&p.id, by, n, *need));
                    let left = need - n;
                    return Decided {
                        status: 200,
                        body: json!({ "ok": true, "approved": true, "written": false, "proposal_id": p.id, "approvals": { "have": n, "need": need, "by": q.approvals.iter().map(|a| a.by.clone()).collect::<Vec<_>>() }, "policy": crate::policy::card(&judged, &q.approvals), "summary": format!("Approved by {}: {} of {}. It waits for {} more {}.", name, n, need, left, if left == 1 { "person" } else { "people" }), "by": by }),
                        written: false,
                        notes: vec![],
                    };
                }
                policy_need = Some(*need);
                policy_says = says.clone();
            }
        }
    }
    // the Nth approver: every name goes into what this Accept writes, beside the person whose click
    // writes it: each decision the change adds (`extra.approved_by`), each grade's `note:` in
    // trust.yaml, the commit and the activity (0.4.4 review, S5)
    let approved_by: Vec<String> = match policy_need {
        Some(_) => p.approvals.iter().map(|a| a.by.trim().to_string()).chain([name.trim().to_string()]).collect(),
        None => vec![],
    };
    let files = match (&p.replay, approved_by.is_empty(), replanned, ask.fixes.is_empty()) {
        (Some(proposals::Replay::Ops { ops }), false, false, true) => crate::policy::stamp_approvers(&now.ont, ops, &files, &approved_by).unwrap_or(files),
        _ => files,
    };
    let approved_words = (!approved_by.is_empty()).then(|| format!("Approved by {} ({})", crate::policy::and_list(&approved_by), policy_says.trim_end_matches('.')));
    // 5. the save gate: one change, the agent as author and the person as committer
    // the commit's subject: a change to the policy says so (re-check of 0.4.4 lane D, 3)
    let (changes, headline) = {
        let ov: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
        let after = review::overlay(&now.dir, &ov).map(|(a, _)| a);
        let changes = after.as_ref().map(|a| review::compare_whole(&now.ont, a)).unwrap_or_default();
        let headline = after.as_ref().and_then(|a| review::policy_headline(p, &now.ont, a, &changes)).unwrap_or_else(|| review::headline(p, &changes));
        (changes, headline)
    };
    let mut message_body = p.reason.clone();
    if !fix_words.is_empty() {
        message_body = format!("{}{}Fixes by {}: {}.", message_body, if message_body.is_empty() { "" } else { "\n\n" }, name, fix_words.join("; "));
    }
    if let Some(w) = &approved_words {
        message_body = format!("{}{}{}.", message_body, if message_body.is_empty() { "" } else { "\n\n" }, w);
    }
    let via = if p.via.trim().is_empty() { "agent" } else { p.via.as_str() };
    let trust_before = crate::store::read(&now.dir, crate::trust::FILE).ok();
    let errors_before: Vec<proposals::KnownError> = now.report.diags.iter().filter(|d| d.level == crate::validate::Level::Error).map(|d| proposals::KnownError { code: d.code.to_string(), file: d.file.clone(), message: d.message.clone() }).collect();
    let befores: Vec<Option<String>> = files.iter().map(|(f, _)| crate::store::read(&now.dir, f).ok()).collect();
    // a proposal on its own branch: Accept merges it into main, as a merge commit by the person. A run's
    // claims are planned again (and may be left out), so they are committed on main and the branch goes:
    // a left-out claim never reaches main's history (0.3.6 review, S8)
    let branch_tip = match (&p.branch, edit.commit && edit.own && !replanned) {
        (Some(b), true) => crate::branch::Repo::of(&now.dir, spaces_root).ok().flatten().and_then(|r| {
            let kind = if b.starts_with("imports/") { crate::branch::Kind::Import } else { crate::branch::Kind::Proposal };
            r.refname(kind, &p.id).ok().and_then(|rf| r.tip(&rf).ok().flatten())
        }),
        _ => None,
    };
    let accept_line = format!("Accept: {}", headline);
    // `lorefile import` makes the owners teams in people.yaml, Lorefile's own file; an agent's bundle never carries it
    let owners_as_teams = p.kind == crate::bundle::IMPORT;
    let note = match (&branch_tip, &p.branch) {
        (Some(tip), Some(b)) => Note { via: by, summary: &accept_line, reason: &message_body, accepted_by: Some(by), approved: approved_words.as_deref(), merge: Some((b.as_str(), tip.as_str())), people: owners_as_teams, ..Default::default() },
        // a run's claims, planned again and signed by the person: their own "Accept", as a merge reads (re-check, R1)
        _ if replanned => Note { via: by, summary: &accept_line, reason: &message_body, accepted_by: Some(by), approved: approved_words.as_deref(), people: owners_as_teams, ..Default::default() },
        _ => Note { via, summary: &headline, reason: &message_body, accepted_by: Some(by), approved: approved_words.as_deref(), people: owners_as_teams, ..Default::default() },
    };
    let label = if files.len() == 1 && !p.kind.is_empty() && p.kind != "batch" { Some((p.kind.as_str(), p.name.as_str())) } else { None };
    let out = edit::apply_many(&now.dir, edit, &now.report, &files, &note, label);
    let mut notes = Vec::new();
    if out.written && (branch_tip.is_some() || (replanned && p.branch.is_some())) {
        if let Err(e) = proposals::close_branch(&now.dir, spaces_root, p) {
            notes.push(format!("{} was merged, but its branch stays: {}", p.id, e));
        }
    }
    let mut j = out.to_json();
    j["proposal_id"] = json!(p.id);
    if out.written {
        // the pairs the person said are different on purpose, in trust.yaml, before the snapshot
        for (a, b, why) in &distinct {
            let g = edit::grade(&now.dir, edit, &now.report, &edit::GradeOp::Distinct { a: a.clone(), b: b.clone(), why: why.clone() }, by);
            if !g.written {
                j["distinct_error"] = json!(g.refused.unwrap_or_else(|| "not saved".into()));
            }
        }
        // 6. accepted, with what Take it back needs when there is no history to undo from
        let snapshot = if out.commit.is_none() {
            Some(proposals::Snapshot {
                files: files.iter().zip(befores).map(|((f, t), b)| proposals::SnapFile { file: f.clone(), before: b, after: Some(t.clone()) }).collect(),
                trust_before,
                trust_after: crate::store::read(&now.dir, crate::trust::FILE).ok(),
            })
        } else {
            None
        };
        let _ = proposals::mark_accepted(&now.dir, &p.id, by, fix_words.clone(), snapshot, out.commit.clone(), errors_before);
        if let Some(verified_by) = ask.verified_by {
            let _ = proposals::mark_verified(&now.dir, &p.id, verified_by);
        }
        // the Nth approver's Accept, kept beside the others (preview origin-policy, #76)
        if let Some(need) = policy_need {
            if let Ok(q) = proposals::add_approval(&now.dir, &p.id, name) {
                j["approvals"] = json!({ "have": q.approvals.len(), "need": need, "by": q.approvals.iter().map(|a| a.by.clone()).collect::<Vec<_>>() });
            }
        }
        // which of a run's claims stayed out, so the record says "1 of 2" after Accept too, and which
        // were already in the space
        if let (Some(run), false) = (&p.run, left_out.is_empty() && known.is_empty()) {
            let mut run = run.clone();
            run.left_out = left_out.clone();
            run.known = known.clone();
            let _ = proposals::set_run(&now.dir, &p.id, &run);
            if !left_out.is_empty() {
                j["left_out"] = json!(left_out);
            }
            if !known.is_empty() {
                j["already_known"] = json!(known);
            }
        }
        // 7. the log, in words
        let fixes = if fix_words.is_empty() { String::new() } else { format!(" ({})", fix_words.join("; ")) };
        // under a policy that asked approvers: "(2 of 2, with Sam)"
        let others: Vec<String> = approved_by.iter().filter(|a| !crate::policy::one_person(a, name)).cloned().collect();
        let with = match policy_need {
            Some(need) => format!(" ({} of {}, with {})", approved_by.len(), need, crate::policy::and_list(&others)),
            None => String::new(),
        };
        proposals::log(&now.dir, by, &format!("{}{} accepted {}{}{}", name, verified_words(ask.verified_by), review::object_words(p, &changes), fixes, with), &out.file);
        crate::events::emit(&now.dir, crate::events::accepted(&p.id, by, out.commit.clone(), &files, false, &now.ont));
        j["summary"] = json!(format!("Accepted: {}", review::object_words(p, &changes)));
        j["git"] = Json::Null;
        j["stats"] = Json::Null;
        j["trust"] = Json::Null;
        j["by"] = json!(by);
    }
    Decided { status: out.status(), body: j, written: out.written, notes }
}

/// Accept a person's draft (#108): Publish, pressed by another person. It writes what the reviewer's
/// screen showed (`seen`: the draft's tip, lined up with main), as one merge commit written by the
/// draft's author and accepted by the reviewer, who stands behind its definitions from then on.
/// The caller made sure the two are two people.
pub fn accept_draft(now: &Loaded, edit: EditConfig, repo: &crate::branch::Repo, s: &crate::asks::Shown, seen: &str, by: &str, name: &str) -> Decided {
    let p = &s.proposal;
    if p.status != "pending" {
        return answer(409, json!({ "error": format!("{}'s draft is {}. They can ask again.", p.name, p.state_words()), "state": p.status }));
    }
    if let Some(why) = &s.clash {
        return answer(409, json!({ "error": why, "stale": true }));
    }
    if seen != s.seen {
        return answer(409, json!({ "error": format!("{}'s draft, or the space, changed while you were looking. Review it again.", p.name), "stale": true }));
    }
    if edit.git_silent {
        return answer(409, json!({ "error": edit::git_silent_save() }));
    }
    let after = review::overlay(&now.dir, &s.files).map(|(a, _)| a);
    let changes = after.as_ref().map(|a| review::compare_whole(&now.ont, a)).unwrap_or_default();
    let what = review::object_words(p, &changes);
    let line = format!("Accept {}", what);
    let note = Note { via: &s.ask.by, summary: &line, reason: &s.ask.says, accepted_by: Some(by), merge: Some((&s.draft.branch, &s.draft.tip)), loaded: Some(&now.ont), ..Default::default() };
    let out = edit::apply_files(&now.dir, edit, &now.report, &s.files, &note, Some(("draft", &p.name)));
    let mut notes = Vec::new();
    let mut j = out.to_json();
    j["proposal_id"] = json!(p.id);
    if out.written {
        if let Err(e) = crate::branch::discard(repo, &s.draft).and_then(|_| crate::asks::set(&now.dir, &s.ask.draft, None)) {
            notes.push(format!("{}'s draft was published, but {} stays: {}", p.name, s.draft.branch, e));
        }
        // event: space_changed, from the save (edit::apply_files); and review_answered, for the person who asked
        proposals::log(&now.dir, by, &format!("{} accepted {}", name, what), &out.file);
        crate::events::emit(&now.dir, crate::events::review_answered(&s.ask.draft, &s.ask.by, by, "accepted", 0, "", &now.ont));
        j["summary"] = json!(format!("Accepted {}: agents read it now", what));
        j["git"] = Json::Null;
        j["stats"] = Json::Null;
        j["trust"] = Json::Null;
        j["by"] = json!(by);
    }
    Decided { status: out.status(), body: j, written: out.written, notes }
}

/// Accept part of a person's branch (My branch, decision 3): the reviewer said "Not now" on some saves, each with
/// why. The rest joins main, written for the branch's person and accepted by the reviewer; what the reviewer left,
/// and what the space's policy holds, stays on the branch, lined up on the new main, with the reason on its card.
#[allow(clippy::too_many_arguments)] // the space, the branch, what was seen and who decides
pub fn accept_some(now: &Loaded, edit: EditConfig, repo: &crate::branch::Repo, s: &crate::asks::Shown, seen: &str, by: &str, name: &str, left: &[(String, String)]) -> Decided {
    let p = &s.proposal;
    if p.status != "pending" {
        return answer(409, json!({ "error": format!("{}'s branch is {}. They can ask again.", p.name, p.state_words()), "state": p.status }));
    }
    if let Some(why) = &s.clash {
        return answer(409, json!({ "error": why, "stale": true }));
    }
    if seen != s.seen {
        return answer(409, json!({ "error": format!("{}'s branch, or the space, changed while you were looking. Review it again.", p.name), "stale": true }));
    }
    if edit.git_silent {
        return answer(409, json!({ "error": edit::git_silent_save() }));
    }
    let all = match crate::mine::saves(repo, &s.draft) {
        Ok(a) => a,
        Err(e) => return answer(409, json!({ "error": e })),
    };
    let cards = crate::mine::cards(repo, &s.draft, &all, &now.ont);
    let denied: Vec<String> = cards.iter().filter(|c| crate::mine::held_from_review(c)).filter_map(|c| c["id"].as_str().map(str::to_string)).collect();
    let keep: Vec<String> = all.iter().filter(|x| x.live() && !left.iter().any(|(l, _)| l == &x.id) && !denied.contains(&x.id)).map(|x| x.id.clone()).collect();
    if keep.is_empty() {
        return answer(409, json!({ "error": "Nothing is left to accept: say Not now on the whole branch instead." }));
    }
    let n = keep.len();
    let line = format!("Publish {} save{} from {}'s branch", n, if n == 1 { "" } else { "s" }, p.name);
    let out = crate::mine::publish_some(&now.dir, edit, repo, &s.draft, &all, &keep, &now.report, by, &s.ask.by, &now.ont, &line);
    let mut j = out.to_json();
    j["proposal_id"] = json!(p.id);
    let mut notes = Vec::new();
    if out.written {
        let at = proposals::now();
        let kept: Vec<crate::asks::Left> = left.iter().map(|(save, why)| crate::asks::Left { save: save.clone(), by: by.to_string(), at: at.clone(), why: why.trim().chars().take(300).collect() }).collect();
        let why = left.iter().filter(|(_, w)| !w.trim().is_empty()).map(|(_, w)| w.trim()).collect::<Vec<_>>().join("; ");
        let why_said = why.clone();
        let ask = crate::asks::Ask { not_now: Some(crate::asks::NotNow { by: by.to_string(), at, why: if why.is_empty() { format!("accepted {} of {}", n, n + left.len()) } else { why } }), left: kept, ..s.ask.clone() };
        if let Err(e) = crate::asks::set(&now.dir, &s.ask.draft, Some(ask)) {
            notes.push(format!("{} saves of {}'s branch were published, but what was left could not be noted: {}", n, p.name, e));
        }
        // event: space_changed, from the save (edit::apply_files); and review_answered, for the person who asked
        proposals::log(&now.dir, by, &format!("{} accepted {} of {}'s branch, and left {}", name, line.trim_start_matches("Publish ").split(" from ").next().unwrap_or(""), p.name, left.len()), &out.file);
        crate::events::emit(&now.dir, crate::events::review_answered(&s.ask.draft, &s.ask.by, by, "part", left.len(), &why_said, &now.ont));
        j["summary"] = json!(format!("Accepted {} save{}: agents read them now. {} stay{} on {}'s branch", n, if n == 1 { "" } else { "s" }, left.len(), if left.len() == 1 { "s" } else { "" }, p.name));
        j["git"] = Json::Null;
        j["stats"] = Json::Null;
        j["trust"] = Json::Null;
        j["by"] = json!(by);
    }
    Decided { status: out.status(), body: j, written: out.written, notes }
}

/// "Not now" on a person's draft (#108): it goes back to its author with the reason; the draft stays.
/// Its author's own "Not now" takes the question back.
pub fn give_back(now: &Loaded, s: &crate::asks::Shown, by: &str, name: &str, why: &str) -> Decided {
    let p = &s.proposal;
    if p.status != "pending" {
        return answer(409, json!({ "error": format!("{}'s draft is {}.", p.name, p.state_words()), "state": p.status }));
    }
    let why: String = why.trim().chars().take(300).collect();
    let ask = crate::asks::Ask { not_now: Some(crate::asks::NotNow { by: by.to_string(), at: proposals::now(), why: why.clone() }), ..s.ask.clone() };
    match crate::asks::set(&now.dir, &s.ask.draft, Some(ask)) {
        Ok(()) => {
            proposals::log(&now.dir, by, &format!("{} gave {}'s draft back{}", name, p.name, if why.is_empty() { String::new() } else { format!(": \"{}\"", why) }), "");
            // event: review_answered, unless its author took the question back (then nobody waits)
            if crate::people::fold(&crate::trust::who_said(by)) != crate::people::fold(&crate::trust::who_said(&s.ask.by)) {
                crate::events::emit(&now.dir, crate::events::review_answered(&s.ask.draft, &s.ask.by, by, "not_now", s.draft.changes, &why, &now.ont));
            }
            answer(200, json!({ "ok": true, "summary": format!("Given back to {}", p.name) }))
        }
        Err(e) => answer(500, json!({ "error": e })),
    }
}

/// Set aside ("Not now"): the proposal waits no more, with the person's reason. No file of the
/// space is written.
/// `verified_by`: who verified the person (#73), kept on the record and said in the activity line.
pub fn set_aside(now: &Loaded, p: &proposals::Proposal, by: &str, name: &str, why: &str, verified_by: Option<&str>) -> Decided {
    let changes = review::own_changes(&now.ont, p);
    match proposals::set_aside(&now.dir, &p.id, by, why) {
        Ok(p) => {
            let p = match verified_by.map(|verified_by| proposals::mark_verified(&now.dir, &p.id, verified_by)) {
                Some(Ok(q)) => q,
                _ => p,
            };
            let why = p.why.as_ref().map(|w| format!(": \"{}\"", w)).unwrap_or_default();
            proposals::log(&now.dir, by, &format!("{}{} set aside {}{}", name, verified_words(verified_by), review::object_words(&p, &changes), why), &p.file);
            crate::events::emit(&now.dir, crate::events::dismissed(&p.id, by));
            answer(200, json!({ "ok": true, "proposal": p, "summary": "Set aside" }))
        }
        Err(e) => answer(409, json!({ "error": e, "state": p.status })),
    }
}

/// Every graded kind with its resolved grade: what the page's chips show and `GET /api/trust`
/// answers. `items` holds every graded thing of every kind (the five kinds format 5 added after the
/// four first), `counts` the four first kinds' counts as the summary says them, and `by_kind` each
/// kind's counts.
pub fn trust_json(ont: &crate::ontology::Ontology) -> Json {
    let orphans: Vec<Json> = ont.graded.orphans.iter().map(|(k, n, r)| json!({ "kind": k, "name": n, "grade": r.grade.word() })).collect();
    json!({ "file": ont.graded.has_file, "counts": ont.graded.counts(), "by_kind": ont.graded.counts_by_kind(), "items": ont.graded.list_every(), "orphans": orphans })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `decide` reads only the space it is given: the caller reads it under the decision lock, and
    /// nothing here reads it again (or prints). An accept from a given `Loaded` writes the change and
    /// leaves the page's own fields, read after its reload, empty in their places.
    #[test]
    fn accept_reads_only_the_space_it_is_given_and_prints_nothing() {
        let src = include_str!("decide.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for word in ["Loaded::open", ".reload(", "load_ontology(", "eprintln!", "println!"] {
            assert!(!code.contains(word), "decide.rs says {}", word);
        }
        let d = std::env::temp_dir().join(format!("lorefile-decide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("types")).unwrap();
        std::fs::write(d.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
        std::fs::write(d.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
        crate::Space::load(&d).unwrap().propose(&crate::Change::ops([json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." })]), &crate::Note::new("Support says purchase")).unwrap();
        let now = Loaded::open(&d, false).unwrap();
        let p = proposals::list(&d).remove(0);
        let edit = EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Never, git_silent: false, own: false, reviewed: false };
        let done = accept(&now, edit, &d, &p, &AcceptAsk::default(), "Sam via test", "Sam");
        assert!(done.written && done.status == 200 && done.notes.is_empty(), "{}", done.body);
        assert_eq!((&done.body["git"], &done.body["stats"], &done.body["trust"], &done.body["by"]), (&Json::Null, &Json::Null, &Json::Null, &json!("Sam via test")));
        assert!(std::fs::read_to_string(d.join("glossary.yaml")).unwrap().contains("purchase"));
        assert_eq!(proposals::get(&d, &p.id).unwrap().status, "accepted");
        // decided once: a second accept is refused in the page's words, and so is set aside
        let again = accept(&now, edit, &d, &proposals::get(&d, &p.id).unwrap(), &AcceptAsk::default(), "Sam via test", "Sam");
        assert_eq!((again.status, again.written), (409, false));
        assert_eq!(set_aside(&now, &proposals::get(&d, &p.id).unwrap(), "Sam via test", "Sam", "", None).status, 409);
        let _ = std::fs::remove_dir_all(&d);
    }
}
