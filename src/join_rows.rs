//! Whether the rows of one space's entity may go into the entity of the same name in another space (0.4.38). A move
//! that finds the entity at its new home adds the rows to that one and keeps nothing else of the old one, so it goes
//! only when nothing of the old one is lost or changes its meaning on the way: the same key, the same fields with the
//! same type, unit and values, and no question, decision, link, guardrail or metric of its own that the other lacks.
//! Otherwise each thing to settle first is said (`differ`), in one sentence whoever asks (`refusal`): the page, an AI,
//! the preview. Only descriptions and the area may differ; the new home's are kept, and that is said too (`kept`).
//!
//! A field of the other space that a caller may not see sounds the same as one that isn't there, and nothing about it
//! is said. What is private here, to a caller who may not see it, is never named.

#![cfg_attr(not(feature = "serve"), allow(dead_code))]

use crate::ontology::{yaml_words, Ontology, Relationship};
use crate::private::{decision_name, Kind, PrivateSet};
use crate::schema::{Decision, Property, TypeDef};
use crate::validate::{and_words, live};
use indexmap::IndexMap;
use serde_json::Value as Json;
use serde_yaml::Value as Yaml;

/// How many things to settle one refusal names; the rest are counted.
const NAMED: usize = 4;
/// How many names one list in a sentence holds, and how much of a question or a decision is quoted.
const LISTED: usize = 6;
const QUOTED: usize = 90;

/// One thing to settle before the rows can go: the field it is about (empty for the entity itself), and why in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Differ {
    pub field: String,
    pub why: String,
}

/// Whether the rows of `here`'s entity can go into the one of the same name `there`: nothing of them is lost, changes
/// its meaning or is shown to more people, and no row there is written over. Otherwise why not. `sees_private`: whether
/// the caller may read private definitions, in either space.
pub fn rows_may_join(here: &Ontology, there: &Ontology, name: &str, sees_private: bool) -> Result<(), String> {
    if let Some(why) = stops(here, there, name, sees_private) {
        return Err(why);
    }
    match differ(here, there, name, sees_private, &[]) {
        list if list.is_empty() => Ok(()),
        list => Err(words(&list)),
    }
}

/// What no settling helps with: there is nothing to join, or that one takes no rows.
pub fn stops(here: &Ontology, there: &Ontology, name: &str, sees_private: bool) -> Option<String> {
    let (Some(a), Some(b)) = (entity(here, name), entity(there, name)) else { return Some("one of them isn't there".into()) };
    if there.layer_of(&b.file).is_some() || !live(b) || crate::private::under_private(&b.file) || (!sees_private && PrivateSet::of(there).is_private(Kind::Entity, &b.name)) {
        return Some("it isn't that space's own to add to".into());
    }
    if a.instances.is_empty() {
        return Some("it has no rows here".into());
    }
    let elsewhere = |t: &TypeDef| t.source.is_some() || t.sample.is_some() || t.rows_of.is_some() || t.rows.is_some() || !t.copies.is_empty();
    [a, b].into_iter().any(elsewhere).then(|| "one of them reads its rows from a table".into())
}

/// The fields the entity has here and the other hasn't, or has where this caller can't see it (the two are told the
/// same way). A field private here is left out for a caller who may not see it.
pub fn missing_there(here: &Ontology, there: &Ontology, name: &str, sees_private: bool) -> Vec<String> {
    let (Some(a), Some(b)) = (entity(here, name), entity(there, name)) else { return Vec::new() };
    let (mine, theirs) = (Seen::of(here, sees_private), Seen::of(there, sees_private));
    let filled: Vec<&String> = a.instances.iter().flat_map(|r| r.keys()).filter(|k| k.as_str() != "decided" && !a.properties.contains_key(k.as_str())).collect();
    let mut out: Vec<String> = Vec::new();
    for f in a.properties.keys().chain(filled) {
        if mine.field(a, f) && !(b.properties.contains_key(f) && theirs.field(b, f)) && !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

/// Everything to settle before the rows may go, the gravest first. `going`: what the same change moves on its own
/// (kind, name), a metric with its entity: it isn't lost.
pub fn differ(here: &Ontology, there: &Ontology, name: &str, sees_private: bool, going: &[(String, String)]) -> Vec<Differ> {
    let (Some(a), Some(b)) = (entity(here, name), entity(there, name)) else { return Vec::new() };
    let (mine, theirs) = (Seen::of(here, sees_private), Seen::of(there, sees_private));
    let mut out = List { all: Vec::new(), private: false };

    // 1. the same row told apart the same way, and none there already
    let missing = missing_there(here, there, name, sees_private);
    let (ka, kb) = (a.key_properties(), b.key_properties());
    let sorted = |k: &[String]| k.iter().cloned().collect::<std::collections::BTreeSet<String>>();
    if ka.is_empty() || sorted(&ka) != sorted(&kb) {
        if ka.iter().any(|k| !mine.field(a, k)) {
            out.private = true;
        } else if !ka.iter().any(|k| missing.contains(k)) {
            // the key there is named only to who may see it
            let told = |k: &[String]| if k.is_empty() { "nothing".to_string() } else { ticks(k) };
            out.add("", if kb.iter().all(|k| theirs.field(b, k)) { format!("its rows are told apart by {} here and by {} there", told(&ka), told(&kb)) } else { format!("its rows are told apart by {} here and not there", told(&ka)) });
        }
    } else {
        let have: std::collections::HashSet<Vec<String>> = b.instances.iter().map(|r| row_key(&ka, r)).collect();
        let both: Vec<String> = a.instances.iter().filter(|r| have.contains(&row_key(&ka, r))).map(|r| row_name(&ka, r)).collect();
        if !both.is_empty() {
            let one = both.len() == 1;
            out.add("", if hidden_key(a) || hidden_key(b) { format!("{} row{} {} the same key as one there", both.len(), if one { "" } else { "s" }, if one { "has" } else { "have" }) } else { format!("both have {} {}", if one { "a row" } else { "rows" }, listed(&both)) });
        }
    }

    // 2. the fields: one that isn't there, then each that is
    if !missing.is_empty() {
        out.add(if missing.len() == 1 { &missing[0] } else { "" }, format!("{} ha{} no field there you can fill", ticks(&missing), if missing.len() == 1 { "s" } else { "ve" }));
    }
    for (f, p) in &a.properties {
        if !mine.field(a, f) {
            out.private = true;
            continue;
        }
        let Some(q) = b.properties.get(f).filter(|_| theirs.field(b, f)) else { continue };
        let (p, q, at, to) = (p.normalize(), q.normalize(), format!("{}.{}", a.name, f), format!("{}.{}", b.name, f));
        field(&mut out, a, f, &p, &q, (mine.is(Kind::Field, &at), theirs.is(Kind::Field, &to)));
        decisions(&mut out, f, &format!(" on `{}`", f), (&p.decided, &mine, &at), (&q.decided, &theirs, &to), Kind::Field);
    }

    // one that every row there has, and these rows can't
    for (f, _) in b.properties.iter().filter(|(f, q)| !a.properties.contains_key(*f) && q.normalize().required && !q.normalize().key && theirs.field(b, f)) {
        out.add(f, format!("`{}` must be filled there and isn't a field here", f));
    }

    // 3. what the entity says of itself
    whole(&mut out, a, b, (mine.is(Kind::Entity, &a.name), theirs.is(Kind::Entity, &b.name)));
    decisions(&mut out, "", "", (&a.decided, &mine, &a.name), (&b.decided, &theirs, &b.name), Kind::Entity);

    // 4. what is about it: links, guardrails, metrics, actions, functions, known questions, words, the policy
    about(&mut out, (here, a, &mine), (there, b, &theirs), going);
    if out.private {
        out.add("", "it has something private here: a person moves it on the page".into());
    }
    out.all
}

/// The things to settle, in one sentence: the first few, then how many more.
pub fn words(list: &[Differ]) -> String {
    let mut all: Vec<String> = list.iter().take(NAMED).map(|d| d.why.clone()).collect();
    if list.len() > NAMED {
        all.push(format!("and {} more", list.len() - NAMED));
    }
    all.join("; ")
}

/// The refusal every way in gives: `from`'s entity and `to`'s differ, and in what. What to do is the caller's to add.
pub fn refusal(from: &str, to: &str, name: &str, list: &[Differ]) -> String {
    format!("{}'s {} and {}'s differ, so its rows can't go into that one as they are: {}.", from, name, to, words(list).trim_end_matches(['.', '?', '!']))
}

/// What is left behind when the rows go, in words: `to` keeps its own descriptions (and area) where the two differ.
/// Empty when they are the same.
pub fn kept(here: &Ontology, there: &Ontology, name: &str, to: &str) -> String {
    let (Some(a), Some(b)) = (entity(here, name), entity(there, name)) else { return String::new() };
    let (mut own, mut none): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut one = |what: String, was: &str, now: &str| {
        if !was.trim().is_empty() && was.trim() != now.trim() {
            if now.trim().is_empty() { none.push(what) } else { own.push(what) }
        }
    };
    one(a.name.clone(), &a.description, &b.description);
    for (f, p) in &a.properties {
        if let Some(q) = b.properties.get(f) {
            one(f.clone(), &p.normalize().description, &q.normalize().description);
        }
    }
    let theirs = there.outgoing(&b.name);
    for r in here.outgoing(&a.name) {
        if let Some(l) = theirs.iter().find(|l| l.name == r.name) {
            one(format!("the link `{}`", r.name), &r.description, &l.description);
        }
    }
    let mut out: Vec<String> = Vec::new();
    if !own.is_empty() {
        out.push(format!("keeps its own words for {}", listed(&own)));
    }
    if !none.is_empty() {
        out.push(format!("has {} for {}", if own.is_empty() { "no words" } else { "none" }, listed(&none)));
    }
    // where it is listed is the new home's too
    let (was, now) = (here.domain_of(&a.name), there.domain_of(&b.name));
    if was.is_some() && was != now {
        out.push(format!("{} area for {}", if now.is_some() { "keeps its own" } else { "has no" }, b.name));
    }
    if out.is_empty() {
        return String::new();
    }
    let left = if none.is_empty() { "" } else { " (the old words are left behind)" };
    format!("{} {}{}", to, and_words(&out.iter().map(String::as_str).collect::<Vec<_>>()), left)
}

/// The entity's keys as its rows are told apart: each part of the key, any case.
pub fn row_key(keys: &[String], r: &IndexMap<String, Yaml>) -> Vec<String> {
    keys.iter().map(|k| r.get(k.as_str()).map(yaml_words).unwrap_or_default().to_lowercase()).collect()
}

/// The keys of an entity's rows, as they are written: what a joined move remembers of what it brought.
pub fn row_names(ont: &Ontology, name: &str) -> Vec<String> {
    let Some(t) = entity(ont, name) else { return Vec::new() };
    let keys = t.key_properties();
    t.instances.iter().map(|r| row_name(&keys, r)).collect()
}

/// A row by its key, as a person reads it: `gx-1`, or `2026-12-01, north` for a key of two fields.
pub fn row_name(keys: &[String], r: &IndexMap<String, Yaml>) -> String {
    keys.iter().map(|k| r.get(k.as_str()).map(yaml_words).unwrap_or_default()).collect::<Vec<_>>().join(", ")
}

/// "a, b and 3 more".
pub fn listed(names: &[String]) -> String {
    let mut all: Vec<String> = names.iter().take(LISTED).cloned().collect();
    if names.len() > LISTED {
        all.push(format!("{} more", names.len() - LISTED));
    }
    and_words(&all.iter().map(String::as_str).collect::<Vec<_>>())
}

// ---- inside -----------------------------------------------------------------------------------------------------

fn entity<'o>(ont: &'o Ontology, name: &str) -> Option<&'o TypeDef> {
    ont.types.get(name).or_else(|| ont.types.values().find(|t| t.name.eq_ignore_ascii_case(name)))
}

/// Whether its rows' key is one only some people may read (a personal email): then no sentence names a row by it.
pub fn hidden_key(t: &TypeDef) -> bool {
    let hidden = t.masked_fields();
    t.key_properties().iter().any(|k| hidden.contains(k))
}

/// "row gx-1", or "a row" when its key is hidden.
fn the_row(t: &TypeDef, r: &IndexMap<String, Yaml>) -> String {
    if hidden_key(t) { "a row".into() } else { format!("row {}", row_name(&t.key_properties(), r)) }
}

fn ticks(names: &[String]) -> String {
    listed(&names.iter().map(|n| format!("`{}`", n)).collect::<Vec<_>>())
}

/// What a caller may see of one space.
struct Seen {
    set: PrivateSet,
    all: bool,
}

impl Seen {
    fn of(ont: &Ontology, all: bool) -> Seen {
        Seen { set: PrivateSet::of(ont), all }
    }
    /// Whether it is private at all, whoever asks.
    fn is(&self, kind: Kind, name: &str) -> bool {
        self.set.is_private(kind, name)
    }
    fn sees(&self, kind: Kind, name: &str) -> bool {
        self.all || !self.is(kind, name)
    }
    fn field(&self, t: &TypeDef, f: &str) -> bool {
        self.sees(Kind::Field, &format!("{}.{}", t.name, f))
    }
}

/// The things to settle, and whether one of them is private here to this caller (said once, never named).
struct List {
    all: Vec<Differ>,
    private: bool,
}

impl List {
    fn add(&mut self, field: &str, why: String) {
        self.all.push(Differ { field: field.to_string(), why });
    }
}

/// A type as a person says it.
fn type_words(kind: &str) -> String {
    match kind {
        "string" => "text".into(),
        "integer" => "a whole number".into(),
        "number" => "a number".into(),
        "boolean" => "yes or no".into(),
        "date" => "a date".into(),
        "datetime" => "a date and a time".into(),
        "enum" => "one of a list".into(),
        other => format!("`{}`", other),
    }
}

/// How closely a field's values are kept: 0 shown to everybody, 3 personal.
fn closeness(p: &Property) -> usize {
    ["public", "internal", "restricted", "personal"].iter().position(|w| p.sensitivity.as_deref().is_some_and(|s| s.trim().eq_ignore_ascii_case(w))).unwrap_or(0)
}

/// One field both have: what a value of it means, who may see it, and what it says of itself.
fn field(out: &mut List, a: &TypeDef, f: &str, p: &Property, q: &Property, private: (bool, bool)) {
    let kind = |x: &Property| x.kind.trim().to_ascii_lowercase();
    let values = || a.instances.iter().filter_map(|r| r.get(f).filter(|v| !v.is_null()).map(|v| (r, v)));
    let filled = values().next().is_some();
    if kind(p) != kind(q) {
        out.add(f, format!("`{}` is {} here and {} there", f, type_words(&kind(p)), type_words(&kind(q))));
    } else if !q.values.is_empty() {
        let takes = |v: &Yaml| q.values.iter().any(|x| x == v || yaml_words(x) == yaml_words(v));
        let list = |vs: &[Yaml]| -> String {
            let all: Vec<String> = vs.iter().map(yaml_words).collect();
            match all.len() {
                1 => all[0].clone(),
                n if n <= LISTED => format!("{} or {}", all[..n - 1].join(", "), all[n - 1]),
                n => format!("{} and {} more", all[..LISTED].join(", "), n - LISTED),
            }
        };
        if let Some((r, v)) = values().find(|(_, v)| !takes(v)) {
            // a value only some people may read is not quoted
            let says = if closeness(p).max(closeness(q)) >= 2 { "something else".to_string() } else { short(&yaml_words(v)) };
            out.add(f, format!("`{}` there takes {} only ({} says {})", f, list(&q.values), the_row(a, r), says));
        } else {
            let gone: Vec<Yaml> = p.values.iter().filter(|v| !takes(v)).cloned().collect();
            if !gone.is_empty() {
                out.add(f, format!("`{}` may be {} here and not there", f, list(&gone)));
            }
        }
    } else if !p.values.is_empty() {
        out.add(f, format!("`{}` takes a list of values here and anything there", f));
    }
    let unit = |x: &Property| x.unit.as_deref().map(str::trim).filter(|u| !u.is_empty()).map(str::to_string);
    match (unit(p), unit(q)) {
        (Some(x), Some(y)) if x != y => out.add(f, format!("`{}` is in {} here and {} there", f, x, y)),
        (Some(x), None) => out.add(f, format!("`{}` is in {} here and has no unit there", f, x)),
        (None, Some(y)) => out.add(f, format!("`{}` has no unit here and is in {} there", f, y)),
        _ => {}
    }
    // a format, a currency or a scale is written in `extra`: what a value means there must be what it means here
    for k in p.extra.keys().chain(q.extra.keys().filter(|k| filled && !p.extra.contains_key(*k))) {
        if p.extra.get(k) != q.extra.get(k) {
            let said = |x: &Property| x.extra.get(k).map(|v| short(&yaml_words(v))).unwrap_or_else(|| "not said".into());
            out.add(f, format!("the `{}` of `{}` is {} here and {} there", k, f, said(p), said(q)));
        }
    }
    if p.iri.is_some() && p.iri != q.iri {
        out.add(f, format!("`{}` stands for {} here and not there", f, p.iri.as_deref().unwrap_or_default()));
    }
    // who may read the values: never more people than here
    if private.0 && !private.1 {
        out.add(f, format!("`{}` is private here and not there", f));
    }
    if closeness(p) > closeness(q) {
        out.add(f, if closeness(p) >= 2 && closeness(q) < 2 { format!("`{}` is hidden here and not there", f) } else { format!("`{}` is marked {} here and {} there", f, p.sensitivity.as_deref().unwrap_or_default().trim(), q.sensitivity.as_deref().unwrap_or("not").trim()) });
    }
    if p.retired.is_some() != q.retired.is_some() {
        out.add(f, format!("`{}` is retired {}", f, if p.retired.is_some() { "here and not there" } else { "there and not here" }));
    }
    if !p.key {
        if q.required && !p.required {
            if let Some(r) = a.instances.iter().find(|r| r.get(f).is_none_or(|v| v.is_null())) {
                out.add(f, format!("`{}` must be filled there ({} has none)", f, the_row(a, r)));
            }
        } else if p.required && !q.required {
            out.add(f, format!("`{}` must be filled here and not there", f));
        }
    }
    if p.review_by.is_some() && p.review_by != q.review_by {
        out.add(f, format!("`{}` is to be looked at again by {} only here", f, p.review_by.as_deref().unwrap_or_default()));
    }
}

/// What the entity says of itself besides its description: each of its own things the other hasn't.
fn whole(out: &mut List, a: &TypeDef, b: &TypeDef, private: (bool, bool)) {
    if private.0 && !private.1 {
        out.add("", "it is private here and not there".into());
    }
    if a.retired.is_some() {
        out.add("", "it is retired here and not there".into());
    }
    if let Some(x) = a.parent.as_ref().filter(|x| b.parent.as_ref() != Some(x)) {
        out.add("", format!("it is a kind of {} here and not there", x));
    }
    let owner = a.owner.trim();
    if !owner.is_empty() && !owner.eq_ignore_ascii_case(b.owner.trim()) {
        out.add("", if b.owner.trim().is_empty() { format!("its owner is {} here and nobody there", owner) } else { format!("its owner is {} here and {} there", owner, b.owner.trim()) });
    }
    let own = |x: &[String], y: &[String]| -> Vec<String> { x.iter().filter(|n| !y.iter().any(|m| m.eq_ignore_ascii_case(n))).cloned().collect() };
    let tags = own(&a.tags, &b.tags);
    if !tags.is_empty() {
        out.add("", format!("its tag{} {} {} only here", if tags.len() == 1 { "" } else { "s" }, listed(&tags), if tags.len() == 1 { "is" } else { "are" }));
    }
    let never = own(&a.forbidden, &b.forbidden);
    if !never.is_empty() {
        out.add("", format!("it may never carry {} here, and may there", ticks(&never)));
    }
    if a.waivers.iter().any(|w| !b.waivers.iter().any(|x| same(w, x, &[]))) {
        out.add("", "an exception to a guardrail for one of its rows is only here".into());
    }
    if a.iri.is_some() && a.iri != b.iri {
        out.add("", format!("it stands for {} here and not there", a.iri.as_deref().unwrap_or_default()));
    }
    for (k, v) in a.extra.iter().filter(|(k, v)| b.extra.get(*k) != Some(v)) {
        out.add("", format!("its `{}` is {} here and {} there", k, short(&yaml_words(v)), b.extra.get(k).map(|v| short(&yaml_words(v))).unwrap_or_else(|| "not said".into())));
    }
    if a.review_by.is_some() && a.review_by != b.review_by {
        out.add("", format!("it is to be looked at again by {} only here", a.review_by.as_deref().unwrap_or_default()));
    }
}

/// The questions and decisions on one thing here that the other hasn't. One the caller may not see here is never
/// quoted; one it may not see there counts as not there.
fn decisions(out: &mut List, field: &str, on: &str, (here, mine, a): (&[Decision], &Seen, &str), (there, theirs, b): (&[Decision], &Seen, &str), kind: Kind) {
    let seen = |s: &Seen, owner: &str, d: &Decision, i: usize| s.all || !(d.private || s.is(Kind::Decision, &decision_name(kind, owner, i + 1)));
    for (i, d) in here.iter().enumerate() {
        if there.iter().enumerate().any(|(j, x)| x == d && seen(theirs, b, x, j)) {
            continue;
        }
        if !seen(mine, a, d, i) {
            out.private = true;
            continue;
        }
        let what = if d.status_word() == "decided" { "decision" } else { "question" };
        // asked or decided there too, by somebody else or on another day: still not the same one
        let too = there.iter().enumerate().any(|(j, x)| x.statement.trim() == d.statement.trim() && x.status_word() == d.status_word() && seen(theirs, b, x, j));
        let whose = if on.is_empty() { "its" } else { "the" };
        out.add(field, format!("{} {} \u{201c}{}\u{201d}{} {}", whose, what, short(&d.statement), on, if too { "is written differently there" } else { "is only here" }));
    }
}

/// What is about the entity here and not there: its links, the guardrails on it, the metrics, actions, functions and
/// known questions that read it, its words and the policy on it.
fn about(out: &mut List, (here, a, mine): (&Ontology, &TypeDef, &Seen), (there, b, theirs): (&Ontology, &TypeDef, &Seen), going: &[(String, String)]) {
    let goes = |kind: &str, n: &str| going.iter().any(|(k, x)| k == kind && x.eq_ignore_ascii_case(n));
    let own = |file: &str| here.layer_of(file).is_none();
    // links that start at it (or at what it is a kind of)
    let (links, their_links) = (here.outgoing(&a.name), there.outgoing(&b.name));
    for r in links.iter().filter(|r| !goes("link", &r.name)) {
        if !mine.sees(Kind::Link, &r.qualified()) {
            out.private = true;
            continue;
        }
        match their_links.iter().find(|l| l.name == r.name && theirs.sees(Kind::Link, &l.qualified())) {
            None => out.add("", format!("its link `{}` is only here", r.name)),
            Some(l) if !same_link(r, l) => out.add("", format!("its link `{}` is not the same there", r.name)),
            // in a file of its own it would go along, and there is one there
            Some(_) if own(&r.file) && r.file != a.file && r.from == a.name => out.add("", format!("its link `{}` is in both: take it out here first", r.name)),
            Some(l) => decisions(out, "", &format!(" on the link `{}`", r.name), (&r.decided, mine, &r.qualified()), (&l.decided, theirs, &l.qualified()), Kind::Link),
        }
    }
    // the guardrails on it, on what it is a kind of, on the field sets it includes and on those links; not on a link
    // that starts elsewhere and stays
    let mut on: Vec<String> = here.self_and_ancestors(&a.name);
    on.extend(here.self_and_ancestors(&a.name).iter().filter_map(|n| here.types.get(n)).flat_map(|t| t.includes.iter().map(|i| i.set().to_string())));
    on.extend(links.iter().flat_map(|r| [r.name.clone(), r.qualified()]));
    for c in here.constraints_for(&a.name).into_iter().filter(|c| on.iter().any(|o| o.eq_ignore_ascii_case(c.applies_to.trim())) && !goes("guardrail", &c.id)) {
        if !mine.sees(Kind::Guardrail, &c.id) {
            out.private = true;
            continue;
        }
        match there.constraints.values().find(|x| x.id.eq_ignore_ascii_case(&c.id) && theirs.sees(Kind::Guardrail, &x.id)) {
            None => out.add("", format!("its guardrail {} is only here", c.id)),
            Some(x) if !same(c, x, &[]) => out.add("", format!("its guardrail {} is not the same there", c.id)),
            Some(_) if own(&c.file) => out.add("", format!("its guardrail {} is in both: take it out here first", c.id)),
            Some(_) => {}
        }
    }
    // what reads it here, which would be left with nothing to read
    let (metrics, functions) = here.used_in(&a.name);
    let reads = |out: &mut List, kind: &str, k: Kind, n: &str, says: String, there_too: Option<bool>| {
        if goes(kind, n) {
        } else if !mine.sees(k, n) {
            out.private = true;
        } else {
            match there_too.filter(|_| theirs.sees(k, n)) {
                None => out.add("", format!("{} and is only here", says)),
                Some(false) => out.add("", format!("{} and is not the same there", says)),
                Some(true) => {}
            }
        }
    };
    for n in &metrics {
        reads(out, "metric", Kind::Metric, n, format!("the metric {} counts it", n), here.metrics.get(n).and_then(|m| there.metrics.get(n).map(|x| same(m, x, &[]))));
    }
    for x in here.actions.values().filter(|x| x.entities_taken().contains(&a.name)) {
        reads(out, "action", Kind::Action, &x.name, format!("the action {} takes it", x.name), there.action(&x.name).map(|y| same(x, y, &[])));
    }
    for n in &functions {
        reads(out, "function", Kind::Function, n, format!("the function {} uses it", n), here.functions.get(n).and_then(|m| there.functions.get(n).map(|x| same(m, x, &[]))));
    }
    let part = format!("{}.", a.name);
    for q in here.questions.values().filter(|q| q.uses.iter().any(|u| u.trim() == a.name || u.trim().starts_with(&part))) {
        reads(out, "question", Kind::Question, &q.name, format!("the known question \u{201c}{}\u{201d} uses it", short(&q.asks)), there.questions.get(&q.name).map(|x| same(q, x, &[])));
    }
    // its words come along; one that is there already can't
    for g in here.glossary.iter().filter(|g| own(&g.file) && !goes("term", &g.term) && g.means.split('.').next().unwrap_or("").trim() == a.name && mine.sees(Kind::Word, &g.term)) {
        if there.glossary.iter().any(|x| x.term.eq_ignore_ascii_case(&g.term) && theirs.sees(Kind::Word, &x.term)) {
            out.add("", format!("the word \u{201c}{}\u{201d} is in both: take it out here first", g.term));
        }
    }
    // who may change it
    let guards = |ont: &Ontology| -> Vec<crate::schema::PolicyRule> {
        let is = |n: &str| n.trim().eq_ignore_ascii_case(&a.name) || n.trim().to_lowercase().starts_with(&part.to_lowercase());
        ont.manifest.policy.iter().filter(|r| r.when.entity.as_deref().is_some_and(is) || r.when.name.as_deref().is_some_and(is)).cloned().collect()
    };
    let there_guards = guards(there);
    if guards(here).iter().any(|r| !there_guards.contains(r)) {
        out.add("", "a rule on who may change it is only here".into());
    }
}

/// The same link, its description and its decisions aside (those are looked at on their own).
fn same_link(r: &Relationship, l: &Relationship) -> bool {
    same(r, l, &["description", "decided", "from", "private"]) && (!r.private || l.private)
}

/// The same definition whatever file it is in.
fn same<T: serde::Serialize>(a: &T, b: &T, without: &[&str]) -> bool {
    let value = |x: &T| {
        let mut j = serde_json::to_value(x).unwrap_or(Json::Null);
        if let Some(m) = j.as_object_mut() {
            m.retain(|k, _| k != "file" && !without.contains(&k.as_str()));
        }
        j
    };
    value(a) == value(b)
}

/// A text in a sentence: on one line, cut when it is long.
fn short(t: &str) -> String {
    let one = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= QUOTED { one } else { format!("{}\u{2026}", one.chars().take(QUOTED).collect::<String>().trim_end()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::ontology_of;

    const TOP: (&str, &str) = ("ontology.yaml", "name: acme\nformat: 5\n");
    /// Globex's call notes, with these lines among the fields and these after the rows.
    fn note(fields: &str, row: &str, after: &str) -> String {
        format!("entity: CallNote\ndescription: What was said on a call.\nproperties:\n  note_id: {{ type: string, key: true }}\n  text: {{ type: string, description: What was said. }}\n{}instances:\n  - {{ note_id: g1, text: Weekly numbers please{} }}\n{}", fields, row, after)
    }
    fn there(fields: &str, after: &str) -> String {
        note(fields, "", after).replace("g1", "a1")
    }
    fn say(here: &[(&str, &str)], other: &[(&str, &str)], sees: bool) -> Vec<String> {
        differ(&ontology_of(here), &ontology_of(other), "CallNote", sees, &[]).into_iter().map(|d| d.why).collect()
    }
    /// What is said of the entity in one file here and there.
    fn of(here: &str, other: &str) -> Vec<String> {
        say(&[TOP, ("types/note.yaml", here)], &[TOP, ("types/note.yaml", other)], true)
    }

    #[test]
    fn the_same_shape_joins_and_only_descriptions_and_the_area_may_differ() {
        let areas = |a: &str| format!("name: acme\nformat: 5\nareas:\n  - {{ name: {}, entities: [CallNote] }}\n", a);
        let (ours, theirs) = (note("  mood: { type: string, description: How they felt. }\n", ", mood: good", ""), there("  mood: string\n", "").replace("What was said on a call", "One call, in our words"));
        let (here, other) = (ontology_of(&[("ontology.yaml", &areas("Calls")), ("types/note.yaml", &ours)]), ontology_of(&[("ontology.yaml", &areas("Clients")), ("types/note.yaml", &theirs)]));
        assert_eq!(rows_may_join(&here, &other, "CallNote", false), Ok(()));
        assert_eq!(kept(&here, &other, "CallNote", "acme-internal"), "acme-internal keeps its own words for CallNote, has none for mood and keeps its own area for CallNote (the old words are left behind)");
        let same = ontology_of(&[TOP, ("types/note.yaml", &ours.replace("g1", "a1"))]);
        assert_eq!(kept(&ontology_of(&[TOP, ("types/note.yaml", &ours)]), &same, "CallNote", "acme-internal"), "", "nothing is left behind, nothing is said");
        // a row carries its own questions and decisions with it
        let asked = note("", "", "").replace("Weekly numbers please }", "Weekly numbers please, decided: [{ by: Dana, at: 2026-12-01, statement: Weekly or monthly?, status: open }] }");
        assert_eq!(of(&asked, &there("", "")), Vec::<String>::new());
    }

    #[test]
    fn a_field_that_means_something_else_there_is_named() {
        for (here, row, other, why) in [
            ("  length: { type: integer, unit: hours }\n", ", length: 2", "  length: { type: integer, unit: minutes }\n", "`length` is in hours here and minutes there"),
            ("  length: { type: integer, unit: hours }\n", "", "  length: integer\n", "`length` is in hours here and has no unit there"),
            ("  length: integer\n", ", length: 2", "  length: { type: integer, unit: minutes }\n", "`length` has no unit here and is in minutes there"),
            ("  length: string\n", ", length: long", "  length: integer\n", "`length` is text here and a whole number there"),
            ("  mood: { type: enum, values: [good, bad, tense] }\n", ", mood: tense", "  mood: { type: enum, values: [good, bad] }\n", "`mood` there takes good or bad only (row g1 says tense)"),
            ("  mood: { type: enum, values: [good, bad, tense] }\n", ", mood: good", "  mood: { type: enum, values: [good, bad] }\n", "`mood` may be tense here and not there"),
            ("  spend: { type: number, extra: { currency: USD } }\n", ", spend: 5", "  spend: { type: number, extra: { currency: EUR } }\n", "the `currency` of `spend` is USD here and EUR there"),
            ("  spend: number\n", ", spend: 5", "  spend: { type: number, extra: { scale: thousands } }\n", "the `scale` of `spend` is not said here and thousands there"),
            ("  phone: { type: string, sensitivity: personal }\n", ", phone: '1'", "  phone: string\n", "`phone` is hidden here and not there"),
            ("  phone: { type: string, private: true }\n", ", phone: '1'", "  phone: string\n", "`phone` is private here and not there"),
            ("  phone: { type: string, retired: { since: 2026-12-01 } }\n", "", "  phone: string\n", "`phone` is retired here and not there"),
            ("  owner: string\n", "", "  owner: { type: string, required: true }\n", "`owner` must be filled there (row g1 has none)"),
            ("  mood: { type: string, decided: [{ by: Dana, at: 2026-12-01, statement: Who fills it?, status: open }] }\n", "", "  mood: string\n", "the question \u{201c}Who fills it?\u{201d} on `mood` is only here"),
            ("  mood: string\n", "", "", "`mood` has no field there you can fill"),
            ("  mood: string\n  tone: string\n", ", mood: good", "", "`mood` and `tone` have no field there you can fill"),
        ] {
            assert_eq!(of(&note(here, row, ""), &there(other, "")), vec![why.to_string()], "{} into {}", here, other);
        }
        // the key, and a row that is there
        assert_eq!(of(&note("", "", "").replace("note_id", "call_id"), &there("", "")), vec!["`call_id` has no field there you can fill".to_string()]);
        assert_eq!(of(&note("", "", "").replace("text: { type: string,", "text: { type: string, key: true,"), &there("", ""))[0], "its rows are told apart by `note_id` and `text` here and by `note_id` there");
        assert_eq!(of(&note("", "", ""), &there("", "").replace("a1", "G1")), vec!["both have a row g1".to_string()]);
        assert_eq!(of(&note("", "", "").replace("key: true", "key: true, sensitivity: personal"), &there("", "").replace("a1", "G1").replace("key: true", "key: true, sensitivity: personal")), vec!["1 row has the same key as one there".to_string()], "a personal key is not quoted");
    }

    #[test]
    fn what_the_entity_has_of_its_own_is_named() {
        let meeting = ("types/meeting.yaml", "entity: Meeting\ndescription: A meeting.\nproperties:\n  meeting_id: { type: string, key: true }\n  note_id: string\n");
        let plain = there("", "");
        let one = |after: &str, more: &[(&str, &str)]| -> Vec<String> {
            let text = note("", "", after);
            let mut files = vec![TOP, meeting, ("types/note.yaml", text.as_str())];
            files.extend(more.iter().copied());
            say(&files, &[TOP, meeting, ("types/note.yaml", &plain)], true)
        };
        assert!(one("", &[]).is_empty());
        assert_eq!(one("decided:\n  - { by: Dana, at: 2026-12-01, statement: Does Globex allow recordings?, status: open }\n", &[]), ["its question \u{201c}Does Globex allow recordings?\u{201d} is only here"]);
        assert_eq!(one("decided:\n  - { by: Dana, at: 2026-12-01, statement: Never record Globex. }\n", &[]), ["its decision \u{201c}Never record Globex.\u{201d} is only here"]);
        assert_eq!(one("relationships:\n  about: { to: Meeting, cardinality: many_to_one, via: note_id }\n", &[]), ["its link `about` is only here"]);
        assert_eq!(one("owner: Dana\ntags: [calls]\n", &[]), ["its owner is Dana here and nobody there", "its tag calls is only here"]);
        assert_eq!(one("extra: { kept_for: 2 years }\n", &[]), ["its `kept_for` is 2 years here and not said there"]);
        let rule = ("constraints/rules.yaml", "constraints:\n  - { id: CN-1, name: Notes say something, applies_to: CallNote, rule: \"text != ''\", severity: block }\n");
        assert_eq!(one("", &[rule]), ["its guardrail CN-1 is only here"]);
        let act = ("actions/send.yaml", "action: send_note\ndescription: Send it on.\ninputs: { note: CallNote }\napprovals: [{ by: Dana }]\n");
        assert_eq!(one("", &[act]), ["the action send_note takes it and is only here"]);
        // in both: it would come along to where one is already
        let text = note("", "", "");
        assert_eq!(say(&[TOP, ("types/note.yaml", &text), rule], &[TOP, ("types/note.yaml", &plain), rule], true), ["its guardrail CN-1 is in both: take it out here first"]);
        // the same change moves the guardrail too: it isn't left behind
        let (here, other) = (ontology_of(&[TOP, ("types/note.yaml", &text), rule]), ontology_of(&[TOP, ("types/note.yaml", &plain)]));
        assert!(differ(&here, &other, "CallNote", true, &[("guardrail".into(), "CN-1".into())]).is_empty());
    }

    #[test]
    fn a_private_field_there_sounds_like_a_missing_one_and_nothing_of_it_is_said() {
        let here = note("  score: { type: integer, unit: points }\n", ", score: 4", "");
        let hidden = there("  score: { type: enum, values: [low, high], unit: grades, description: Never tell them., private: true }\n", "");
        let (a, b) = ([TOP, ("types/note.yaml", here.as_str())], [TOP, ("types/note.yaml", hidden.as_str())]);
        let missing = there("", "");
        let c = [TOP, ("types/note.yaml", missing.as_str())];
        assert_eq!(say(&a, &b, false), say(&a, &c, false));
        assert_eq!(say(&a, &b, false), ["`score` has no field there you can fill"]);
        assert_eq!(missing_there(&ontology_of(&a), &ontology_of(&b), "CallNote", false), ["score"]);
        assert!(missing_there(&ontology_of(&a), &ontology_of(&b), "CallNote", true).is_empty(), "somebody who may see it is told how it differs");
        assert_eq!(say(&a, &b, true), ["`score` is a whole number here and one of a list there", "`score` is in points here and grades there"]);
        // and what is private here is never named to who may not see it
        assert_eq!(say(&b.map(|(f, t)| (f, t)), &a, false), ["it has something private here: a person moves it on the page"]);
    }

    #[test]
    fn a_refusal_names_a_few_things_and_counts_the_rest() {
        let list: Vec<Differ> = (1..=6).map(|n| Differ { field: String::new(), why: format!("thing {}", n) }).collect();
        assert_eq!(refusal("client-globex", "acme-internal", "CallNote", &list), "client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: thing 1; thing 2; thing 3; thing 4; and 2 more.");
        assert_eq!(refusal("client-globex", "acme-internal", "CallNote", &list[..1]), "client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: thing 1.");
    }
}
