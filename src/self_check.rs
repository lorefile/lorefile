//! What a suggestion itself leaves out of date, which a check of the space alone can't see (0.4.18): it
//! compares the space before the suggestion with the space after it. An agent hears these in its propose
//! answer, beside the warnings its change adds, each with its `fix`, and corrects the suggestion before a
//! person reads it; the review page asks the person the same.
//!
//! - W177: a decision added beside an open question on the same item (a row, a field, a definition),
//!   while nothing says it answers it (`supersedes:`), so the question stays in To settle.
//! - W178: a decision added to a source that is not live yet, while its description and status stay
//!   word for word what they said before.
//! - W179: one link cited as the proof for three facts or more in one suggestion.
//! - W180: a new entity that looks like one already there (the same name, or names that hold each
//!   other's words and share fields), or a new link between two entities a link already joins. Many
//!   people's agents write to one space: a second copy splits what everyone knows, so an agent extends
//!   what exists first. Two metrics with one recipe, two entities sharing most fields and one word
//!   meaning two things are W115 to W117 already.
//! - W185 (0.4.21): a person's own AI raises a question `by` a name nobody here goes by (not that person, not an
//!   owner, nobody in `people.yaml`, no team member). Lorefile knows which person the AI works for (My branch),
//!   so a question it raises for them is `by` them, never their company.
//! - W186 (0.4.22): a new link with `via` joins two tables of one database source (bigquery, snowflake, postgres,
//!   mysql, redshift, databricks), and nothing says how the join is known: no decision on it, and its description
//!   says neither declared nor counted nor guessed. An AI that writes a join as a fact is caught here, so every
//!   AI either says how it knows or sends the tables with `learn_schema`, which says it for them.

use crate::decisions::Row;
use crate::ontology::Ontology;
use crate::validate::{Diag, Level, Subject};

/// Whether a warning is one of these: a question about what the suggestion means, which an agent may
/// answer by leaving it as it is (a decision that answers nothing, a description still true). W195 (0.4.29,
/// `validate`: definitions that look like one customer's, beside the rest of a space) is one too: the agent
/// suggests a layout of spaces to the person, and never sends its suggestion round again for it alone. So is W196
/// (0.4.31, a catalog that repeats where rows live): what to keep from it is the person's call.
pub fn asks(d: &Diag) -> bool {
    matches!(d.code, "W177" | "W178" | "W179" | "W180" | "W185" | "W186" | "W195" | "W196")
}

/// What an answer says when every warning a suggestion adds is a question about what it means (`asks`):
/// look at each, change what is wrong, leave what is right and say why; never change something only to
/// silence one. `queued`: the suggestion's id on its first send; `None` on the corrected one (`replaces`),
/// which is never sent round again for questions alone.
pub fn asks_words(n: usize, queued: Option<&str>) -> String {
    let qs = if n == 1 { "1 question".to_string() } else { format!("{} questions", n) };
    match queued {
        Some(id) => format!("it asks {} about what it changes (`diagnostics`, each with its `fix`): look at each. Where one shows something wrong, correct it and send the corrected suggestion with `replaces: \"{}\"`; where it is right as it is, leave it and tell the user why. Never change something only to make a question go away", qs, id),
        None => format!("it still asks {} about what it changes (`diagnostics`): you sent this as the corrected one, so leave each that is right as it is, tell the user which you left and why, and don't send it again for {} alone", qs, if n == 1 { "it" } else { "those" }),
    }
}

/// How many facts one link may prove in a suggestion before an agent is asked to check each (W179).
pub const MANY_FACTS: usize = 3;

/// The warnings a suggestion gives by what it changes, `before` and `after` being the space without it
/// and with it. Empty when nothing it changes is left out of date.
pub fn of_change(before: &Ontology, after: &Ontology) -> Vec<Diag> {
    found(before, after).into_iter().map(|(d, _)| d).collect()
}

/// W185 (0.4.21): what one save of a person's own AI adds, read for questions it raises `by` a name nobody here goes
/// by. `person` is who the AI works for. One warning a name, however many questions name it. Never a decision
/// already made (a new person's name is normal there), never a private one, and only for a caller that is a
/// person's AI (the caller passes `person`).
pub fn raised_by(before: &Ontology, after: &Ontology, person: &str) -> Vec<Diag> {
    let person = person.trim();
    if person.is_empty() {
        return Vec::new();
    }
    let pb;
    let pa;
    let (before, after) = match public(before, after) {
        Some((b, a)) => {
            pb = b;
            pa = a;
            (&pb, &pa)
        }
        None => (before, after),
    };
    let key = |r: &Row| format!("{}|{}|{}|{:?}|{}|{}|{}|{}", r.on, r.open, r.name, r.id, r.by, r.at, r.status, r.statement);
    let old: std::collections::HashSet<String> = crate::decisions::all(before).iter().map(key).collect();
    let fresh: Vec<Row> = crate::decisions::all(after).into_iter().filter(|r| !r.private && r.status == "open" && !r.by.trim().is_empty() && !old.contains(&key(r))).collect();
    if fresh.is_empty() {
        return Vec::new();
    }
    // the names People has: an owner or a reviewer, an entry of people.yaml (never the one for names that are not
    // people) and its other spellings, and the people who sign in here
    let fold = crate::people::fold;
    let mut known: std::collections::HashSet<String> = crate::people::owners(after).into_iter().map(|(_, _, o, _)| fold(&o)).collect();
    if let Some(f) = after.people.as_ref() {
        for p in f.people.iter().filter(|p| !crate::people::holds_not_people(p)) {
            known.insert(fold(&p.name));
            known.extend(p.also.iter().map(|a| fold(a)));
        }
    }
    #[cfg(feature = "serve")]
    known.extend(crate::team::list(&after.root).unwrap_or_default().into_iter().map(|m| fold(&m.name)));
    // an app's caller is its sign-in ("priyashah at harborpine.example"): `by: Priya Shah` is that person, and the
    // warning names the person People knows, never the sign-in label (0.4.21 review)
    let mut by_name: Vec<(String, Vec<&Row>)> = Vec::new();
    for r in &fresh {
        let by = r.by.trim();
        let spells_me = crate::people::signin_person(&[by.to_string()], person).is_some();
        if spells_me || crate::policy::one_person(by, person) || crate::branch::draft_id(by) == crate::branch::draft_id(person) || known.contains(&fold(by)) {
            continue;
        }
        match by_name.iter_mut().find(|(n, _)| fold(n) == fold(by)) {
            Some((_, list)) => list.push(r),
            None => by_name.push((by.to_string(), vec![r])),
        }
    }
    let me = if by_name.is_empty() { person.to_string() } else { crate::people::signin_person(&crate::people::named(after), person).unwrap_or_else(|| person.to_string()) };
    by_name
        .into_iter()
        .map(|(by, rows)| {
            let first = rows[0];
            let more = if rows.len() > 1 { format!(" and {} more", rows.len() - 1) } else { String::new() };
            let (d, _) = warn(
                "W185",
                &first.file,
                subject(first),
                format!("you raised a question `by: {}` on {} (\"{}\"){}. Nobody here goes by {}, and you work for {}. A question you raise is `by` the person you work for; if a person or team called {} asked it, leave it as it is", by, where_words(first), said(&first.statement), more, by, me, by),
                String::new(),
            );
            d
        })
        .collect()
}

/// The same warnings as the review page asks a person: `{code, text}`, in plain words.
pub fn for_review(before: &Ontology, after: &Ontology) -> Vec<serde_json::Value> {
    found(before, after).into_iter().map(|(d, words)| serde_json::json!({ "code": d.code, "text": words, "file": d.file })).collect()
}

/// The open questions a suggestion closes (they leave To settle), as the review tells a person (0.4.18
/// review): "This answers Priya Shah's open question \"…\" (2026-12-12): it leaves To settle."
pub fn settles(before: &Ontology, after: &Ontology) -> Vec<String> {
    let pb;
    let pa;
    let (before, after) = match public(before, after) {
        Some((b, a)) => {
            pb = b;
            pa = a;
            (&pb, &pa)
        }
        None => (before, after),
    };
    let key = |r: &Row| format!("{}|{}|{}|{:?}|{}|{}|{}", r.on, r.open, r.name, r.id, r.by, r.at, r.statement);
    let still: std::collections::HashSet<String> = crate::decisions::to_settle(after).iter().map(key).collect();
    crate::decisions::to_settle(before)
        .into_iter()
        .filter(|q| !q.private)
        .filter(|q| !still.contains(&key(q)))
        .filter(|q| crate::decisions::all(after).iter().any(|x| key(x) == key(q)))
        .map(|q| {
            let who = if q.by.is_empty() { "an".to_string() } else { format!("{}'s", q.by) };
            let when = if q.at.is_empty() { String::new() } else { format!(" ({})", q.at) };
            format!("This answers {} open question on {}, \"{}\"{}: it leaves To settle.", who, where_words(&q).replace('`', ""), said(&q.statement), when)
        })
        .collect()
}

/// The space without what is private, before and after, when anything is (0.4.18 review): a warning never
/// quotes, names or gives away a private definition, a private field's value or a private decision, to
/// any caller. `None` when nothing is private.
fn public(before: &Ontology, after: &Ontology) -> Option<(Ontology, Ontology)> {
    let (sb, sa) = (crate::private::PrivateSet::of(before), crate::private::PrivateSet::of(after));
    if sb.is_empty() && sa.is_empty() {
        return None;
    }
    Some((crate::private::public_view(before, &sb), crate::private::public_view(after, &sa)))
}

/// Each warning with the sentence a person reads for it.
fn found(before: &Ontology, after: &Ontology) -> Vec<(Diag, String)> {
    let pb;
    let pa;
    let (before, after) = match public(before, after) {
        Some((b, a)) => {
            pb = b;
            pa = a;
            (&pb, &pa)
        }
        None => (before, after),
    };
    let mut out = Vec::new();
    twice_over(before, after, &mut out);
    nothing_vouches(before, after, &mut out);
    // a decision that says `private: true` is never quoted, wherever it sits (a row's own decisions too)
    let was: Vec<Row> = crate::decisions::all(before).into_iter().filter(|r| !r.private).collect();
    let now: Vec<Row> = crate::decisions::all(after).into_iter().filter(|r| !r.private).collect();
    let key = |r: &Row| format!("{}|{}|{}|{:?}|{}|{}|{}|{}|{:?}", r.on, r.open, r.name, r.id, r.by, r.at, r.status, r.statement, r.sources);
    let old: std::collections::HashSet<String> = was.iter().map(key).collect();
    // an entry whose status, `by` or `at` alone changed (`set_decision_status`) is no new decision: it asks nothing
    // about the others on its item (0.4.21 review)
    let same = |r: &Row| format!("{}|{}|{}|{:?}|{}|{:?}", r.on, r.open, r.name, r.id, r.statement, r.sources);
    let kept: std::collections::HashSet<String> = was.iter().map(same).collect();
    let fresh: Vec<usize> = (0..now.len()).filter(|i| !old.contains(&key(&now[*i])) && !kept.contains(&same(&now[*i]))).collect();
    if fresh.is_empty() {
        return out;
    }
    answered(&now, &fresh, &old, &key, &mut out);
    sources_said(before, after, &now, &fresh, &mut out);
    one_link_many_facts(&now, &fresh, &mut out);
    out
}

/// A name's words, lower case, one plural `s` off: `MediaSpendDaily` and `media_spend_daily` give
/// media, spend, daily; `Clients` gives client.
fn words(name: &str) -> Vec<String> {
    crate::ontology::snake(name).split(['_', ' ', '-']).filter(|w| !w.is_empty()).map(|w| {
        let w = w.to_lowercase();
        if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w }
    }).collect()
}

/// Fields that say nothing about what a row is (W180): every table has them.
const PLAIN_FIELDS: [&str; 8] = ["id", "name", "description", "created_at", "updated_at", "notes", "status", "date"];

/// W180: a new entity like one already there, a new link beside one already there.
fn twice_over(before: &Ontology, after: &Ontology, out: &mut Vec<(Diag, String)>) {
    // the entities already there and still there after it (one it retires or renames is no reason), each
    // with its name's words, worked out once (0.4.18 review)
    let there: Vec<(&String, &crate::schema::TypeDef, Vec<String>)> = before
        .types
        .iter()
        .filter(|(n, o)| o.retired.is_none() && after.types.get(*n).is_some_and(|a| a.retired.is_none()))
        .map(|(n, o)| (n, o, words(n)))
        .collect();
    for (name, t) in after.types.iter().filter(|(n, _)| !before.types.contains_key(*n)) {
        let mine = words(name);
        let fields: Vec<String> = t.properties.keys().map(|k| k.to_lowercase()).filter(|k| !PLAIN_FIELDS.contains(&k.as_str())).collect();
        for (other, o, theirs) in there.iter().map(|(n, o, w)| (*n, *o, w)) {
            let same_name = mine == *theirs;
            let held = !mine.is_empty() && !theirs.is_empty() && (mine.iter().all(|w| theirs.contains(w)) || theirs.iter().all(|w| mine.contains(w)));
            if !(same_name || held) {
                continue;
            }
            // a kind of the other, or its parent, is meant to be like it; two a link joins, or one whose rows
            // name the other's (an ad's `adset_id`), are two things that meet (0.4.18 review)
            if after.is_a(name, other) || after.is_a(other, name) {
                continue;
            }
            if after.relationships.iter().any(|r| (r.from == *name && r.to == *other) || (r.from == *other && r.to == *name)) {
                continue;
            }
            let names_other = |x: &crate::schema::TypeDef, y: &crate::schema::TypeDef| {
                let keys: Vec<&String> = y.properties.iter().filter(|(_, p)| p.normalize().key).map(|(k, _)| k).collect();
                !keys.is_empty() && keys.iter().all(|k| x.properties.iter().any(|(n, p)| n.eq_ignore_ascii_case(k) && !p.normalize().key))
            };
            if names_other(t, o) || names_other(o, t) {
                continue;
            }
            let shared: Vec<&String> = fields.iter().filter(|f| o.properties.keys().any(|k| k.eq_ignore_ascii_case(f))).collect();
            if !same_name && shared.len() < 2 {
                continue;
            }
            let why = if same_name { "the same name".to_string() } else { format!("a name that holds the other's words, and {} shared field{} ({})", shared.len(), if shared.len() == 1 { "" } else { "s" }, shared.iter().take(4).map(|s| format!("`{}`", s)).collect::<Vec<_>>().join(", ")) };
            out.push(warn(
                "W180",
                &t.file,
                ("entity", name.clone()),
                format!(
                    "the new entity `{}` looks like `{}`, already in this space ({}). Many people's agents write to one space, and a second copy splits what everyone knows: `describe {}` and, if it is the same thing, add to it (`add_property`, `set_row`, `add_relationship`) instead of a new entity; if it is a kind of it, say `extends: {}`; if it is different, say how in its description",
                    name, other, why, other, other
                ),
                format!("{} looks like {}, which is already here: probably one thing, and the agent can add to {} instead.", name, other, other),
            ));
            break;
        }
    }
    // the links already there and still there after it, by the two entities they join (either way round)
    let live_after: std::collections::HashSet<(&str, &str)> = after.relationships.iter().filter(|r| r.retired.is_none()).map(|r| (r.from.as_str(), r.name.as_str())).collect();
    let mut by_pair: std::collections::HashMap<(String, String), &crate::ontology::Relationship> = std::collections::HashMap::new();
    for r in before.relationships.iter().filter(|r| r.retired.is_none() && live_after.contains(&(r.from.as_str(), r.name.as_str()))) {
        let pair = if r.from <= r.to { (r.from.clone(), r.to.clone()) } else { (r.to.clone(), r.from.clone()) };
        by_pair.entry(pair).or_insert(r);
    }
    let was: std::collections::HashSet<(&str, &str)> = before.relationships.iter().map(|r| (r.from.as_str(), r.name.as_str())).collect();
    let had = |a: &str, b: &str| by_pair.get(&if a <= b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }).copied();
    for rel in after.relationships.iter().filter(|r| r.retired.is_none() && !was.contains(&(r.from.as_str(), r.name.as_str()))) {
        // a link between two entities that were there before, which a link already joins
        if !before.types.contains_key(&rel.from) || !before.types.contains_key(&rel.to) {
            continue;
        }
        let Some(old) = had(&rel.from, &rel.to) else { continue };
        // its own table, or another field than the one already there: rows that meet another way (a brand's
        // signing client and its agency), each link its own role (0.4.18 review)
        if rel.source.is_some() || (rel.via.is_some() && old.via.is_some() && rel.via != old.via) {
            continue;
        }
        out.push(warn(
            "W180",
            &rel.file,
            ("entity", rel.from.clone()),
            format!(
                "link `{}` joins {} and {}, which `{}` already joins. Use that link, or change it (`set_relationship_description`, `set_relationship_via`); add a second one only when its rows meet another way, and say how in its description",
                rel.qualified(),
                rel.from,
                rel.to,
                old.qualified()
            ),
            format!("The new link {} joins {} and {}, which {} already joins.", rel.qualified(), rel.from, rel.to, old.qualified()),
        ));
    }
}

/// Words in a link's description that say how its join is known (W186): declared by the warehouse, counted, or
/// said to be a guess.
const KNOWN_BY: [&str; 15] = ["declared", "foreign key", "counted", "rows match", "match nothing", "unmatched", "guessed", "a guess", "checked", "not checked", "joined this way", "enforced", "verified", "confirmed", "constraint"];

/// W186 (0.4.22): a new link with `via` between two entities bound to one database source, with no decision on it
/// and a description that doesn't say how the join is known. Only what the suggestion adds: never a link the
/// space already had.
fn nothing_vouches(before: &Ontology, after: &Ontology, out: &mut Vec<(Diag, String)>) {
    let was: std::collections::HashSet<String> = before.relationships.iter().map(|r| r.qualified()).collect();
    for r in after.relationships.iter().filter(|r| r.retired.is_none() && r.via.is_some() && !was.contains(&r.qualified())) {
        let (Some(a), Some(b)) = (after.types.get(&r.from).and_then(|t| t.source.as_ref()), after.types.get(&r.to).and_then(|t| t.source.as_ref())) else { continue };
        if a.connection != b.connection {
            continue;
        }
        let Some(src) = after.sources.get(&a.connection) else { continue };
        if !crate::warehouse::DATABASES.contains(&src.kind.trim().to_ascii_lowercase().as_str()) {
            continue;
        }
        if !r.decided.is_empty() {
            continue;
        }
        let low = r.description.to_lowercase();
        if KNOWN_BY.iter().any(|w| low.contains(w)) {
            continue;
        }
        out.push(warn(
            "W186",
            &r.file,
            ("entity", r.from.clone()),
            format!(
                "link `{}` joins two tables of {} and nothing says how the join is known. Fix: say it in the description (declared in the warehouse, or counted: N rows, M unmatched), or add an open question on the link, or send the tables with `learn_schema`",
                r.qualified(),
                src.connection
            ),
            format!("The new link {} joins two tables of {}, and nothing says whether the join was declared, counted or guessed.", r.qualified(), src.connection),
        ));
    }
}

/// What a decision is about, as a warning's subject says it: a row's, a field's or a binding's entity.
fn subject(r: &Row) -> (&'static str, String) {
    match r.on {
        "metric" | "variant" => ("metric", r.open.clone()),
        "guardrail" => ("guardrail", r.open.clone()),
        "word" => ("term", r.open.clone()),
        "action" | "skip" => ("action", r.open.clone()),
        "function" => ("function", r.open.clone()),
        "source" => ("source", r.open.clone()),
        "question" => ("question", r.open.clone()),
        "link" => ("entity", r.open.split('.').next().unwrap_or("").to_string()),
        _ => ("entity", r.open.clone()),
    }
}

/// "row `acme` of Client", "field Order.status", "source shop", "entity Order".
fn where_words(r: &Row) -> String {
    match r.on {
        "row" => {
            let (entity, row) = r.name.split_once(':').unwrap_or((r.open.as_str(), r.name.as_str()));
            format!("row `{}` of {}", row, entity)
        }
        on => format!("{} `{}`", on, r.name),
    }
}

/// The first letter in capitals, for a clause said as a sentence of its own.
pub fn cap_first(s: &str) -> String {
    cap(s)
}

/// The first letter in capitals.
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A decision's words, cut to one short line, without its full stop (it is quoted inside a sentence).
fn said(s: &str) -> String {
    let s = s.trim().trim_end_matches('.');
    let t: String = s.chars().take(120).collect();
    if s.chars().count() > 120 { format!("{}…", t.trim_end()) } else { t }
}

/// A warning, and the sentence the review page shows a person for it.
fn warn(code: &'static str, file: &str, on: (&'static str, String), message: String, person: String) -> (Diag, String) {
    (Diag { level: Level::Warning, code, message, file: file.to_string(), subject: Some(Subject { kind: on.0, name: on.1 }), pair: None }, person)
}

/// W177: an open question that was there before, still open after, and a new decision on the same item
/// that doesn't say it replaces it.
fn answered(now: &[Row], fresh: &[usize], old: &std::collections::HashSet<String>, key: &dyn Fn(&Row) -> String, out: &mut Vec<(Diag, String)>) {
    let gone = crate::decisions::replaced(now);
    for (q, open) in now.iter().enumerate() {
        if !(open.status == "open" || open.status == "conflict") || gone.contains(&q) || !old.contains(&key(open)) {
            continue;
        }
        let beside: Vec<&Row> = fresh.iter().map(|i| &now[*i]).filter(|n| n.on == open.on && n.open == open.open && n.name == open.name && n.status == "decided").collect();
        let Some(first) = beside.first() else { continue };
        // how the new decision names the question: its id, or the day it was asked when that day is its own
        // the decisions with no id made that day on the item, this suggestion's own left out: they never name themselves
        let same_day = now.iter().enumerate().filter(|(j, x)| !fresh.contains(j) && x.on == open.on && x.open == open.open && x.name == open.name && x.id.is_none() && x.at.trim() == open.at.trim()).count();
        let name_it = match (&open.id, crate::decisions::is_day(&open.at), same_day) {
            (Some(id), _, _) => format!("add `supersedes: {}` to your decision", id.trim()),
            (None, true, 1) => format!("add `supersedes: {}` (the day it was asked) to your decision", open.at.trim()),
            _ => "give the question an `id` in its file (propose_change) and add `supersedes: <that id>` to your decision".to_string(),
        };
        let who = match (open.by.is_empty(), open.at.is_empty()) {
            (false, false) => format!(" ({}, {})", open.by, open.at),
            (false, true) => format!(" ({})", open.by),
            (true, false) => format!(" ({})", open.at),
            _ => String::new(),
        };
        let more = if beside.len() > 1 { format!(" and {} more", beside.len() - 1) } else { String::new() };
        out.push(warn(
            "W177",
            &open.file,
            subject(open),
            format!(
                "{} has an open question{}: \"{}\". Your change adds a decision there: \"{}\"{}, and nothing says it answers the question, so it stays in To settle. If it answers it, {}; if only part of it, also add a new open question with what is left; if it answers nothing, leave the question as it is",
                where_words(open),
                who,
                said(&open.statement),
                said(&first.statement),
                more,
                name_it
            ),
            format!("{} still has the open question \"{}\". This adds a decision there without saying it answers it, so the question stays in To settle.", cap(&where_words(open).replace('`', "")), said(&open.statement)),
        ));
    }
}

/// W178: a source not live yet that gets a new decision, while its description and status say what
/// they said before.
fn sources_said(before: &Ontology, after: &Ontology, now: &[Row], fresh: &[usize], out: &mut Vec<(Diag, String)>) {
    for (name, s) in &after.sources {
        let Some(b) = before.sources.get(name) else { continue };
        let status = s.status.as_deref().map(str::trim).unwrap_or("");
        if !matches!(status.to_ascii_lowercase().as_str(), "proposed" | "planned") || crate::references::is_store(s) {
            continue;
        }
        if b.description.trim() != s.description.trim() || b.status.as_deref().map(str::trim).unwrap_or("") != status {
            continue;
        }
        let new: Vec<&Row> = fresh.iter().map(|i| &now[*i]).filter(|r| r.on == "source" && r.open == *name && r.status == "decided").collect();
        let Some(first) = new.first() else { continue };
        let desc = if s.description.trim().is_empty() { "no description".to_string() } else { format!("\"{}\"", said(&s.description)) };
        out.push(warn(
            "W178",
            &s.file,
            ("source", name.clone()),
            format!(
                "source `{}` gets a new decision (\"{}\"), and still says what it said before: status {}, {}. If that is no longer true, change it in the same suggestion: `set_source_info` with a new `description`, and `status: planned` once it is agreed but not set up yet (`live` once it is in use); if it is still true, leave it",
                name,
                said(&first.statement),
                status,
                desc
            ),
            format!("Source {} gets a new decision but still says {} ({}). Is that still true?", name, desc, status),
        ));
    }
}

/// One fact a link is cited for: its decision's place, the link's name and how it is shown.
type Cited = (usize, String, String);

/// W179: one link (or one file) cited as the proof for `MANY_FACTS` or more different facts this suggestion adds.
fn one_link_many_facts(now: &[Row], fresh: &[usize], out: &mut Vec<(Diag, String)>) {
    // grouped by what is cited, in the order first cited: its link, or its path when it has none. Only what
    // it says was decided: an open question citing where it was asked proves nothing (0.4.18 review)
    let mut groups: Vec<(String, Vec<Cited>)> = Vec::new();
    let mut place: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut seen: std::collections::HashSet<(usize, String)> = std::collections::HashSet::new();
    for i in fresh.iter().filter(|i| now[**i].status == "decided") {
        let r = &now[*i];
        for src in r.sources.iter().filter(|s| crate::references::is_reference(s)) {
            // grouped by what is really cited; said as answers show it (a secret link or path is "(not shown)")
            let Some(cited) = src.link.clone().filter(|l| !l.trim().is_empty()).or_else(|| src.reference.clone().filter(|x| !x.trim().is_empty())) else { continue };
            let shown = crate::references::shown_source(src);
            let what = shown.link.clone().filter(|l| !l.trim().is_empty()).or_else(|| shown.reference.clone()).unwrap_or_default();
            let name = shown.reference.clone().filter(|x| !x.trim().is_empty()).unwrap_or_else(|| what.clone());
            let g = *place.entry(cited.clone()).or_insert_with(|| {
                groups.push((cited.clone(), Vec::new()));
                groups.len() - 1
            });
            if seen.insert((g, r.statement.clone())) {
                groups[g].1.push((*i, name, what));
            }
        }
    }
    for (_, list) in groups.into_iter().filter(|(_, l)| l.len() >= MANY_FACTS) {
        let first = &now[list[0].0];
        let (name, what) = (&list[0].1, &list[0].2);
        let cited = if name == what { format!("`{}`", what) } else { format!("\"{}\" ({})", name, what) };
        let facts: Vec<String> = list.iter().take(5).map(|(j, _, _)| format!("{} (\"{}\")", where_words(&now[*j]), said(&now[*j].statement))).collect();
        let more = if list.len() > 5 { format!(" and {} more", list.len() - 5) } else { String::new() };
        out.push(warn(
            "W179",
            &first.file,
            subject(first),
            format!(
                "you cite {} as the proof for {} different facts: {}{}. A link is proof only for what is in it: check each fact is there, and point a fact you learned in an email, a call or a chat at that instead, or at both",
                cited,
                list.len(),
                facts.join("; "),
                more
            ),
            format!("One link is the proof for {} different facts: {}. Is each one in it?", list.len(), if name == what { what.clone() } else { format!("\"{}\"", name) }),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(files: &[(&str, &str)], tag: &str) -> (std::path::PathBuf, Ontology) {
        let dir = std::env::temp_dir().join(format!("lorefile-w185-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = crate::load_ontology(&dir).unwrap().0;
        (dir, ont)
    }

    #[test]
    fn a_question_a_persons_ai_raises_by_a_name_nobody_has_is_w185() {
        // 0.4.21: Priya's ChatGPT raised its questions `by: Acme`
        let base = "entity: Client\ndescription: A client.\nowner: Sam Lee\nproperties:\n  client_id: { type: string, key: true }\n";
        let people = "people:\n  - name: Ana Ruiz\n    also: [Ana R]\n  - name: Not a person\n    also: [Acme]\n";
        let (d0, before) = load(&[("ontology.yaml", "name: acme\n"), ("types/client.yaml", base), ("people.yaml", people)], "before");
        let with = |by: &str, status: &str| format!("{}decided:\n  - {{ by: {}, at: 2026-12-16, statement: Which team signs for Globex?, status: {} }}\n  - {{ by: {}, at: 2026-12-16, statement: Who owns the fee thread?, status: {} }}\n", base, by, status, by, status);
        let after_of = |by: &str, status: &str, tag: &str| load(&[("ontology.yaml", "name: acme\n"), ("types/client.yaml", &with(by, status)), ("people.yaml", people)], tag);
        let (d1, after) = after_of("Acme", "open", "acme");
        let got = raised_by(&before, &after, "Priya Shah");
        assert_eq!(got.len(), 1, "one warning a name: {:?}", got);
        assert_eq!(got[0].code, "W185");
        assert!(got[0].message.contains("`by: Acme`") && got[0].message.contains("you work for Priya Shah") && got[0].message.contains("and 1 more"), "{}", got[0].message);
        assert!(asks(&got[0]), "the AI looks, and may leave it");
        assert!(crate::validate::fix_for(&got[0]).is_some_and(|f| f.contains("the person you work for")));
        // the person, an owner, a people.yaml entry by its other spelling: never asked
        for (by, tag) in [("Priya Shah", "me"), ("priya shah", "me2"), ("Sam Lee", "owner"), ("Ana R", "also")] {
            let (d, after) = after_of(by, "open", tag);
            assert!(raised_by(&before, &after, "Priya Shah").is_empty(), "{}", by);
            let _ = std::fs::remove_dir_all(&d);
        }
        // a decision already made names whoever made it
        let (d2, after) = after_of("Globex", "decided", "decided");
        assert!(raised_by(&before, &after, "Priya Shah").is_empty());
        // a caller with no person is never asked
        assert!(raised_by(&before, &after, "").is_empty());
        // an app's caller is its sign-in: `by` the name it spells is that person, and a warning names the person
        // People knows, never the sign-in label (0.4.21 review)
        let (d3, after) = after_of("Priya Shah", "open", "signin");
        assert!(raised_by(&before, &after, "priyashah at harborpine.example").is_empty(), "the person a sign-in spells");
        let _ = std::fs::remove_dir_all(&d3);
        let (d4, after) = after_of("Acme", "open", "signin-acme");
        let got = raised_by(&before, &after, "samlee at harborpine.example");
        assert!(got.len() == 1 && got[0].message.contains("you work for Sam Lee"), "{:?}", got);
        let _ = std::fs::remove_dir_all(&d4);
        for d in [d0, d1, d2] {
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}
