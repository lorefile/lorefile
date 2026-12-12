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
        Card { name: name.to_string(), label: label(name), op: op.to_string(), section: area_key(&area), area, was: None, about: BTreeMap::new(), changes: 0, why: "" }
    };
    let mut across: Vec<Json> = Vec::new();
    let mut across_total = 0usize;
    let mut links: Vec<Json> = Vec::new();
    let mut area_ops: HashMap<String, String> = HashMap::new();
    // the entities first, so a card's own change says what it is before anything about it does
    for c in changes.iter().filter(|c| c["kind"] == "entity") {
        let name = c["name"].as_str().unwrap_or("");
        let op = c["op"].as_str().unwrap_or("change");
        let mut card = new_card(name, op, op == "remove");
        card.was = c["from"].as_str().filter(|_| op == "rename").map(str::to_string);
        card.changes = 1;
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
            j
        })
        .collect();
    json!({ "sections": sections, "cards": cards, "links": links, "there": { "ends": ends, "near": near, "more": left.len() }, "across": across, "across_total": across_total })
}
