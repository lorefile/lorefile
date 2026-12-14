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

use crate::decisions::Row;
use crate::ontology::Ontology;
use crate::validate::{Diag, Level, Subject};

/// Whether a warning is one of these: a question about what the suggestion means, which an agent may
/// answer by leaving it as it is (a decision that answers nothing, a description still true).
pub fn asks(d: &Diag) -> bool {
    matches!(d.code, "W177" | "W178" | "W179" | "W180")
}

/// How many facts one link may prove in a suggestion before an agent is asked to check each (W179).
pub const MANY_FACTS: usize = 3;

/// The warnings a suggestion gives by what it changes, `before` and `after` being the space without it
/// and with it. Empty when nothing it changes is left out of date.
pub fn of_change(before: &Ontology, after: &Ontology) -> Vec<Diag> {
    found(before, after).into_iter().map(|(d, _)| d).collect()
}

/// The same warnings as the review page asks a person: `{code, text}`, in plain words.
pub fn for_review(before: &Ontology, after: &Ontology) -> Vec<serde_json::Value> {
    found(before, after).into_iter().map(|(d, words)| serde_json::json!({ "code": d.code, "text": words, "file": d.file })).collect()
}

/// Each warning with the sentence a person reads for it.
fn found(before: &Ontology, after: &Ontology) -> Vec<(Diag, String)> {
    let mut out = Vec::new();
    twice_over(before, after, &mut out);
    let was = crate::decisions::all(before);
    let now = crate::decisions::all(after);
    let key = |r: &Row| format!("{}|{}|{}|{:?}|{}|{}|{}|{}|{:?}", r.on, r.open, r.name, r.id, r.by, r.at, r.status, r.statement, r.sources);
    let old: std::collections::HashSet<String> = was.iter().map(key).collect();
    let fresh: Vec<usize> = (0..now.len()).filter(|i| !old.contains(&key(&now[*i]))).collect();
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
    crate::ontology::snake(name).split(|c: char| c == '_' || c == ' ' || c == '-').filter(|w| !w.is_empty()).map(|w| {
        let w = w.to_lowercase();
        if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w }
    }).collect()
}

/// Fields that say nothing about what a row is (W180): every table has them.
const PLAIN_FIELDS: [&str; 8] = ["id", "name", "description", "created_at", "updated_at", "notes", "status", "date"];

/// W180: a new entity like one already there, a new link beside one already there.
fn twice_over(before: &Ontology, after: &Ontology, out: &mut Vec<(Diag, String)>) {
    for (name, t) in after.types.iter().filter(|(n, _)| before.type_(n).is_none()) {
        let mine = words(name);
        let fields: Vec<String> = t.properties.keys().map(|k| k.to_lowercase()).filter(|k| !PLAIN_FIELDS.contains(&k.as_str())).collect();
        for (other, o) in before.types.iter().filter(|(_, o)| o.retired.is_none()) {
            // a kind of the other, or its parent, is meant to be like it
            if t.parent.as_deref() == Some(other.as_str()) || o.parent.as_deref() == Some(name.as_str()) {
                continue;
            }
            let theirs = words(other);
            let shared: Vec<&String> = fields.iter().filter(|f| o.properties.keys().any(|k| k.eq_ignore_ascii_case(f))).collect();
            let same_name = mine == theirs;
            let held = !mine.is_empty() && !theirs.is_empty() && (mine.iter().all(|w| theirs.contains(w)) || theirs.iter().all(|w| mine.contains(w)));
            if !(same_name || (held && shared.len() >= 2)) {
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
    let had = |a: &str, b: &str| before.relationships.iter().filter(|r| r.retired.is_none()).find(|r| (r.from == a && r.to == b) || (r.from == b && r.to == a));
    for rel in after.relationships.iter().filter(|r| r.retired.is_none() && !before.relationships.iter().any(|b| b.from == r.from && b.name == r.name)) {
        // a link between two entities that were there before, which a link already joins
        if before.type_(&rel.from).is_none() || before.type_(&rel.to).is_none() {
            continue;
        }
        let Some(old) = had(&rel.from, &rel.to) else { continue };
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

/// What a decision is about, as a warning's subject says it: a row's, a field's or a binding's entity.
fn subject(r: &Row) -> (&'static str, String) {
    match r.on {
        "metric" | "variant" => ("metric", r.open.clone()),
        "guardrail" => ("guardrail", r.open.clone()),
        "word" => ("term", r.open.clone()),
        "action" | "skip" => ("action", r.open.clone()),
        "function" => ("function", r.open.clone()),
        "source" => ("source", r.open.clone()),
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
        let same_day = now.iter().filter(|x| x.on == open.on && x.open == open.open && x.name == open.name && x.id.is_none() && x.at.trim() == open.at.trim()).count();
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

/// W179: one link (or one file) cited as the proof for `MANY_FACTS` or more different facts this suggestion adds.
fn one_link_many_facts(now: &[Row], fresh: &[usize], out: &mut Vec<(Diag, String)>) {
    // grouped by what is cited, in the order first cited: its link, or its path when it has none
    let mut groups: Vec<(String, Vec<(usize, String, String)>)> = Vec::new();
    for i in fresh {
        let r = &now[*i];
        for src in r.sources.iter().filter(|s| crate::references::is_reference(s)) {
            // grouped by what is really cited; said as answers show it (a secret link or path is "(not shown)")
            let Some(cited) = src.link.clone().filter(|l| !l.trim().is_empty()).or_else(|| src.reference.clone().filter(|x| !x.trim().is_empty())) else { continue };
            let shown = crate::references::shown_source(src);
            let what = shown.link.clone().filter(|l| !l.trim().is_empty()).or_else(|| shown.reference.clone()).unwrap_or_default();
            let name = shown.reference.clone().filter(|x| !x.trim().is_empty()).unwrap_or_else(|| what.clone());
            match groups.iter_mut().find(|(w, _)| *w == cited) {
                Some((_, list)) => {
                    if !list.iter().any(|(j, _, _)| now[*j].statement == r.statement) {
                        list.push((*i, name, what));
                    }
                }
                None => groups.push((cited, vec![(*i, name, what)])),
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
