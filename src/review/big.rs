//! Reviewing a large proposal (specs/2026-11-28-readiness-build-spec.md, Part 7 "Reviewing a
//! bundle", Part 8, work package 10): a bundle, an import, or anything over about 50 changes.
//!
//! Nobody reads 1,500 change cards, so the review opens on a summary: what it adds by kind, by
//! area, what to look at first, and buttons to accept all of it or one area (or one kind of
//! thing) at a time. The whole proposal is compiled and checked once per version (`get`): the
//! summary, the cards (50 at a time, grouped by entity) and the groups all read that one result.
//!
//! **Groups.** Every thing a file of the proposal defines (an entity, a guardrail, a word …)
//! belongs to the area of the entity it is about, and to a kind of thing. Accepting a group takes
//! its things out of the proposal: a file whose things are all in the group goes whole; a file
//! that holds things of several groups (a glossary, `ontology.yaml`'s areas) goes as main's text
//! with only that group's items laid in. What a group points at that sits in another group (a
//! link from Stands to an entity in Runways) is named, and the person can take both. What
//! belongs to no group (by area, a function; always, the space's own keys) waits for Accept all:
//! Accept beside a group writes what that group's cards show and nothing else (`only_shown`).
//! Nothing here writes: the caller merges the plan through the save gate.

use super::{agent_label, compare_whole, fingerprint, headline, how_words, lets_through, own_texts, overlay, plural, prepare, questions, Ctx, Prepared, READ_ONLY};
use crate::ontology::Ontology;
use crate::proposals::Proposal;
use crate::validate::Report;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

/// A proposal with this many changes or more is reviewed summary first, and drawn as no ghost.
pub const LARGE_CHANGES: usize = 50;
/// A proposal of more files than this is large before anything is compiled.
pub const LARGE_FILES: usize = 20;
/// Cards on one page of a large review.
pub const CARDS: usize = 50;
/// Files on one page of a large review's file list.
pub const FILES: usize = 200;

/// A bundle, an import, or more than `LARGE_FILES` files: large, known without compiling anything.
pub fn large_by_shape(p: &Proposal) -> bool {
    if p.check.is_some() {
        return false;
    }
    let files = if p.files.is_empty() { usize::from(!p.file.is_empty()) } else { p.files.len() };
    p.kind == crate::bundle::BUNDLE || p.kind == crate::bundle::IMPORT || files > LARGE_FILES
}

// ---------------------------------------------------------------------------
// What a file of the proposal holds
// ---------------------------------------------------------------------------

/// The lists a file can hold, the key that names an item in each, and the kind of thing it is.
const LISTS: [(&str, &str, &str); 10] = [
    ("entities", "entity", "entity"),
    ("relationships", "relationship", "relationship"),
    ("constraints", "id", "rule"),
    ("actions", "action", "action"),
    ("sources", "connection", "source"),
    ("metrics", "metric", "metric"),
    ("functions", "function", "function"),
    ("field_sets", "field_set", "field_set"),
    ("terms", "term", "word"),
    ("areas", "name", "area"),
];

/// A file that is one thing: its key and kind.
const SINGLE: [(&str, &str); 7] = [("entity", "entity"), ("relationship", "relationship"), ("action", "action"), ("connection", "source"), ("metric", "metric"), ("function", "function"), ("field_set", "field_set")];

/// One thing a file of the proposal defines or removes.
#[derive(Debug, Clone)]
struct Item {
    kind: &'static str,
    name: String,
    /// The list it sits in (`terms`), or `None` when the file is the thing.
    list: Option<&'static str>,
    /// Area groups (`area:Stands`); empty: it belongs to none, and waits for Accept all.
    area: Vec<String>,
    /// Kind groups (`kind:rule`).
    kinds: Vec<String>,
    /// New things of the proposal it points at: (kind, name, how).
    needs: Vec<(&'static str, String, &'static str)>,
    /// The proposal takes it away.
    removed: bool,
}

#[derive(Debug, Clone)]
struct FileItems {
    file: String,
    items: Vec<Item>,
    /// Its other keys differ from main's (`params:`, `time_zone:`): they are no group's.
    own: bool,
}

/// One group a person can accept: an area, or a kind of thing.
#[derive(Debug, Clone)]
pub struct Group {
    pub key: String,
    pub name: String,
    /// Entities it adds.
    pub entities: usize,
    /// Changes it holds.
    pub things: usize,
    /// What it needs from other groups, in words.
    pub needs: Vec<Json>,
    /// Itself and every group it needs, through them too: "take both".
    pub take: Vec<String>,
}

/// The whole proposal, compiled and checked once.
pub struct Big {
    /// Why it can't be accepted as it is (the files moved on since), if so.
    pub stale: Option<String>,
    /// Applied to today's files (a proposal made from ops, after the files moved on).
    pub replayed: bool,
    /// Every change, each with `of` (the entity it belongs to), `area` and `kinds` (its groups).
    pub changes: Vec<Json>,
    /// What Accept all writes.
    pub files: Vec<(String, String)>,
    pub fingerprint: String,
    pub errors: Vec<Json>,
    pub questions: Vec<Json>,
    /// The open questions it answers, which leave To settle when it is accepted (0.4.18), in words.
    pub settles: Vec<String>,
    pub warnings: usize,
    /// What it does to the warnings the space already had (0.4.19).
    pub other_warnings: super::OldWarnings,
    /// The same changes as the list a person reads (0.4.38, `changelist`), as Publish and a save's card draw it.
    pub changelist: Json,
    pub first: Vec<Json>,
    /// What it lets through that was stopped, asked about or hidden before.
    pub lets_through: Vec<String>,
    pub areas: Vec<Group>,
    pub kinds: Vec<Group>,
    pub headline: String,
    /// What the space's policy says of it while it waits (preview `origin-policy@1`): shown on the
    /// card as the single-file card shows it; a denied one can't be accepted (re-check of lane D, 2).
    pub policy: Option<crate::policy::Judged>,
    /// It changes the space's policy itself: the card's note says so.
    pub policy_note: Option<String>,
    /// What the review's Picture tab draws (`picture::build`): sections, cards, connections.
    pub picture: Json,
    /// The files and links it adds as evidence, kept in the user's own storage (0.4.17).
    pub references: Vec<Json>,
    items: Vec<FileItems>,
    defined: HashMap<(String, String), (usize, usize)>,
}

pub(super) fn area_key(area: &str) -> String {
    format!("area:{}", area)
}

pub(super) fn area_of(o: &Ontology, entity: &str) -> String {
    o.domain_of(entity).filter(|a| !a.trim().is_empty()).unwrap_or_else(|| "Other".into())
}

/// The entity names an action input or a list type names: `Flight`, `list<Flight>`, `Flight[]`.
fn type_in(o: &Ontology, t: &str) -> Option<String> {
    let s = t.trim().trim_start_matches("list<").trim_end_matches('>').trim_end_matches("[]").trim();
    o.type_(s).map(|t| t.name.clone())
}

/// The entities a thing is about: what puts it in an area.
fn owners(o: &Ontology, kind: &str, name: &str) -> Vec<String> {
    match kind {
        "entity" => vec![name.to_string()],
        // a link is named `From.name`: its entity is in its name
        "link" => name.split_once('.').map(|(f, _)| vec![f.to_string()]).unwrap_or_default(),
        "relationship" => o.relationships.iter().find(|r| r.name == name).map(|r| vec![r.from.clone()]).unwrap_or_default(),
        "rule" => match o.constraints.get(name) {
            Some(c) => {
                let target = c.applies_to.trim();
                // the entity as the space spells it, so its area is found however the rule wrote it
                if let Some(t) = o.type_(target) {
                    vec![t.name.clone()]
                } else if let Some(t) = target.split_once('.').and_then(|(f, _)| o.type_(f)) {
                    vec![t.name.clone()]
                } else if o.actions.contains_key(target) {
                    owners(o, "action", target)
                } else {
                    // a link by its bare name (`accepted_at_unit`): the entity it starts at
                    o.relationships.iter().find(|r| r.name == target).map(|r| vec![r.from.clone()]).unwrap_or_default()
                }
            }
            None => vec![],
        },
        "action" => o.actions.get(name).and_then(|a| a.entities_taken().iter().find_map(|t| type_in(o, t))).into_iter().collect(),
        "word" => o.glossary.iter().find(|g| g.term == name).and_then(|g| o.type_(&g.means).map(|t| vec![t.name.clone()])).unwrap_or_default(),
        "metric" => o.metrics.get(name).map(|m| crate::plane::metric_entities(m, o).into_iter().take(1).collect()).unwrap_or_default(),
        "source" => {
            let mut out: Vec<String> = o.types.values().filter(|t| t.source.as_ref().map(|s| s.connection == name).unwrap_or(false) || t.sample.as_ref().map(|s| s.connection == name).unwrap_or(false)).map(|t| t.name.clone()).collect();
            for m in o.metrics.values().filter(|m| m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|s| s.connection == name)) {
                out.extend(crate::plane::metric_entities(m, o).into_iter().take(1));
            }
            out.dedup();
            out
        }
        "field_set" => o.types.values().filter(|t| t.includes.iter().any(|i| match i {
            crate::schema::Include::Set(s) => s == name,
            crate::schema::Include::Prefixed(p) => p.set == name,
        })).map(|t| t.name.clone()).collect(),
        _ => vec![],
    }
}

fn kind_group(kind: &str) -> &'static str {
    match kind {
        "entity" | "link" | "relationship" | "field_set" | "area" => "kind:entity",
        "rule" => "kind:rule",
        "action" => "kind:action",
        "metric" | "function" => "kind:metric",
        "word" => "kind:word",
        "source" => "kind:source",
        _ => "kind:entity",
    }
}

/// The areas a thing of `o` belongs to (`Baggage / Screening`, "Other" for an entity with
/// none), through the entities it is about: an entity itself, a link's or a relationship's start,
/// what a guardrail applies to (by entity, link or action), an action's input, what a word means,
/// what a metric counts first, what a source or a field set serves. Empty for a thing about no
/// entity (a function, a metric that counts none). What "Baggage" holds, said once: the big
/// review's area groups and Accept this area (`trust::area_plan`) both read it.
pub fn areas_of_thing(o: &Ontology, kind: &str, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in owners(o, kind, name) {
        let a = area_of(o, &e);
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// The groups of a thing in `o`: (area groups, kind groups).
fn groups_of(o: &Ontology, kind: &str, name: &str) -> (Vec<String>, Vec<String>) {
    let area: Vec<String> = areas_of_thing(o, kind, name).iter().map(|a| area_key(a)).collect();
    let kinds = match kind {
        // a source travels with what reads it
        "source" => {
            let mut k: Vec<String> = Vec::new();
            if o.types.values().any(|t| t.source.as_ref().map(|s| s.connection == name).unwrap_or(false) || t.sample.as_ref().map(|s| s.connection == name).unwrap_or(false)) {
                k.push("kind:entity".into());
            }
            if o.metrics.values().any(|m| m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|s| s.connection == name)) {
                k.push("kind:metric".into());
            }
            if k.is_empty() {
                k.push("kind:source".into());
            }
            k
        }
        _ => vec![kind_group(kind).to_string()],
    };
    (area, kinds)
}

/// The new things (not in `m`) a thing of `a` points at.
fn needs_of(a: &Ontology, m: &Ontology, kind: &str, name: &str) -> Vec<(&'static str, String, &'static str)> {
    let mut out: Vec<(&'static str, String, &'static str)> = Vec::new();
    let new_type = |n: &str| a.type_(n).is_some() && m.type_(n).is_none();
    match kind {
        "entity" => {
            if let Some(t) = a.type_(name) {
                if let Some(p) = t.parent.as_deref().filter(|p| new_type(p)) {
                    out.push(("entity", p.to_string(), "extend"));
                }
                for r in t.relationships.values() {
                    if new_type(&r.to) && r.to != name {
                        out.push(("entity", r.to.clone(), "link"));
                    }
                }
                for i in &t.includes {
                    let s = match i {
                        crate::schema::Include::Set(s) => s.clone(),
                        crate::schema::Include::Prefixed(p) => p.set.clone(),
                    };
                    if a.field_sets.contains_key(&s) && !m.field_sets.contains_key(&s) {
                        out.push(("field_set", s, "include"));
                    }
                }
                for s in t.source.iter().chain(t.sample.iter()) {
                    if a.sources.contains_key(&s.connection) && !m.sources.contains_key(&s.connection) {
                        out.push(("source", s.connection.clone(), "source"));
                    }
                }
            }
        }
        "relationship" => {
            for r in a.relationships.iter().filter(|r| r.name == name || r.qualified() == name) {
                for e in [&r.from, &r.to] {
                    if new_type(e) {
                        out.push(("entity", e.clone(), "link"));
                    }
                }
            }
        }
        "rule" => {
            if let Some(c) = a.constraints.get(name) {
                let t = c.applies_to.trim();
                let head = t.split_once('.').map(|(f, _)| f).unwrap_or(t);
                if new_type(head) {
                    out.push(("entity", head.to_string(), "rule"));
                } else if a.actions.contains_key(t) && !m.actions.contains_key(t) {
                    out.push(("action", t.to_string(), "rule"));
                } else if a.type_(head).is_none() && !a.actions.contains_key(t) {
                    // a link by its bare name: it comes with the entity it starts at
                    for r in a.relationships.iter().filter(|r| r.name == t && !m.relationships.iter().any(|o| o.name == t && o.from == r.from)) {
                        if a.type_(&r.from).is_some() {
                            out.push(("entity", r.from.clone(), "rule"));
                        }
                    }
                }
            }
        }
        "action" => {
            if let Some(x) = a.actions.get(name) {
                for t in x.entities_taken() {
                    if let Some(e) = type_in(a, &t).filter(|e| m.type_(e).is_none()) {
                        out.push(("entity", e, "action"));
                    }
                }
                for c in &x.checks {
                    if a.constraints.contains_key(c) && !m.constraints.contains_key(c) {
                        out.push(("rule", c.clone(), "check"));
                    }
                }
            }
        }
        "metric" => {
            if let Some(x) = a.metrics.get(name) {
                for s in x.source.iter().chain(x.variants.iter().map(|v| &v.source)) {
                    if a.sources.contains_key(&s.connection) && !m.sources.contains_key(&s.connection) {
                        out.push(("source", s.connection.clone(), "source"));
                    }
                }
            }
        }
        "function" => {
            if let Some(f) = a.functions.get(name) {
                for t in f.inputs.values().chain(f.outputs.values()) {
                    if let Some(e) = type_in(a, t).filter(|e| m.type_(e).is_none()) {
                        out.push(("entity", e, "function"));
                    }
                }
                if let Some(server) = f.runs.as_ref().map(|r| r.server.as_str()).filter(|s| !s.is_empty()) {
                    for s in a.sources.values().filter(|s| (s.connection == server || s.server.as_deref() == Some(server)) && !m.sources.contains_key(&s.connection)) {
                        out.push(("source", s.connection.clone(), "source"));
                    }
                }
            }
        }
        "word" => {
            if let Some(g) = a.glossary.iter().find(|g| g.term == name) {
                if new_type(&g.means) {
                    out.push(("entity", g.means.clone(), "word"));
                }
            }
        }
        _ => {}
    }
    out.sort();
    out.dedup();
    out
}

fn mapping(v: &Yaml) -> Option<&serde_yaml::Mapping> {
    v.as_mapping()
}

fn key_str(v: &Yaml, key: &str) -> Option<String> {
    v.get(key).and_then(|x| match x {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    })
}

/// The things one file of the proposal holds (and the ones it takes away from main's text).
fn items_of(rel: &str, theirs: &str, base: Option<&str>, a: &Ontology, m: &Ontology) -> Vec<Item> {
    let parse = |t: &str| serde_yaml::from_str::<Yaml>(t).ok().filter(|v| v.is_mapping());
    let Some(tv) = parse(theirs) else { return vec![] };
    let bv = base.and_then(parse);
    let make = |kind: &'static str, name: String, list: Option<&'static str>, removed: bool| -> Item {
        let o = if removed { m } else { a };
        let (area, kinds) = groups_of(o, kind, &name);
        let needs = if removed { vec![] } else { needs_of(a, m, kind, &name) };
        Item { kind, name, list, area, kinds, needs, removed }
    };
    if rel.ends_with("ontology.yaml") || rel.ends_with("ontology.yml") {
        // `ontology.yaml`: its areas are items; the rest of it is no group's (`own_keys`)
    } else if let Some((key, kind)) = SINGLE.iter().find(|(k, _)| tv.get(*k).is_some()) {
        return key_str(&tv, key).map(|n| vec![make(kind, n, None, false)]).unwrap_or_default();
    }
    let mut out = Vec::new();
    for (list, key, kind) in LISTS {
        let items = |v: &Yaml| -> Vec<(String, Yaml)> { v.get(list).and_then(|l| l.as_sequence()).map(|s| s.iter().filter_map(|i| key_str(i, key).map(|n| (n, i.clone()))).collect()).unwrap_or_default() };
        let now = items(&tv);
        let was: HashMap<String, Yaml> = bv.as_ref().map(items).unwrap_or_default().into_iter().collect();
        for (n, v) in &now {
            // an item the proposal leaves as main has it belongs to no group: it changes nothing
            if was.get(n) == Some(v) {
                continue;
            }
            out.push(make(kind, n.clone(), Some(list), false));
        }
        for n in was.keys().filter(|n| !now.iter().any(|(m, _)| m == *n)) {
            out.push(make(kind, n.clone(), Some(list), true));
        }
    }
    out
}

/// Whether a file's keys that are no list of things differ from main's: `ontology.yaml`'s own, people. A
/// file that is one definition has none, and one that only moves lines or comments neither.
fn own_keys(rel: &str, theirs: &str, base: Option<&str>) -> bool {
    let parse = |t: &str| serde_yaml::from_str::<Yaml>(t).ok();
    let Some(tv) = parse(theirs) else { return true };
    let manifest = rel.ends_with("ontology.yaml") || rel.ends_with("ontology.yml");
    if !manifest && SINGLE.iter().any(|(k, _)| tv.get(*k).is_some()) {
        return false;
    }
    let rest = |v: Option<Yaml>| -> serde_yaml::Mapping { v.and_then(|v| v.as_mapping().cloned()).unwrap_or_default().into_iter().filter(|(k, _)| !LISTS.iter().any(|(l, _, _)| k.as_str() == Some(l))).collect() };
    rest(Some(tv)) != rest(base.and_then(parse))
}

/// One file with only the items `takes` says laid over main's text (`base`): items of other
/// groups, and the keys that are no item (a param, the time zone), stay as main has them. A file main
/// doesn't have brings its own.
fn merge_partial(base: Option<&str>, theirs: &str, takes: &dyn Fn(&str, &str) -> bool) -> Result<String, String> {
    let parse = |t: &str| serde_yaml::from_str::<Yaml>(t).map_err(|e| e.to_string());
    let tv = parse(theirs)?;
    let bv = match base {
        Some(b) if !b.trim().is_empty() => parse(b)?,
        _ => Yaml::Mapping(Default::default()),
    };
    let (Some(tm), Some(bm)) = (mapping(&tv), mapping(&bv)) else { return Err("not a mapping".into()) };
    let list_of = |k: &Yaml| -> Option<(&'static str, &'static str)> { k.as_str().and_then(|s| LISTS.iter().find(|(l, _, _)| *l == s).map(|(l, key, _)| (*l, *key))) };
    let merged_list = |list: &str, key: &str, b: Option<&Yaml>, t: Option<&Yaml>| -> Yaml {
        let empty = Vec::new();
        let bs = b.and_then(|x| x.as_sequence()).unwrap_or(&empty);
        let ts = t.and_then(|x| x.as_sequence()).unwrap_or(&empty);
        let tname = |i: &Yaml| key_str(i, key);
        let mut out: Vec<Yaml> = Vec::new();
        for bi in bs {
            match tname(bi) {
                Some(n) => match ts.iter().find(|ti| tname(ti).as_deref() == Some(n.as_str())) {
                    Some(ti) if takes(list, &n) => out.push(ti.clone()),
                    Some(_) => out.push(bi.clone()),
                    None if takes(list, &n) => {}
                    None => out.push(bi.clone()),
                },
                None => out.push(bi.clone()),
            }
        }
        for ti in ts {
            if let Some(n) = tname(ti) {
                let in_base = bs.iter().any(|bi| tname(bi).as_deref() == Some(n.as_str()));
                if !in_base && takes(list, &n) {
                    out.push(ti.clone());
                }
            }
        }
        Yaml::Sequence(out)
    };
    let mut out = serde_yaml::Mapping::new();
    for (k, v) in tm {
        match list_of(k) {
            Some((list, key)) => {
                out.insert(k.clone(), merged_list(list, key, bm.get(k), Some(v)));
            }
            None if bm.is_empty() => {
                out.insert(k.clone(), v.clone());
            }
            None => {
                if let Some(v) = bm.get(k) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    for (k, v) in bm {
        if tm.contains_key(k) {
            continue;
        }
        match list_of(k) {
            Some((list, key)) => {
                let l = merged_list(list, key, Some(v), None);
                if l.as_sequence().map(|s| !s.is_empty()).unwrap_or(false) {
                    out.insert(k.clone(), l);
                }
            }
            None => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    // in the style of main's file (the proposal's for a new one): its indent and lists kept (#63)
    crate::patch::write_yaml(base.filter(|b| !b.trim().is_empty()).unwrap_or(theirs), &Yaml::Mapping(out))
}

// ---------------------------------------------------------------------------
// Checking it once
// ---------------------------------------------------------------------------

/// The cache key part that changes when the proposal does: its state and every text it holds.
fn proposal_version(p: &Proposal) -> String {
    let parts: Vec<(String, String)> = p.parts().into_iter().map(|(f, t, b)| (f, format!("{}\u{0}{}", t, b))).collect();
    format!("{}:{}:{}", p.status, p.accepted_groups.len(), fingerprint(&parts))
}

struct Cache {
    kept: Vec<(String, Arc<Big>)>,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { kept: Vec::new() }))
}

/// The compiles of proposals reviewed whole (for their picture, issue 139), kept apart, so opening
/// small reviews never pushes a large proposal's compile out of [`cache`].
fn small_cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { kept: Vec::new() }))
}

/// One check at a time: two requests for the same large proposal wait for one compile.
fn computing() -> &'static Mutex<()> {
    static C: OnceLock<Mutex<()>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(()))
}

/// The proposal compiled and checked against `ont` (whose files are at `version`, the space's
/// fingerprint as the caller has it): kept, so opening the review again, a page of cards or a
/// group reads the same result instead of compiling every file again.
pub fn get(ont: &Ontology, report: &Report, version: &str, p: &Proposal) -> Arc<Big> {
    get_in(cache(), ont, report, version, p)
}

/// As [`get`], for a proposal the review shows whole (not summary first): kept with the other small
/// ones. Either keeps what the other has already compiled.
pub fn get_small(ont: &Ontology, report: &Report, version: &str, p: &Proposal) -> Arc<Big> {
    get_in(small_cache(), ont, report, version, p)
}

/// [`get`] when the proposal is large by its shape (a bundle, an import, many files), else [`get_small`].
pub fn get_for(ont: &Ontology, report: &Report, version: &str, p: &Proposal) -> Arc<Big> {
    if large_by_shape(p) {
        get(ont, report, version, p)
    } else {
        get_small(ont, report, version, p)
    }
}

fn get_in(store: &'static Mutex<Cache>, ont: &Ontology, report: &Report, version: &str, p: &Proposal) -> Arc<Big> {
    let key = format!("{}|{}|{}|{}", ont.root.display(), p.id, proposal_version(p), version);
    let find = || [cache(), small_cache()].iter().find_map(|c| c.lock().unwrap_or_else(|e| e.into_inner()).kept.iter().find(|(k, _)| *k == key).map(|(_, b)| b.clone()));
    if let Some(b) = find() {
        return b;
    }
    let _one = computing().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = find() {
        return b;
    }
    let b = Arc::new(compute(ont, report, p));
    let mut c = store.lock().unwrap_or_else(|e| e.into_inner());
    // another version of the same proposal in the same space is done with
    let same = format!("{}|{}|", ont.root.display(), p.id);
    c.kept.retain(|(k, _)| !k.starts_with(&same));
    c.kept.push((key, b.clone()));
    while c.kept.len() > 6 {
        c.kept.remove(0);
    }
    b
}

/// The proposal compiled and checked against `ont`, as [`get`] does, and not kept: for the library's
/// listing, which compiles each import or bundle once per call and never reads an answer worked
/// out for files read before (#58).
pub fn fresh(ont: &Ontology, report: &Report, p: &Proposal) -> Big {
    compute(ont, report, p)
}

/// What Accept writes, and the space compiled and checked with it.
type Checked = (Vec<(String, String)>, Ontology, Report);

fn compute(ont: &Ontology, report: &Report, p: &Proposal) -> Big {
    let pending = p.status == "pending";
    let mut big = Big {
        settles: vec![],
        stale: None,
        replayed: false,
        changes: vec![],
        files: vec![],
        fingerprint: String::new(),
        errors: vec![],
        questions: vec![],
        warnings: 0,
        other_warnings: super::OldWarnings::unknown(report),
        first: vec![],
        lets_through: vec![],
        areas: vec![],
        kinds: vec![],
        headline: String::new(),
        changelist: Json::Null,
        policy: None,
        policy_note: None,
        picture: Json::Null,
        references: vec![],
        items: vec![],
        defined: HashMap::new(),
    };
    // what it changes: against today's space while it waits, against its own texts once decided
    let fresh: Option<Checked> = if pending {
        match prepare(ont, p) {
            Prepared::Fresh { files, .. } => overlay(&ont.root, &files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect::<Vec<_>>()).map(|(a, r)| (files, a, r)),
            Prepared::Replayed { files, .. } => {
                big.replayed = true;
                overlay(&ont.root, &files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect::<Vec<_>>()).map(|(a, r)| (files, a, r))
            }
            Prepared::Stale { why } => {
                big.stale = Some(why);
                None
            }
        }
    } else {
        None
    };
    let (m_own, a_own) = match &fresh {
        Some(_) => (None, None),
        None => match own_texts(ont, p) {
            Some((b, a)) => (Some(b), Some(a)),
            None => (None, None),
        },
    };
    let (m, a): (&Ontology, &Ontology) = match (&fresh, &m_own, &a_own) {
        (Some((_, a, _)), _, _) => (ont, a),
        (None, Some(b), Some(a)) => (b, a),
        _ => {
            if pending && big.stale.is_none() {
                big.stale = Some("The proposed files do not load; set it aside and ask the agent again.".into());
            }
            // its files don't load: the title it was sent with, never "a change that changes nothing"
            big.headline = p.headline.clone().filter(|h| !h.trim().is_empty()).unwrap_or_else(|| { let t = title(p); if t.is_empty() { headline(p, &[]) } else { t } });
            return big;
        }
    };
    let mut changes = compare_whole(m, a);
    big.changelist = crate::changelist::of(m, a, &changes, None, None, crate::changelist::PAGE);
    big.lets_through = lets_through(m, a, &changes);
    big.references = crate::references::added(m, a);
    // each change: the entity it belongs to, and its groups
    for c in changes.iter_mut() {
        let kind = c["kind"].as_str().unwrap_or("").to_string();
        let name = c["name"].as_str().unwrap_or("").to_string();
        let gone = c["op"] == "remove";
        let o = if gone { m } else { a };
        // what stops being private goes with the definition it is about
        let about = if kind == "private" { c["of_kind"].as_str().unwrap_or("").to_string() } else { kind.clone() };
        let (mut area, mut kinds) = groups_of(o, &about, &name);
        if matches!(kind.as_str(), "space" | "policy" | "people") {
            (area, kinds) = (vec![], vec![]);
        }
        if about == "area" {
            // an area goes with what sits in it (a top area with each of its sub-areas): settled below
            area = vec![];
            kinds = vec!["kind:entity".into()];
        }
        // what serves many (a source, a field set) or none (an area, a function) sits across the space
        let of = if matches!(kind.as_str(), "source" | "field_set" | "area" | "function" | "space" | "policy" | "people") { None } else { owners(o, &about, &name).into_iter().next() };
        c["of"] = json!(of);
        c["area"] = json!(area);
        c["kinds"] = json!(kinds);
    }
    let inside: Vec<String> = changes.iter().filter(|c| c["kind"] != "area").flat_map(|c| c["area"].as_array().cloned().unwrap_or_default()).filter_map(|g| g.as_str().map(str::to_string)).collect::<HashSet<_>>().into_iter().collect();
    for c in changes.iter_mut().filter(|c| c["kind"] == "area") {
        let name = c["name"].as_str().unwrap_or("").to_string();
        let mut g: Vec<String> = inside.iter().filter(|k| crate::ontology::in_area(k.trim_start_matches("area:"), &name)).cloned().collect();
        g.sort();
        if g.is_empty() {
            g.push(area_key(&name));
        }
        c["area"] = json!(g);
    }
    // a bundle that changes the policy is headlined as one, and says so in a note, as the
    // single-file card does; what the policy asks of it is on the card (re-check of lane D, 2)
    big.headline = super::policy_headline(p, m, a, &changes).unwrap_or_else(|| headline(p, &changes));
    if fresh.is_some() {
        big.policy_note = super::policy_note(m, a);
        if crate::policy::guards(ont) {
            big.policy = Some(crate::policy::judge(ont, a, crate::policy::agent_proposed(p))).filter(|j| !j.is_empty());
        }
    }
    if let Some((files, a_ont, a_rep)) = &fresh {
        big.fingerprint = fingerprint(files);
        let (mut qs, errors, other) = questions(report, a_ont, a_rep, p);
        // what it leaves out of date or says twice (0.4.18, W177 to W180): a large review asks it too
        qs.extend(crate::self_check::for_review(ont, a_ont));
        big.settles = crate::self_check::settles(ont, a_ont);
        big.warnings = qs.iter().filter(|q| q.get("code").and_then(|c| c.as_str()).map(|c| c.starts_with('W')).unwrap_or(false)).count();
        big.errors = errors;
        big.other_warnings = other;
        big.first = look_first(m, a_ont, report, a_rep, &changes);
        big.questions = qs;
        // the things each file holds, for accepting by group
        for (f, t) in files {
            let base = crate::store::read(&ont.root, f).ok();
            let items = items_of(f, t, base.as_deref(), a_ont, m);
            let own = own_keys(f, t, base.as_deref());
            big.items.push(FileItems { file: f.clone(), items, own });
        }
        // an area item (`ontology.yaml`'s list) goes with every group inside it
        let area_groups: Vec<String> = big.items.iter().flat_map(|fi| fi.items.iter()).filter(|i| i.kind != "area").flat_map(|i| i.area.clone()).collect::<HashSet<_>>().into_iter().collect();
        for fi in big.items.iter_mut() {
            for it in fi.items.iter_mut().filter(|i| i.kind == "area") {
                let mut g: Vec<String> = area_groups.iter().filter(|k| crate::ontology::in_area(k.trim_start_matches("area:"), &it.name)).cloned().collect();
                g.sort();
                it.area = g;
                it.kinds = vec!["kind:entity".into()];
            }
        }
        for (fi, f) in big.items.iter().enumerate() {
            for (ii, it) in f.items.iter().enumerate().filter(|(_, i)| !i.removed) {
                big.defined.entry((it.kind.to_string(), it.name.clone())).or_insert((fi, ii));
            }
        }
        // a thing with no area of its own that points at new things goes with them, not with whichever group is first
        let lift: Vec<(usize, usize, Vec<String>, Vec<String>)> = big
            .items
            .iter()
            .enumerate()
            .flat_map(|(fi, f)| f.items.iter().enumerate().map(move |(ii, it)| (fi, ii, it)))
            .filter(|(_, _, it)| !it.needs.is_empty() && (it.area.is_empty() || it.kinds.is_empty()))
            .map(|(fi, ii, it)| {
                let mut area: Vec<String> = Vec::new();
                let mut kinds: Vec<String> = Vec::new();
                for (k, n, _) in &it.needs {
                    if let Some((nf, ni)) = big.defined.get(&(k.to_string(), n.clone())) {
                        let other = &big.items[*nf].items[*ni];
                        area.extend(other.area.iter().cloned());
                        kinds.extend(other.kinds.iter().cloned());
                    }
                }
                area.sort();
                area.dedup();
                kinds.sort();
                kinds.dedup();
                (fi, ii, area, kinds)
            })
            .collect();
        for (fi, ii, area, kinds) in lift {
            let it = &mut big.items[fi].items[ii];
            if it.area.is_empty() {
                it.area = area;
            }
            if it.kinds.is_empty() {
                it.kinds = kinds;
            }
        }
        big.files = files.clone();
    }
    big.changes = changes;
    big.areas = big.group_list(true);
    big.kinds = big.group_list(false);
    big.picture = super::picture::build(m, a, &big.changes, &big.areas);
    big
}

/// Whether "Accept this section only" can take one area of a proposal the review shows whole (not
/// summary first): what `accept_group` takes, from a fresh review of a proposal that is no person's
/// draft and no run (a run's Accept checks what the person saw another way).
pub fn by_group(b: &Big, p: &Proposal) -> bool {
    !b.items.is_empty() && !b.replayed && b.stale.is_none() && p.kind != crate::asks::DRAFT && p.run.is_none() && p.check.is_none()
}

/// "Look at these first": blocking guardrails with no rationale, entities with no key, names
/// close to existing ones (W122), among what the proposal adds.
fn look_first(m: &Ontology, a: &Ontology, before: &Report, after: &Report, changes: &[Json]) -> Vec<Json> {
    let added = |k: &str| -> Vec<String> { changes.iter().filter(|c| c["kind"] == k && c["op"] != "remove").filter_map(|c| c["name"].as_str().map(str::to_string)).collect() };
    let mut out = Vec::new();
    let blocking: Vec<String> = added("rule").into_iter().filter(|id| a.constraints.get(id).map(|c| c.severity.to_string() == "block" && c.rationale.trim().is_empty()).unwrap_or(false)).collect();
    if !blocking.is_empty() {
        out.push(json!({ "code": "W102", "count": blocking.len(), "text": format!("{} with no rationale", plural_words(blocking.len(), "blocking guardrail", "blocking guardrails")), "names": blocking.iter().take(12).collect::<Vec<_>>() }));
    }
    let keyless: Vec<String> = changes.iter().filter(|c| c["kind"] == "entity" && c["op"] == "add").filter_map(|c| c["name"].as_str()).filter(|n| a.type_(n).map(|t| t.key_property().is_none()).unwrap_or(false)).map(str::to_string).collect();
    if !keyless.is_empty() {
        out.push(json!({ "code": "W103", "count": keyless.len(), "text": format!("{} with no key", plural_words(keyless.len(), "entity", "entities")), "names": keyless.iter().take(12).collect::<Vec<_>>() }));
    }
    let new_names: HashSet<String> = changes.iter().filter(|c| c["op"] == "add").filter_map(|c| c["name"].as_str().map(str::to_string)).collect();
    let close: Vec<String> = after
        .diags
        .iter()
        .filter(|d| d.code == "W122" && !before.diags.iter().any(|b| b.code == d.code && b.message == d.message))
        .filter_map(|d| {
            let names: Vec<&str> = d.message.split('`').skip(1).step_by(2).collect();
            let fresh = names.iter().find(|n| new_names.contains(**n)).copied();
            let old = names.iter().find(|n| !new_names.contains(**n) && (m.type_(n).is_some() || m.metrics.contains_key(**n) || m.actions.contains_key(**n) || m.constraints.contains_key(**n))).copied();
            match (fresh, old) {
                (Some(f), Some(o)) => Some(format!("{} (close to {})", f, o)),
                (Some(f), None) => Some(f.to_string()),
                _ => None,
            }
        })
        .collect();
    if !close.is_empty() {
        out.push(json!({ "code": "W122", "count": close.len(), "text": format!("{} close to existing ones", plural_words(close.len(), "name", "names")), "names": close.iter().take(12).collect::<Vec<_>>() }));
    }
    out
}

fn plural_words(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// 1953 → "1,953".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The kinds of thing, in the summary's order, with their words.
const KINDS: [(&str, &str, &str); 10] = [
    ("entity", "entity", "entities"),
    ("link", "link", "links"),
    ("rule", "guardrail", "guardrails"),
    ("action", "action", "actions"),
    ("metric", "metric", "metrics"),
    ("function", "function", "functions"),
    ("word", "word", "words"),
    ("source", "source", "sources"),
    ("area", "area", "areas"),
    ("field_set", "field set", "field sets"),
];

/// The kind groups' names.
fn kind_group_name(key: &str) -> &'static str {
    match key {
        "kind:entity" => "Entities and their links",
        "kind:rule" => "Guardrails",
        "kind:action" => "Actions",
        "kind:metric" => "Metrics and functions",
        "kind:word" => "Words",
        "kind:source" => "Sources",
        _ => "Other things",
    }
}

/// What one group needs from the others: the words, and every group it pulls in.
#[derive(Debug, Clone, Default)]
pub struct Needs {
    /// (group, its name, why in words)
    pub direct: Vec<(String, String, String)>,
    /// The groups asked for and every one they need, through each other.
    pub closure: Vec<String>,
}

/// A group, accepted: what to write and what stays.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The files to merge into main, with their texts.
    pub files: Vec<(String, String)>,
    /// Files the merge takes whole: they leave the proposal.
    pub done: Vec<String>,
    /// Files it takes part of: they stay, with the rest of their items.
    pub partial: Vec<String>,
    /// Entities and changes it takes.
    pub entities: usize,
    pub things: usize,
    /// "Stands (88 entities and what belongs to them)".
    pub words: String,
}

impl Big {
    fn takes(&self, it: &Item, sel: &HashSet<String>) -> bool {
        let by_area = sel.iter().any(|g| g.starts_with("area:"));
        let by_kind = sel.iter().any(|g| g.starts_with("kind:"));
        (by_area && it.area.iter().any(|g| sel.contains(g))) || (by_kind && it.kinds.iter().any(|g| sel.contains(g)))
    }

    fn group_name(&self, key: &str) -> String {
        match key.strip_prefix("area:") {
            Some(a) => a.to_string(),
            None => kind_group_name(key).to_string(),
        }
    }

    fn change_in(&self, c: &Json, sel: &HashSet<String>) -> bool {
        ["area", "kinds"].iter().any(|k| c[*k].as_array().into_iter().flatten().any(|g| g.as_str().is_some_and(|g| sel.contains(g))))
    }

    /// What these groups need from groups not among them, and the groups that closes over.
    pub fn needs(&self, groups: &[String]) -> Needs {
        let mut sel: HashSet<String> = groups.iter().cloned().collect();
        let by_area = sel.iter().any(|g| g.starts_with("area:"));
        let mut direct: Vec<(String, String, String)> = Vec::new();
        let mut first = true;
        // needed, and in no group: only Accept all takes it
        let mut alone: Vec<String> = Vec::new();
        loop {
            // needed group → how → count
            let mut wanted: BTreeMap<String, BTreeMap<&'static str, usize>> = BTreeMap::new();
            for f in &self.items {
                for it in f.items.iter().filter(|i| !i.removed && self.takes(i, &sel)) {
                    for (k, n, how) in &it.needs {
                        let Some((fi, ii)) = self.defined.get(&(k.to_string(), n.clone())) else { continue };
                        let other = &self.items[*fi].items[*ii];
                        if self.takes(other, &sel) {
                            continue;
                        }
                        let gs = if by_area { &other.area } else { &other.kinds };
                        if gs.is_empty() && !alone.contains(n) {
                            alone.push(n.clone());
                        }
                        for g in gs.iter().filter(|g| !sel.contains(*g)) {
                            *wanted.entry(g.clone()).or_default().entry(how).or_insert(0) += 1;
                        }
                    }
                }
            }
            if wanted.is_empty() {
                break;
            }
            if first {
                for (g, hows) in &wanted {
                    let name = self.group_name(g);
                    let why: Vec<String> = hows
                        .iter()
                        .map(|(how, n)| {
                            let s = |one: &str, many: &str| plural_words(*n, one, many);
                            match *how {
                                "link" => format!("{} {} at entities in {}", s("link", "links"), if *n == 1 { "points" } else { "point" }, name),
                                "extend" => format!("{} a kind of an entity in {}", if *n == 1 { "1 entity is".to_string() } else { format!("{} entities are", thousands(*n)) }, name),
                                "rule" => format!("{} to {}", s("guardrail applies", "guardrails apply"), name),
                                "action" => format!("{} in {}", s("action takes an entity", "actions take entities"), name),
                                "check" => format!("{} in {}", s("action checks a guardrail", "actions check guardrails"), name),
                                "word" => format!("{} in {}", s("word means an entity", "words mean entities"), name),
                                "include" => format!("{} from {}", s("entity includes a field set", "entities include field sets"), name),
                                "function" => format!("{} in {}", s("function uses an entity", "functions use entities"), name),
                                "compile" => format!("the space does not compile without it ({})", name),
                                _ => format!("{} from {}", s("thing reads a source", "things read sources"), name),
                            }
                        })
                        .collect();
                    direct.push((g.clone(), name, why.join(", ")));
                }
                first = false;
            }
            sel.extend(wanted.into_keys());
        }
        if !alone.is_empty() {
            return Needs { direct: alone.into_iter().map(|n| (String::new(), n, NO_GROUP.to_string())).collect(), closure: vec![] };
        }
        let mut closure: Vec<String> = groups.to_vec();
        let mut rest: Vec<String> = sel.into_iter().filter(|g| !groups.contains(g)).collect();
        rest.sort();
        closure.extend(rest);
        Needs { direct, closure }
    }

    /// When the save gate refused a group with errors that name things the proposal adds in
    /// other groups (a reference the groups above don't know of): those groups, to take together.
    pub fn needs_from_errors(&self, groups: &[String], messages: &[String]) -> Option<Needs> {
        let sel: HashSet<String> = groups.iter().cloned().collect();
        let by_area = sel.iter().any(|g| g.starts_with("area:"));
        let named: HashSet<&str> = messages.iter().flat_map(|m| m.split('`').skip(1).step_by(2)).collect();
        let mut wanted: BTreeMap<String, String> = BTreeMap::new();
        for f in &self.items {
            for it in f.items.iter().filter(|i| !i.removed && named.contains(i.name.as_str()) && !self.takes(i, &sel)) {
                if (if by_area { &it.area } else { &it.kinds }).is_empty() {
                    return Some(Needs { direct: vec![(String::new(), it.name.clone(), NO_GROUP.into())], closure: vec![] });
                }
                for g in (if by_area { &it.area } else { &it.kinds }).iter().filter(|g| !sel.contains(*g)) {
                    let why = messages.iter().find(|m| m.contains(&format!("`{}`", it.name))).cloned().unwrap_or_default();
                    wanted.entry(g.clone()).or_insert(why);
                }
            }
        }
        if wanted.is_empty() {
            return None;
        }
        let mut more: Vec<String> = groups.to_vec();
        more.extend(wanted.keys().cloned());
        let closure = self.needs(&more).closure;
        let direct = wanted.into_iter().map(|(g, why)| { let name = self.group_name(&g); (g, name, format!("the space does not compile without it: {}", why)) }).collect();
        Some(Needs { direct, closure })
    }

    /// Accept these groups: the files to merge (whole or with only their items laid in), or what
    /// they need from other groups first. `base` gives main's text of a file now.
    pub fn plan(&self, main: &Ontology, groups: &[String], base: &dyn Fn(&str) -> Option<String>) -> Result<Plan, Needs> {
        let needs = self.needs(groups);
        if !needs.direct.is_empty() {
            return Err(needs);
        }
        let sel: HashSet<String> = groups.iter().cloned().collect();
        let theirs: HashMap<&str, &str> = self.files.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
        let mut plan = Plan::default();
        for f in &self.items {
            let Some(text) = theirs.get(f.file.as_str()) else { continue };
            let taken: Vec<bool> = f.items.iter().map(|i| self.takes(i, &sel)).collect();
            if f.items.is_empty() && f.own {
                continue;
            }
            // with nothing but other lines or comments in it, a file goes along
            if !f.own && taken.iter().all(|t| *t) {
                plan.files.push((f.file.clone(), text.to_string()));
                plan.done.push(f.file.clone());
            } else if taken.iter().any(|t| *t) {
                let picked: HashSet<(&str, &str)> = f.items.iter().zip(&taken).filter(|(_, t)| **t).filter_map(|(i, _)| i.list.map(|l| (l, i.name.as_str()))).collect();
                let takes = |list: &str, name: &str| picked.contains(&(list, name));
                match merge_partial(base(&f.file).as_deref(), text, &takes) {
                    Ok(t) => {
                        plan.files.push((f.file.clone(), t));
                        plan.partial.push(f.file.clone());
                    }
                    Err(e) => {
                        return Err(Needs { direct: vec![(String::new(), f.file.clone(), format!("{} could not be split by group ({}); accept all of it instead", f.file, e))], closure: vec![] });
                    }
                }
            }
        }
        let landed = self.only_shown(main, &sel, &plan.files)?;
        plan.entities = landed.iter().filter(|c| c["kind"] == "entity" && c["op"] == "add").count();
        plan.things = landed.len();
        let names: Vec<String> = groups.iter().map(|g| self.group_name(g)).collect();
        let list = match names.len() {
            0 => String::new(),
            1 => names[0].clone(),
            n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
        };
        plan.words = if plan.entities > 0 && groups.iter().all(|g| g.starts_with("area:")) {
            format!("{} ({} and what belongs to them)", list, plural_words(plan.entities, "entity", "entities"))
        } else {
            format!("{} ({})", list, plural_words(plan.things, "change", "changes"))
        };
        Ok(plan)
    }

    /// What these files change on main, each of it on a card of these groups: or what isn't, as something to
    /// take with them. Whoever presses Accept beside a group read its cards and no others, so this asks the
    /// compiled space, not how the files were cut.
    fn only_shown(&self, main: &Ontology, sel: &HashSet<String>, files: &[(String, String)]) -> Result<Vec<Json>, Needs> {
        let refuse = |direct: Vec<(String, String, String)>, closure: Vec<String>| Err(Needs { direct, closure });
        let Some(after) = overlay(&main.root, &files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect::<Vec<_>>()).map(|(a, _)| a) else {
            return refuse(vec![(String::new(), "it".into(), "its files do not load by themselves; accept all of it instead".into())], vec![]);
        };
        let landed = compare_whole(main, &after);
        let (shown, others): (Vec<&Json>, Vec<&Json>) = self.changes.iter().partition(|c| self.change_in(c, sel));
        let shown: HashSet<String> = shown.iter().flat_map(|c| said(c)).collect();
        let mut direct: Vec<(String, String, String)> = Vec::new();
        let by_area = sel.iter().any(|g| g.starts_with("area:"));
        for c in landed.iter().filter(|c| !said(c).iter().all(|l| shown.contains(l))) {
            let name = c["label"].as_str().unwrap_or("").to_string();
            let theirs = others.iter().find(|o| o["kind"] == c["kind"] && o["name"] == c["name"]).and_then(|o| o[if by_area { "area" } else { "kinds" }].as_array()?.first()?.as_str().map(str::to_string));
            match theirs {
                Some(g) => direct.push((g.clone(), self.group_name(&g), format!("{} changes with it, and its card is there", name))),
                None => direct.push((String::new(), name, NO_GROUP.to_string())),
            }
        }
        if direct.is_empty() {
            return Ok(landed);
        }
        direct.dedup();
        if direct.iter().any(|(g, _, _)| g.is_empty()) {
            direct.retain(|(g, _, _)| g.is_empty());
            return refuse(direct, vec![]);
        }
        let more: Vec<String> = sel.iter().cloned().chain(direct.iter().map(|d| d.0.clone())).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let closure = self.needs(&more).closure;
        refuse(direct, closure)
    }

    fn group_list(&self, by_area: bool) -> Vec<Group> {
        let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for c in &self.changes {
            let gs = c[if by_area { "area" } else { "kinds" }].as_array().cloned().unwrap_or_default();
            for g in gs.iter().filter_map(|g| g.as_str()) {
                let e = counts.entry(g.to_string()).or_default();
                e.1 += 1;
                if c["kind"] == "entity" && c["op"] == "add" {
                    e.0 += 1;
                }
            }
        }
        let mut out: Vec<Group> = counts
            .into_iter()
            .map(|(key, (entities, things))| {
                let n = if self.items.is_empty() { Needs::default() } else { self.needs(std::slice::from_ref(&key)) };
                Group {
                    name: self.group_name(&key),
                    entities,
                    things,
                    needs: n.direct.iter().map(|(g, name, why)| json!({ "key": g, "name": name, "why": why })).collect(),
                    take: n.closure.clone(),
                    key,
                }
            })
            .collect();
        if by_area {
            out.sort_by(|a, b| b.entities.cmp(&a.entities).then(b.things.cmp(&a.things)).then(a.name.cmp(&b.name)));
        } else {
            let order = ["kind:entity", "kind:rule", "kind:action", "kind:metric", "kind:word", "kind:source"];
            out.sort_by_key(|g| order.iter().position(|k| *k == g.key).unwrap_or(order.len()));
        }
        out
    }

    /// Every group's key, both cuts.
    pub fn knows_group(&self, key: &str) -> bool {
        self.areas.iter().chain(self.kinds.iter()).any(|g| g.key == key)
    }
}

/// Why something a group needs can't come with it.
const NO_GROUP: &str = "it belongs to no group, so it comes with Accept all";

/// What a card says, line by line, without what depends on the rest of the proposal (how many places use
/// it, what depends on it) or on where the card is shown.
fn said(c: &Json) -> Vec<String> {
    let id = format!("{} {} {}", c["kind"], c["op"], c["name"]);
    let mut out = vec![];
    for (k, v) in c.as_object().into_iter().flatten() {
        match k.as_str() {
            "updated" | "uses" | "depends" | "of" | "area" | "kinds" | "summary" | "preview" | "structural" => {}
            // of something new it is its description; of anything else it sums the lines up
            "sentence" if c["op"] != "add" => {}
            "diffs" | "said" | "fields" => {
                for d in v.as_array().into_iter().flatten() {
                    let mut d = d.clone();
                    if let Some(o) = d.as_object_mut() {
                        o.shift_remove("uses");
                    }
                    out.push(format!("{} {} {}", id, k, d));
                }
            }
            _ => out.push(format!("{} {}={}", id, k, v)),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The answers
// ---------------------------------------------------------------------------

/// Who made it, as the page says it: "Claude Code", "an agent", or the person whose name a CLI
/// import carries ("Priya", from `lorefile import … --by Priya`): a person's import is theirs.
pub fn from_words(via: &str) -> String {
    if is_agent(via) {
        let a = agent_label(via);
        if a == "An agent" { "an agent".into() } else { a }
    } else {
        crate::trust::who_said(via)
    }
}

/// Made by an agent (MCP, the page's tool runner), not by a person's own import.
pub fn is_agent(via: &str) -> bool {
    let v = via.trim().to_ascii_lowercase();
    v.is_empty() || v.starts_with("agent")
}

/// The name a bundle goes by: `Import "airside draft 2"`, `Bundle of 450 files`.
pub fn title(p: &Proposal) -> String {
    let what = match p.kind.as_str() {
        crate::bundle::IMPORT => "Import",
        crate::bundle::BUNDLE => "Bundle",
        _ => "",
    };
    if what.is_empty() {
        return String::new();
    }
    let reason = p.reason.lines().next().unwrap_or("").trim();
    let n = if p.files.is_empty() { 1 } else { p.files.len() };
    if !reason.is_empty() && reason.chars().count() <= 80 {
        format!("{} \u{201c}{}\u{201d}", what, reason.trim_end_matches('.'))
    } else {
        format!("{} of {}", what, plural(n, "file"))
    }
}

/// `+312 entities · +1,040 links · −1 guardrail`, and the counts by kind and change.
fn count_json(changes: &[Json]) -> (Json, String) {
    let mut by: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    for c in changes {
        let op = match c["op"].as_str().unwrap_or("") {
            "add" => "adds",
            "remove" => "removes",
            _ => "changes",
        };
        *by.entry(op).or_default().entry(KINDS.iter().find(|(k, _, _)| c["kind"] == *k).map(|(k, _, _)| *k).unwrap_or("other")).or_insert(0) += 1;
    }
    let mut line: Vec<String> = Vec::new();
    for (op, sign) in [("adds", "+"), ("changes", "~"), ("removes", "\u{2212}")] {
        for (k, one, many) in KINDS {
            if let Some(n) = by.get(op).and_then(|m| m.get(k)) {
                line.push(format!("{}{}", sign, plural_words(*n, one, many)));
            }
        }
    }
    // what is no thing of a kind: the space's own keys, the policy, the people, what AI apps read now
    for (k, words) in [("space", "~the space itself"), ("policy", "~the space's policy"), ("people", "~the list of people")] {
        if changes.iter().any(|c| c["kind"] == k) {
            line.push(words.to_string());
        }
    }
    match changes.iter().filter(|c| c["kind"] == "private").count() {
        0 => {}
        n => line.push(format!("{} no longer private", thousands(n))),
    }
    (json!(by), line.join(" \u{b7} "))
}

/// The summary a large review opens on (`GET /api/proposals/<id>/review`).
pub fn summary(b: &Big, p: &Proposal, ctx: &Ctx) -> Json {
    let (counts, line) = count_json(&b.changes);
    let mut notes: Vec<Json> = Vec::new();
    if let Some(why) = &b.stale {
        notes.push(json!({ "kind": "stale", "text": why, "copy": format!("The Lorefile files changed since your proposal {}; propose it again from the current files.", p.id) }));
    }
    if b.replayed {
        notes.push(json!({ "kind": "replayed", "text": "The space changed since this was proposed; here it is applied to today's files." }));
    }
    for text in &b.settles {
        notes.push(json!({ "kind": "settles", "text": text }));
    }
    let editable = ctx.editable && p.status == "pending";
    let mut why_not: Option<String> = if !ctx.editable { Some(READ_ONLY.into()) } else { None };
    if b.stale.is_some() {
        why_not = why_not.or(Some("This can't be accepted as it is.".into()));
    }
    if !b.errors.is_empty() {
        why_not = why_not.or(Some("This can't be accepted as it is: it leaves errors in the space.".into()));
    }
    if !p.ok && p.status == "pending" {
        why_not = why_not.or(Some("This was stored with errors, so it can't be accepted. Set it aside and ask the agent again.".into()));
    }
    if let Some(denied) = b.policy.as_ref().filter(|j| !j.denied.is_empty()) {
        why_not = why_not.or(Some(denied.denied.join(" ")));
    }
    if let Some(w) = &b.policy_note {
        notes.push(json!({ "kind": "policy", "text": w }));
    }
    let can_accept = editable && why_not.is_none() && !b.files.is_empty();
    let group_json = |g: &Group| json!({ "key": g.key, "name": g.name, "entities": g.entities, "things": g.things, "needs": g.needs, "take": g.take });
    let who = from_words(&p.via);
    let mut j = json!({
        "id": p.id, "status": p.status, "space": ctx.space, "large": true,
        "kind": p.kind,
        "title": title(p),
        "headline": b.headline,
        "summary": p.summary,
        "context": { "agent": who, "by_person": !is_agent(&p.via), "how": if is_agent(&p.via) { how_words(&p.via) } else if p.via.contains("via CLI") { "from the command line".to_string() } else { "by a person".to_string() }, "via": p.via, "at": p.created_at, "says": p.reason, "files": if p.files.is_empty() { usize::from(!p.file.is_empty()) } else { p.files.len() } },
        "decided": { "accepted_by": p.accepted_by.as_deref().map(Proposal::who), "decided_by": p.decided_by.as_deref().map(Proposal::who), "why": p.why, "at": p.resolved_at, "state": p.state_words() },
        "total": b.changes.len(),
        "counts": counts,
        "line": line,
        "errors": b.errors.iter().take(20).collect::<Vec<_>>(),
        "errors_count": b.errors.len(),
        "warnings": b.warnings,
        "warnings_by_code": warnings_by_code(&b.questions),
        "other_warnings": b.other_warnings.left,
        "fixes_warnings": b.other_warnings.fixes,
        "warnings_line": b.other_warnings.line(),
        "first": b.first,
        "lets_through": b.lets_through,
        "areas": b.areas.iter().map(group_json).collect::<Vec<_>>(),
        "kinds": b.kinds.iter().map(group_json).collect::<Vec<_>>(),
        "notes": notes,
        "accepted_groups": p.accepted_groups,
        "picture": b.picture,
        "can": { "accept": can_accept, "groups": can_accept && by_group(b, p), "dismiss": editable, "reopen": ctx.editable && p.status == "set_aside", "why_not": why_not },
        "cards_per_page": CARDS,
    });
    if let Some(judged) = &b.policy {
        j["policy"] = crate::policy::card(judged, &p.approvals);
    }
    if p.status == "pending" && !b.files.is_empty() {
        j["fingerprint"] = json!(b.fingerprint);
    }
    // "adds 2 references" with each link and its place (0.4.17), as a small review says it
    if !b.references.is_empty() {
        j["references"] = crate::references::added_json(&b.references);
    }
    j
}

/// The new warnings, grouped by code: "W101 × 412", with the first few in words.
fn warnings_by_code(qs: &[Json]) -> Json {
    let mut by: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    for q in qs {
        let code = q["code"].as_str().unwrap_or("").to_string();
        if !code.starts_with('W') {
            continue;
        }
        let e = by.entry(code).or_default();
        e.0 += 1;
        if e.1.len() < 5 {
            e.1.push(q["text"].as_str().or_else(|| q["ask"].as_str()).unwrap_or("").to_string());
        }
    }
    let mut rows: Vec<Json> = by.into_iter().map(|(code, (n, first))| json!({ "code": code, "count": n, "first": first })).collect();
    rows.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()));
    json!(rows)
}

/// One page of cards, grouped by entity: `group` narrows to an area or a kind of thing; a page
/// holds whole entities, about `limit` cards (`GET /api/proposals/<id>/changes`).
pub fn page(b: &Big, group: Option<&str>, offset: usize, limit: usize) -> Json {
    let sel: HashSet<String> = group.filter(|g| !g.is_empty() && *g != "all").map(|g| [g.to_string()].into_iter().collect()).unwrap_or_default();
    let shown: Vec<&Json> = b.changes.iter().filter(|c| sel.is_empty() || c[if sel.iter().any(|g| g.starts_with("area:")) { "area" } else { "kinds" }].as_array().map(|a| a.iter().any(|g| g.as_str().map(|g| sel.contains(g)).unwrap_or(false))).unwrap_or(false)).collect();
    // entities in the order they come, each with its cards; what belongs to no entity last
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Vec<&Json>> = HashMap::new();
    for c in &shown {
        let of = c["of"].as_str().unwrap_or("").to_string();
        if !by.contains_key(&of) {
            order.push(of.clone());
        }
        by.entry(of).or_default().push(c);
    }
    if let Some(i) = order.iter().position(|o| o.is_empty()) {
        let e = order.remove(i);
        order.push(e);
    }
    let rank = |c: &Json| KINDS.iter().position(|(k, _, _)| c["kind"] == *k).unwrap_or(KINDS.len());
    let limit = limit.clamp(1, 500);
    let mut groups: Vec<Json> = Vec::new();
    let mut cards_before = 0usize;
    for o in order.iter().take(offset) {
        cards_before += by.get(o).map(|v| v.len()).unwrap_or(0);
    }
    let mut cards = 0usize;
    let mut next: Option<usize> = None;
    for (i, o) in order.iter().enumerate().skip(offset) {
        if cards >= limit {
            next = Some(i);
            break;
        }
        let mut list = by.get(o).cloned().unwrap_or_default();
        list.sort_by_key(|c| rank(c));
        cards += list.len();
        let area = list.first().and_then(|c| c["area"].as_array()).and_then(|a| a.first()).and_then(|a| a.as_str()).map(|a| a.trim_start_matches("area:").to_string());
        groups.push(json!({ "of": o, "label": if o.is_empty() { "Across the space".to_string() } else { super::words::label(o) }, "area": area, "changes": list }));
    }
    json!({
        "group": group.unwrap_or("all"),
        "offset": offset,
        "next": next,
        "prev": if offset == 0 { Json::Null } else { json!(previous_offset(&order, &by, offset, limit)) },
        "entities_total": order.iter().filter(|o| !o.is_empty()).count(),
        "groups_total": order.len(),
        "cards_total": shown.len(),
        "cards_from": cards_before + usize::from(cards > 0),
        "cards_to": cards_before + cards,
        "groups": groups,
    })
}

/// One entity's cards, for the notes a card of the picture opens (`GET
/// /api/proposals/<id>/changes?of=Brand`): its own change first, then what is about it, then the
/// connections that reach it from elsewhere.
pub fn page_of(b: &Big, of: &str) -> Json {
    let rank = |c: &Json| (usize::from(c["kind"] != "entity") + usize::from(c["kind"] == "link" && c["of"].as_str() != Some(of)), KINDS.iter().position(|(k, _, _)| c["kind"] == *k).unwrap_or(KINDS.len()));
    let mut list: Vec<&Json> = b.changes.iter().filter(|c| c["of"].as_str() == Some(of) || (c["kind"] == "link" && c["to"].as_str() == Some(of))).collect();
    list.sort_by_key(|c| rank(c));
    json!({ "of": of, "label": super::words::label(of), "changes": list })
}

/// Where the page before this one starts, filled the same way forwards.
fn previous_offset(order: &[String], by: &HashMap<String, Vec<&Json>>, offset: usize, limit: usize) -> usize {
    let mut starts = vec![0usize];
    let mut cards = 0usize;
    for (i, o) in order.iter().enumerate().take(offset) {
        if cards >= limit {
            starts.push(i);
            cards = 0;
        }
        cards += by.get(o).map(|v| v.len()).unwrap_or(0);
    }
    starts.into_iter().filter(|s| *s < offset).max().unwrap_or(0)
}

/// The file list of a proposal, `FILES` at a time, and one file's texts on demand
/// (`GET /api/proposals/<id>/files`): the texts are never sent all at once.
pub fn files_page(root: &std::path::Path, p: &Proposal, offset: usize, file: Option<&str>) -> Json {
    let parts = p.parts();
    if let Some(f) = file {
        return match parts.iter().find(|(pf, _, _)| pf == f) {
            Some((pf, after, then)) => {
                let before = if p.status == "pending" { crate::store::read(root, pf).unwrap_or_default() } else { then.clone() };
                json!({ "id": p.id, "file": pf, "before": before, "after": after, "comments_lost": super::comments_lost(&before, after) })
            }
            None => json!({ "error": format!("{} is not one of {}'s files", f, p.id) }),
        };
    }
    let summaries: HashMap<&str, &str> = p.files.iter().map(|f| (f.file.as_str(), f.summary.as_str())).collect();
    let rows: Vec<Json> = parts
        .iter()
        .skip(offset)
        .take(FILES)
        .map(|(f, _, before)| json!({ "file": f, "new": before.is_empty(), "summary": summaries.get(f.as_str()).copied().unwrap_or("") }))
        .collect();
    let next = if offset + FILES < parts.len() { json!(offset + FILES) } else { Json::Null };
    json!({ "id": p.id, "total": parts.len(), "offset": offset, "next": next, "files": rows })
}

/// A large proposal in `/api/proposals`: everything but its texts (`files_page` has them).
pub fn slim(p: &Proposal) -> Json {
    let mut j = serde_json::to_value(p).unwrap_or(Json::Null);
    if let Some(o) = j.as_object_mut() {
        let n = if p.files.is_empty() { usize::from(!p.file.is_empty()) } else { p.files.len() };
        o.insert("content".into(), json!(""));
        o.insert("before".into(), json!(""));
        o.insert("files".into(), json!(p.files.iter().map(|f| json!({ "file": f.file, "summary": f.summary })).collect::<Vec<_>>()));
        o.remove("snapshot");
        o.insert("files_count".into(), json!(n));
        o.insert("slim".into(), json!(true));
    }
    j
}

/// Whether a large proposal may let more through, for its mark in the list: from its record, else (a draft,
/// a bundle an older Lorefile took in) worked out once for each state of it.
pub fn loosens(ont: &Ontology, report: &Report, version: &str, p: &Proposal) -> bool {
    static KEPT: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    if let Some(l) = p.loosens {
        return l;
    }
    let kept = || KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let key = format!("{}|{}|{}", ont.root.display(), p.id, proposal_version(p));
    if let Some(l) = kept().get(&key) {
        return *l;
    }
    let l = !get(ont, report, version, p).lets_through.is_empty();
    let mut k = kept();
    if k.len() > 1_000 {
        k.clear();
    }
    k.insert(key, l);
    l
}

/// The short card on Agents for a large proposal, without compiling it: who, what, how big.
pub fn card(p: &Proposal, loosens: bool) -> Json {
    let who = from_words(&p.via);
    let n = if p.files.is_empty() { usize::from(!p.file.is_empty()) } else { p.files.len() };
    let t = title(p);
    // the headline its review gives it, kept when it was sent (0.4.16): Needs you, Agents, the review and History say
    // the same; one sent before has the sender and its size
    let head = p.headline.clone().filter(|h| !h.trim().is_empty()).unwrap_or_else(|| format!("{} suggests a change to {}", capital(&who), plural(n, "file")));
    let mut line = p.summary.trim().to_string();
    if let Some(c) = line.get(..1) {
        line = format!("{}{}", c.to_uppercase(), &line[1..]);
    }
    let mut chips = vec![if p.kind == crate::bundle::IMPORT { "import" } else { "bundle" }];
    if !p.accepted_groups.is_empty() {
        chips.push("partly accepted");
    }
    if loosens {
        chips.push(super::THROUGH);
    }
    // it takes something away: said on the card, as a single suggestion's card says it (0.4.16)
    if p.tally.as_ref().and_then(|t| t["removes"].as_u64()).unwrap_or(0) > 0 {
        chips.push("removes");
    }
    // its counts as the review counts them, kept when it was sent (0.4.14), and a title without the
    // sender, which Needs you says on its own line
    let mut j = json!({ "headline": head, "title": if t.is_empty() { capital(&plural(n, "file")) } else { t }, "line": line, "questions": 0, "chips": chips, "agent": who, "sender": super::sender(&p.via), "large": true });
    if let Some(tally) = &p.tally {
        j["tally"] = tally.clone();
    }
    j
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_file_takes_only_the_groups_items() {
        let base = "terms:\n  - term: client\n    means: Customer\n";
        let theirs = "terms:\n  - term: client\n    means: Customer\n  - term: bay\n    means: Stand\n  - term: strip\n    means: Runway\n";
        let takes = |list: &str, name: &str| list == "terms" && name == "bay";
        let t = merge_partial(Some(base), theirs, &takes).unwrap();
        assert!(t.contains("client") && t.contains("bay") && !t.contains("strip"), "{}", t);
        // an area list: main's areas stay, only the group's new one is laid in
        let base = "name: x\nformat: 5\nareas:\n  - name: Customers\n";
        let theirs = "name: x\nformat: 5\nareas:\n  - name: Customers\n  - name: Stands\n  - name: Runways\n";
        let takes = |list: &str, name: &str| list == "areas" && name == "Stands";
        let t = merge_partial(Some(base), theirs, &takes).unwrap();
        assert!(t.contains("Customers") && t.contains("Stands") && !t.contains("Runways") && t.contains("format: 5"), "{}", t);
        // what the proposal takes away goes only with its group
        let base = "terms:\n  - term: old\n    means: Stand\n  - term: keep\n    means: Runway\n";
        let theirs = "terms:\n  - term: new\n    means: Stand\n";
        let takes = |_: &str, name: &str| name == "old" || name == "new";
        let t = merge_partial(Some(base), theirs, &takes).unwrap();
        assert!(t.contains("new") && t.contains("keep") && !t.contains("term: old"), "{}", t);
    }

    /// Re-check of 0.4.4 lane D, 2: a bundle is carded as a single file is. One that takes a policy
    /// entry out is headlined as a policy change and says so in a note; one the policy denies can't
    /// be accepted and tells the agent so; one that needs two approvers shows it.
    #[test]
    fn a_bundle_says_what_it_does_to_the_policy_and_what_the_policy_asks_of_it() {
        let dir = std::env::temp_dir().join(format!("lorefile-big-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        let head = "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { origin: web }\n    deny: true\n";
        std::fs::write(dir.join("ontology.yaml"), format!("{}  - when: {{ entity: Supplier, fields: [bank_account] }}\n    approvers: 2\n", head)).unwrap();
        let supplier = "entity: Supplier\ndescription: Someone Acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: The id. }\n  bank_account: { type: string, description: Where Acme pays them. }\n";
        std::fs::write(dir.join("types/supplier.yaml"), supplier).unwrap();
        let (ont, report) = super::super::overlay(&dir, &[]).unwrap();
        let ctx = Ctx { editable: true, history_on: false, space: "acme", all: &[] };
        let bundle = |files: &[(&str, &str)]| {
            let files: Vec<(String, String)> = files.iter().map(|(f, t)| (f.to_string(), t.to_string())).collect();
            crate::bundle::queue(&ont, &report, &dir, &files, "", "agent via MCP", "", crate::bundle::BUNDLE, false).unwrap()
        };
        // takes the approvers entry out, with one new word
        let q = bundle(&[("ontology.yaml", head), ("glossary.yaml", "terms:\n  - term: cart\n    means: Supplier\n")]);
        let s = summary(&compute(&ont, &report, &q.proposal), &q.proposal, &ctx);
        assert_eq!(s["headline"], "An agent wants to remove an entry from the space's policy, with 1 other change", "{}", s);
        assert!(s["notes"].to_string().contains("This changes the space's policy: which changes need more than one person, or may not land by Accept."), "{}", s["notes"]);
        // a fact from a web page: denied, can't be accepted, and the agent is told so
        let q = bundle(&[("glossary.yaml", "terms:\n  - term: cart\n    means: Supplier\n    decided:\n      - { by: Sam, at: 2026-12-07, source: { kind: url, link: \"https://supplier.example/words\" }, statement: A cart is a supplier. }\n")]);
        let s = summary(&compute(&ont, &report, &q.proposal), &q.proposal, &ctx);
        assert_eq!(s["can"]["accept"], false, "{}", s);
        assert!(s["can"]["why_not"].as_str().unwrap_or("").contains("Policy 1: a change from a web origin may not land in this space by Accept"), "{}", s["can"]);
        assert!(s["policy"]["words"].as_str().unwrap_or("").contains("Policy 1"), "{}", s["policy"]);
        let note = crate::bundle::answer(&q, None, Default::default())["note"].as_str().unwrap_or("").to_string();
        assert!(note.contains("Policy 1: a change from a web origin may not land in this space by Accept") && note.contains("Accept can't land it while the space's policy denies it; a person can make it their own decision by editing it on the page"), "{}", note);
        assert!(!note.contains("A person accepts it"), "{}", note);
        // a guarded field: two approvers, shown on the card and in the answer
        let q = bundle(&[("types/supplier.yaml", &supplier.replace("Where Acme pays them.", "Where Acme pays them per their bank page."))]);
        let s = summary(&compute(&ont, &report, &q.proposal), &q.proposal, &ctx);
        assert_eq!((s["can"]["accept"].clone(), s["policy"]["need"].clone()), (serde_json::json!(true), serde_json::json!(2)), "{}", s);
        assert!(crate::bundle::answer(&q, None, Default::default())["note"].as_str().unwrap_or("").ends_with("Policy 2: a change to Supplier.bank_account needs 2 approvers"), "{}", crate::bundle::answer(&q, None, Default::default()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbers_read_with_thousands() {
        assert_eq!(thousands(1953), "1,953");
        assert_eq!(thousands(312), "312");
        assert_eq!(thousands(1_000_000), "1,000,000");
    }
}
