//! One review card for the whole branch (Part 7, decision 12): what it makes, moves, leaves behind, points, renames
//! and merges, in words, with what stops it and who may accept it.

use super::publish::{self, Publishing};
use super::{count, Record, Ws};
use serde_json::{json, Value as Json};

/// "new space globex-eu, 12 definitions moved from client-globex, client-globex renamed Globex US".
pub fn headline_parts(r: &Record, renames: &[(String, String, String)]) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for s in &r.spaces {
        parts.push(format!("new space {}", s.id));
    }
    let mut froms: Vec<(String, usize)> = Vec::new();
    for m in r.moves.iter().filter(|m| !m.merge) {
        match froms.iter_mut().find(|(f, _)| *f == m.from) {
            Some((_, n)) => *n += 1,
            None => froms.push((m.from.clone(), 1)),
        }
    }
    for (f, n) in froms {
        parts.push(format!("{} moved from {}", count(n, "definition"), f));
    }
    for m in &r.merges {
        parts.push(format!("{} merged into {}", m.from, m.into));
    }
    for (id, _, now) in renames {
        parts.push(format!("{} renamed {}", id, now));
    }
    parts
}

/// The card's first line: "Priya: new space globex-eu, 12 definitions moved from client-globex, …".
pub fn headline(r: &Record, renames: &[(String, String, String)]) -> String {
    let parts = headline_parts(r, renames);
    if parts.is_empty() {
        format!("{}: no change of structure", r.person)
    } else {
        format!("{}: {}", r.person, parts.join(", "))
    }
}

/// The banner's short words: "new globex-eu · 12 moves · 1 merge".
pub fn headline_short(r: &Record) -> String {
    let mut parts: Vec<String> = r.spaces.iter().map(|s| format!("new {}", s.id)).collect();
    let moved = r.moves.iter().filter(|m| !m.merge).count();
    if moved > 0 {
        parts.push(count(moved, "move"));
    }
    if !r.merges.is_empty() {
        parts.push(count(r.merges.len(), "merge"));
    }
    if parts.is_empty() {
        "no change of structure yet".into()
    } else {
        parts.join(" · ")
    }
}

/// The card, as the page and the reviewer read it. `may_accept`: whoever looks may accept it (Part 7); `own`: it
/// is their own branch; `require_review`: the server asks for another person's Accept.
/// `sees_people`: whether the viewer may read who opens a space (the workspace's owner, an Owner of it): a merge's
/// people question names them only then, and otherwise says how many (security review, nit).
pub fn card(ws: &Ws, r: &Record, may_accept: bool, own: bool, require_review: bool, sees_people: &dyn Fn(&str) -> bool) -> Json {
    let renames = publish::renames(ws, r);
    let problems = publish::problems(ws, r);
    let mut moves: Vec<Json> = Vec::new();
    let mut groups: Vec<(String, String, String)> = Vec::new();
    for m in &r.moves {
        if !groups.iter().any(|(id, ..)| *id == m.id) {
            groups.push((m.id.clone(), m.from.clone(), m.to.clone()));
        }
    }
    for (id, from, to) in &groups {
        let these: Vec<&super::Move> = r.moves.iter().filter(|m| m.id == *id).collect();
        moves.push(json!({
            "id": id,
            "from": from,
            "to": to,
            "merge": these.iter().any(|m| m.merge),
            "names": these.iter().map(|m| json!({ "kind": m.kind, "name": m.name, "as": m.renamed, "replaces": m.replaces, "stub": m.stub, "with": m.with, "area": m.area, "checked": m.checked })).collect::<Vec<_>>(),
            "words": move_words(from, to, &these),
        }));
    }
    let stubs: Vec<String> = r.moves.iter().filter(|m| m.stub).map(|m| format!("{} in {}, as a retired stub pointing at {}", m.name, m.from, m.to)).collect();
    let pointed: Vec<String> = r.pointed.iter().map(|p| format!("{} › {} now names {}", p.space, p.rule, p.now)).collect();
    let views = views(ws, r);
    let publishing = publish::current(ws).ok().flatten().map(|(p, _)| p).filter(|p| p.draft == r.draft);
    let (others, after) = per_space(&views);
    let can = if require_review && own { false } else { may_accept };
    json!({
        "draft": r.draft,
        "person": r.person,
        "began": r.began,
        "headline": headline(r, &renames),
        "short": headline_short(r),
        "spaces": r.spaces.iter().map(|s| json!({ "id": s.id, "name": s.name, "live": s.live, "open": s.open.iter().map(|o| json!({ "name": o.name, "role": o.role.word() })).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        "moves": moves,
        "stubs": stubs,
        "pointed": pointed,
        "renames": renames.iter().map(|(id, was, now)| json!({ "space": id, "was": was, "now": now })).collect::<Vec<_>>(),
        "merges": r.merges.iter().map(|m| json!({ "from": m.from, "into": m.into, "same": m.same, "people": if sees_people(&m.from) { m.people.clone() } else { Vec::new() }, "people_count": m.people.len(), "add_people": m.add_people, "stays": m.stays })).collect::<Vec<_>>(),
        "held": if own { publish::held(ws, r) } else { Vec::new() },
        "seen": publish::seen(ws, r),
        "clashes": r.clashes,
        "touched": r.touched(),
        "problems": problems,
        "cautions": cautions(r, &views),
        "asked": r.asked,
        "not_now": r.not_now,
        "own": own,
        "may_accept": can,
        "button": if own && require_review { "Ask for review" } else if own { "Publish" } else { "Accept and publish" },
        "who_accepts": if r.merges.is_empty() { "An Editor or an Owner in every space it touches, or the workspace's owner" } else { "The workspace's owner: a merge archives a space" },
        "publishing": publishing.as_ref().map(publishing_json),
        "other_saves": others,
        "other_saves_words": others.iter().map(|(id, n)| format!("{}: {}", id, n)).collect::<Vec<_>>().join(" · "),
        "after": after,
        "after_words": after_words(&after),
    })
}

/// One change's line on the card: "a → b: X, X-001 (came with X), takings (came with X) · the source shop_db copied into b,
/// kept in a too · X in the area Sales · X was checked against a's data: graded again at Publish, checked in b again".
fn move_words(from: &str, to: &str, these: &[&super::Move]) -> String {
    let names = these
        .iter()
        .map(|m| {
            let mut w = match &m.renamed {
                Some(n) => format!("{} (as {})", m.name, n),
                None => m.name.clone(),
            };
            if let Some(x) = &m.with {
                w.push_str(&format!(" (came with {})", x));
            }
            w
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!("{} → {}: {}", from, to, names);
    let copied: Vec<&str> = these.iter().flat_map(|m| m.copied.iter().map(|c| c.as_str())).collect();
    if !copied.is_empty() {
        out.push_str(&format!(" · the source{} {} copied into {}, kept in {} too", if copied.len() == 1 { "" } else { "s" }, copied.join(", "), to, from));
    }
    let areas: Vec<String> = these.iter().filter_map(|m| m.area.as_ref().map(|a| format!("{} in the area {}", m.new_name(), a))).collect();
    if !areas.is_empty() {
        out.push_str(&format!(" · {}", areas.join(", ")));
    }
    let checked: Vec<&str> = these.iter().filter(|m| m.checked).map(|m| m.name.as_str()).collect();
    if !checked.is_empty() {
        out.push_str(&format!(" · {} {} checked against {}'s data: graded again at Publish, and checked in {} again", checked.join(", "), if checked.len() == 1 { "was" } else { "were" }, from, to));
    }
    out
}

/// Each space the branch touches, as the branch has it.
fn views(ws: &Ws, r: &Record) -> Vec<super::View> {
    r.touched().iter().filter_map(|id| super::View::of(ws, id, &r.draft).ok()).collect()
}

/// What to look at before Publish (`advice::caution`), worked out from the spaces as the branch has them now.
fn cautions(r: &Record, views: &[super::View]) -> Vec<String> {
    let of = |id: &str| views.iter().find(|v| v.id == id).map(|v| &v.ont);
    let one = |m: &super::Move| {
        let gone: Vec<&str> = r.moves.iter().filter(|x| x.from == m.from && x.to == m.to).map(|x| x.new_name()).collect();
        crate::advice::caution(of(&m.to)?, m.new_name(), &gone, of(&m.from)?, of(&m.to)?, &m.to, true)
    };
    r.moves.iter().filter(|m| m.kind == "entity" && !m.merge).filter_map(one).collect()
}

/// The same, after what Publish says it did: "" or ". CallNote names Project, and …".
pub fn said_at_publish(ws: &Ws, draft: &str) -> String {
    let Ok(Some((r, _))) = super::load(ws.records, draft) else { return String::new() };
    cautions(&r, &views(ws, &r)).iter().map(|c| format!(". {}", c)).collect()
}

/// Whether a save's subject is one the change of structure makes itself.
pub fn ours(subject: &str) -> bool {
    OURS.iter().any(|o| subject.starts_with(o))
}

/// The subjects of the commits a change of structure makes itself: not "other saves".
const OURS: [&str; 6] = ["Moved in: ", "Moved out: ", "Pointed at the new home: ", "Followed main: ", "Took main's ", "Started from the templates "];

/// For each space the branch touches: how many other saves the branch holds there (page edits, an AI's), and what the
/// space would hold after Publish (errors and warnings, as checked with the branch laid over main).
fn per_space(views: &[super::View]) -> (Vec<(String, usize)>, Json) {
    let mut others = Vec::new();
    let (mut errors, mut warnings) = (0usize, 0usize);
    let mut each = Vec::new();
    for v in views {
        let n = v.draft.as_ref().and_then(|d| crate::mine::saves(&v.repo, d).ok()).map(|all| all.iter().filter(|s| s.live() && !OURS.iter().any(|o| s.summary.starts_with(o))).count()).unwrap_or(0);
        others.push((v.id.clone(), n));
        let report = crate::validate::validate(&v.ont);
        let e = report.diags.iter().filter(|d| d.level == crate::validate::Level::Error).count();
        let w = report.diags.iter().filter(|d| d.level == crate::validate::Level::Warning).count();
        errors += e;
        warnings += w;
        each.push(json!({ "space": v.id, "errors": e, "warnings": w }));
    }
    (others, json!({ "errors": errors, "warnings": warnings, "spaces": each }))
}

/// "0 errors · 1 warning".
fn after_words(after: &Json) -> String {
    let n = |k: &str| after[k].as_u64().unwrap_or(0) as usize;
    format!("{} · {}", count(n("errors"), "error"), count(n("warnings"), "warning"))
}

/// "Publishing… 2 of 4 steps · Finish", as the page reads it.
pub fn publishing_json(p: &Publishing) -> Json {
    json!({
        "draft": p.draft,
        "person": p.person,
        "by": p.by,
        "done": p.done(),
        "steps": p.steps.len(),
        "words": p.words(),
        "stopped": p.stopped,
        "each": p.steps.iter().map(|s| json!({ "what": s.what, "space": s.space, "done": s.done, "words": s.words() })).collect::<Vec<_>>(),
    })
}
