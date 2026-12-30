//! The picture a review opens on (0.4.13, #139): what a suggestion changes, as the page draws it.
//!
//! Sections are the areas the big review accepts one at a time (`Big::areas`, with what each needs
//! from another and the groups to take together); cards are the entities something changes, each in
//! its section; connections are the links it adds, changes or removes. For context, things already
//! in the space that the suggestion does not change come grey: the other end of a changed connection,
//! and the neighbours one link away from a changed card, a few at most. Worked out once per version
//! of the suggestion and the space, with the rest of the big review (`big::get`), so a picture of
//! 1,000 changes costs one compile. Nothing here decides or writes.

use super::big::{area_key, area_of, Group};
use super::plural;
use super::words::label;
use crate::ontology::Ontology;
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Grey neighbours one link away from a changed card, at most, for context.
pub const NEIGHBOURS: usize = 48;
/// Grey cards at the other end of a changed connection, at most; past it the connection is drawn to
/// a "more" tile.
pub const ENDS: usize = 400;
/// Unchanged connections between cards of the picture, at most.
pub const SAME_LINKS: usize = 600;
/// A card's description, at most, in characters: the notes fetch the whole.
const WORDS: usize = 240;

struct Card {
    name: String,
    label: String,
    /// add, change, remove, rename; `touch` when only things about it change; `same` when grey.
    op: String,
    /// The area group it is accepted with (`area:Sales`); empty for a grey card.
    section: String,
    area: String,
    was: Option<String>,
    /// What changes about it that is not itself, by kind and change: `{"metric": {"add": 1}}`.
    about: BTreeMap<String, BTreeMap<String, usize>>,
    changes: usize,
    /// Why a grey card is there: `end` (a changed connection reaches it) or `near` (one link away).
    why: &'static str,
    /// What changes on a changed card, in words (0.4.19): "+ 3 fields: impressions, reach, frequency",
    /// "4 notes became 5 questions". Before, a card said "~ changed" and nothing of what.
    what: Vec<String>,
}

/// "impressions, reach, frequency"; past three, "impressions, reach and 4 more".
fn some(names: &[String]) -> String {
    if names.len() <= 3 {
        names.join(", ")
    } else {
        format!("{} and {} more", names[..2].join(", "), names.len() - 2)
    }
}

/// Where a note or a decision sits on an entity, to pair notes with the questions that took their place (0.4.19):
/// a row by its name as decisions give it ("Client:harbor-pine"), or "" for the entity and its fields.
fn row_scope(t: &crate::schema::TypeDef, r: &IndexMap<String, serde_yaml::Value>) -> String {
    let kp = t.key_property();
    let key = kp.as_ref().and_then(|k| r.get(k)).or_else(|| r.get("id")).or_else(|| r.get("name")).map(crate::ontology::yaml_words).unwrap_or_else(|| "?".into());
    format!("{}:{}", t.name, key)
}

/// The open questions kept as text in an entity's rows and its fields' descriptions before ("Open: …", W175)
/// that no longer read as one after (gone, or reworded into what is known), by where they sat (`row_scope`).
fn notes_gone(b: Option<&crate::schema::TypeDef>, t: Option<&crate::schema::TypeDef>) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    let Some(b) = b else { return out };
    let open = |v: Option<&serde_yaml::Value>| matches!(v, Some(serde_yaml::Value::String(s)) if crate::validate::reads_open(s));
    // each row after the change by its whole key (a composite one too), worked out once
    let full = |t: &crate::schema::TypeDef, r: &IndexMap<String, serde_yaml::Value>| t.key_properties().iter().map(|k| r.get(k).map(crate::ontology::yaml_words).unwrap_or_default()).collect::<Vec<_>>().join("|");
    let after: HashMap<String, &IndexMap<String, serde_yaml::Value>> = t.map(|t| t.instances.iter().map(|x| (full(t, x), x)).collect()).unwrap_or_default();
    let keyed = !b.key_properties().is_empty();
    for (i, r) in b.instances.iter().enumerate() {
        // only text that reads as an open question is looked at, so most rows cost one pass over their fields
        if !r.values().any(|v| open(Some(v))) {
            continue;
        }
        let scope = row_scope(b, r);
        // a row with no key is known by its place
        let now = if keyed { after.get(&full(b, r)).copied() } else { t.and_then(|t| t.instances.get(i)) };
        for (f, v) in r {
            if open(Some(v)) && !open(now.and_then(|x| x.get(f))) {
                *out.entry(scope.clone()).or_default() += 1;
            }
        }
    }
    for (f, p) in b.own_properties() {
        let now = t.and_then(|t| t.properties.get(f)).map(|q| serde_yaml::Value::String(q.normalize().description));
        if crate::validate::reads_open(&p.normalize().description) && !open(now.as_ref()) {
            *out.entry(String::new()).or_default() += 1;
        }
    }
    out
}

/// The open questions and the decisions each entity gains, on itself, a field or a row (0.4.19), by the definition
/// each opens, each with where it sits (`row_scope`) and whether it is a question. A decision is the same one by its
/// `id`, else by who, when and what (never by the name of what it is on, which a rename changes).
pub(super) fn gained(m: &Ontology, a: &Ontology) -> HashMap<String, Vec<(String, bool)>> {
    let same = |r: &crate::decisions::Row| match &r.id {
        Some(id) => format!("id|{}|{}", r.open, id.trim()),
        None => format!("{}|{}|{}|{}", r.by.trim(), r.at.trim(), r.statement.trim(), r.status),
    };
    let had: HashSet<String> = crate::decisions::all(m).iter().map(same).collect();
    let mut gained: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for r in crate::decisions::all(a).iter().filter(|r| !had.contains(&same(r))) {
        let scope = if r.on == "row" { r.name.clone() } else { String::new() };
        gained.entry(r.open.clone()).or_default().push((scope, r.status == "open" || r.status == "conflict"));
    }
    gained
}

/// What changes on an entity, in words, for its card (0.4.19): its fields by name, the notes it turned into
/// questions (paired where they sit: a row's notes with that row's questions), the decisions and rows it writes,
/// and what else its change says (a description, an area, an owner). `gained`: `gained`'s list for it.
pub(super) fn card_words(m: &Ontology, a: &Ontology, c: &Json, gained: &[(String, bool)]) -> Vec<String> {
    let mut out = Vec::new();
    let fields: Vec<Json> = c["fields"].as_array().cloned().unwrap_or_default();
    for (sym, op) in [("+", "add"), ("~", "change"), ("\u{2212}", "remove")] {
        let names: Vec<String> = fields.iter().filter(|f| f["op"] == op).filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
        if !names.is_empty() {
            out.push(format!("{} {}: {}", sym, plural(names.len(), "field"), some(&names)));
        }
    }
    let renamed: Vec<String> = fields.iter().filter(|f| f["op"] == "rename").map(|f| format!("{} \u{2192} {}", f["from"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or(""))).collect();
    if !renamed.is_empty() {
        out.push(format!("renamed {}", some(&renamed)));
    }
    let name = c["name"].as_str().unwrap_or("");
    let notes = notes_gone(m.type_(name), a.type_(name));
    let mut questions: HashMap<String, usize> = HashMap::new();
    for (scope, _) in gained.iter().filter(|(_, q)| *q) {
        *questions.entry(scope.clone()).or_default() += 1;
    }
    let decisions = gained.iter().filter(|(_, q)| !*q).count();
    // a row's notes and that row's questions pair up; what is left of either is said apart
    let (mut became, mut asked, mut dropped, mut new_q) = (0, 0, 0, 0);
    let mut scopes: Vec<&String> = notes.keys().chain(questions.keys()).collect();
    scopes.sort();
    scopes.dedup();
    for s in scopes {
        let (n, q) = (notes.get(s).copied().unwrap_or(0), questions.get(s).copied().unwrap_or(0));
        if n > 0 && q > 0 {
            became += n;
            asked += q;
        } else {
            dropped += n;
            new_q += q;
        }
    }
    if became > 0 {
        out.push(format!("{} became {}", plural(became, "note"), plural(asked, "question")));
    }
    if dropped > 0 {
        out.push(format!("{} removed, no question asked", plural(dropped, "note")));
    }
    if new_q > 0 {
        out.push(format!("+ {}", plural(new_q, "open question")));
    }
    if decisions > 0 {
        out.push(format!("+ {}", plural(decisions, "decision")));
    }
    let rows = c["rows_written"].as_u64().unwrap_or(0) as usize;
    if rows > 0 && became + dropped + asked + new_q + decisions == 0 {
        out.push(c["rows_say"].as_str().map(str::to_string).unwrap_or_else(|| format!("{} added", plural(rows, "row"))));
    }
    for d in c["diffs"].as_array().into_iter().flatten() {
        let after = d["after"].as_str().unwrap_or("");
        let said = match d["what"].as_str().unwrap_or("") {
            "description" => "new description".to_string(),
            "where rows come from" | "how columns map to the rows" => "rows read differently".to_string(),
            "area" => format!("moves to {}", after),
            "owner" if after.is_empty() => "no owner now".to_string(),
            "owner" => format!("owner: {}", after),
            "a kind of" if after.is_empty() => "no longer a kind of anything".to_string(),
            "a kind of" => format!("a kind of {}", after),
            _ => continue,
        };
        if !out.contains(&said) {
            out.push(said);
        }
    }
    out
}

fn short(s: &str) -> String {
    if s.chars().count() <= WORDS {
        return s.to_string();
    }
    let cut: String = s.chars().take(WORDS - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The picture of `changes` (as `compare_whole(m, a)` gives them, with `of` and `area` set by the
/// big review), in `areas`' order.
pub fn build(m: &Ontology, a: &Ontology, changes: &[Json], areas: &[Group]) -> Json {
    let mut cards: IndexMap<String, Card> = IndexMap::new();
    let on = |n: &str, gone: bool| -> &Ontology { if gone || a.type_(n).is_none() { m } else { a } };
    let new_card = |name: &str, op: &str, gone: bool| -> Card {
        let o = on(name, gone);
        let area = area_of(o, name);
        Card { name: name.to_string(), label: label(name), op: op.to_string(), section: area_key(&area), area, was: None, about: BTreeMap::new(), changes: 0, why: "", what: vec![] }
    };
    let mut across: Vec<Json> = Vec::new();
    let mut across_total = 0usize;
    let mut links: Vec<Json> = Vec::new();
    let mut area_ops: HashMap<String, String> = HashMap::new();
    let gained = gained(m, a);
    // the entities first, so a card's own change says what it is before anything about it does
    for c in changes.iter().filter(|c| c["kind"] == "entity") {
        let name = c["name"].as_str().unwrap_or("");
        let op = c["op"].as_str().unwrap_or("change");
        let mut card = new_card(name, op, op == "remove");
        card.was = c["from"].as_str().filter(|_| op == "rename").map(str::to_string);
        card.changes = 1;
        if op == "change" || op == "rename" {
            card.what = card_words(m, a, c, gained.get(name).map(|v| v.as_slice()).unwrap_or(&[]));
        }
        cards.insert(name.to_string(), card);
    }
    for c in changes.iter().filter(|c| c["kind"] != "entity") {
        let kind = c["kind"].as_str().unwrap_or("");
        let op = c["op"].as_str().unwrap_or("change");
        if kind == "area" {
            area_ops.insert(c["name"].as_str().unwrap_or("").to_string(), op.to_string());
            continue;
        }
        if kind == "link" {
            let (from, to) = (c["from"].as_str().unwrap_or(""), c["to"].as_str().unwrap_or(""));
            links.push(json!({ "from": from, "to": to, "name": c["link"], "label": c["link"].as_str().unwrap_or("").replace('_', " "), "op": op, "cardinality": c["cardinality"], "description": c["description"] }));
        }
        let Some(of) = c["of"].as_str().filter(|o| !o.is_empty()) else {
            across_total += 1;
            if across.len() < 50 {
                across.push(json!({ "kind": kind, "name": c["name"], "label": c["label"], "op": op }));
            }
            continue;
        };
        if !cards.contains_key(of) {
            if on(of, false).type_(of).is_none() {
                across_total += 1;
                continue;
            }
            cards.insert(of.to_string(), new_card(of, "touch", false));
        }
        let card = &mut cards[of];
        card.changes += 1;
        *card.about.entry(kind.to_string()).or_default().entry(op.to_string()).or_insert(0) += 1;
    }
    // the other end of a changed connection: grey when nothing about it changes
    let mut ends = 0usize;
    let mut left: HashSet<String> = HashSet::new();
    for l in &links {
        let to = l["to"].as_str().unwrap_or("");
        if cards.contains_key(to) {
            continue;
        }
        if ends >= ENDS || (a.type_(to).is_none() && m.type_(to).is_none()) {
            left.insert(to.to_string());
            continue;
        }
        let mut card = new_card(to, "same", l["op"] == "remove");
        card.section = String::new();
        card.why = "end";
        cards.insert(to.to_string(), card);
        ends += 1;
    }
    // neighbours one link away from a changed card, through links nothing here changes
    let changed: HashSet<(String, String, String)> = links.iter().map(|l| (l["from"].as_str().unwrap_or("").to_string(), l["name"].as_str().unwrap_or("").to_string(), l["to"].as_str().unwrap_or("").to_string())).collect();
    let mut by_end: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, r) in a.relationships.iter().enumerate() {
        by_end.entry(r.from.as_str()).or_default().push(i);
        if r.to != r.from {
            by_end.entry(r.to.as_str()).or_default().push(i);
        }
    }
    let mut near = 0usize;
    let mut same: Vec<Json> = Vec::new();
    let mut said: HashSet<usize> = HashSet::new();
    let shown: Vec<String> = cards.values().filter(|c| c.op != "same").map(|c| c.name.clone()).collect();
    for n in &shown {
        for &i in by_end.get(n.as_str()).map(|v| v.as_slice()).unwrap_or(&[]) {
            let r = &a.relationships[i];
            if changed.contains(&(r.from.clone(), r.name.clone(), r.to.clone())) || said.contains(&i) {
                continue;
            }
            let other = if r.from == *n { &r.to } else { &r.from };
            if !cards.contains_key(other.as_str()) {
                if near >= NEIGHBOURS || a.type_(other).is_none() {
                    if a.type_(other).is_some() {
                        left.insert(other.clone());
                    }
                    continue;
                }
                let mut card = new_card(other, "same", false);
                card.section = String::new();
                card.why = "near";
                cards.insert(other.to_string(), card);
                near += 1;
            }
            if same.len() < SAME_LINKS {
                said.insert(i);
                same.push(json!({ "from": r.from, "to": r.to, "name": r.name, "label": r.name.replace('_', " "), "op": "same", "cardinality": r.cardinality, "description": short(&r.description) }));
            }
        }
    }
    links.extend(same);
    // the sections: the big review's area groups, in its order; one for a card whose group it lacks
    let mut sections: Vec<Json> = Vec::new();
    let mut known: HashSet<String> = HashSet::new();
    let describe = |name: &str| -> String {
        a.manifest.domains.iter().chain(m.manifest.domains.iter()).find(|d| d.name == name).map(|d| short(&d.description)).unwrap_or_default()
    };
    let count = |key: &str| cards.values().filter(|c| c.section == key).count();
    for g in areas {
        let name = g.name.clone();
        known.insert(g.key.clone());
        sections.push(json!({ "key": g.key, "name": name, "description": describe(&name), "op": area_ops.get(&name).cloned().unwrap_or_default(), "entities": g.entities, "things": g.things, "needs": g.needs, "take": g.take, "cards": count(&g.key) }));
    }
    let mut extra: Vec<String> = cards.values().filter(|c| !c.section.is_empty() && !known.contains(&c.section)).map(|c| c.section.clone()).collect();
    extra.dedup();
    for key in extra {
        if known.insert(key.clone()) {
            let name = key.trim_start_matches("area:").to_string();
            sections.push(json!({ "key": key, "name": name, "description": describe(&name), "op": area_ops.get(&name).cloned().unwrap_or_default(), "entities": 0, "things": 0, "needs": [], "take": [], "cards": count(&key) }));
        }
    }
    let cards: Vec<Json> = cards
        .values()
        .map(|c| {
            let o = on(&c.name, c.op == "remove");
            let t = o.type_(&c.name);
            let mut j = json!({
                "name": c.name, "label": c.label, "op": c.op, "section": c.section, "area": c.area,
                "key": t.and_then(|t| t.key_property()), "fields": t.map(|t| t.properties.len()).unwrap_or(0),
                "description": t.map(|t| short(&t.description)).unwrap_or_default(), "changes": c.changes,
            });
            if let Some(p) = t.and_then(|t| t.parent.clone()) {
                j["kind_of"] = json!(p);
            }
            if let Some(w) = &c.was {
                j["was"] = json!(w);
            }
            if !c.about.is_empty() {
                j["about"] = json!(c.about);
            }
            if !c.why.is_empty() {
                j["why"] = json!(c.why);
            }
            if !c.what.is_empty() {
                j["what"] = json!(c.what);
            }
            j
        })
        .collect();
    json!({ "sections": sections, "cards": cards, "links": links, "there": { "ends": ends, "near": near, "more": left.len() }, "across": across, "across_total": across_total })
}
