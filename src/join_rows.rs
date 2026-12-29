//! Whether the rows of one space's entity may go into the entity of the same name in another space (0.4.38). A move
//! that finds the entity at its new home adds the rows to that one and keeps nothing else of the old one, so it goes
//! only when nothing of the old one is lost or changes its meaning on the way: the same key, the same fields with the
//! same type, unit and values, no question, decision, link, guardrail or metric of its own that the other lacks, and every
//! row of another entity its rows name there too, the same one (`rows_named`; so for a plain move). Otherwise each thing to settle first is said (`differ`), in one sentence whoever asks (`refusal`): the page, an AI,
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

/// Whether `here`'s entity may go to where `there` is: into the one of its name, when nothing of its rows is lost, changes
/// its meaning or is shown to more people and no row there is written over; or as it is, when no row of it names another
/// thing there. Otherwise why not. `sees_private`: whether the caller may read private definitions, in either space.
/// `going`: as in `differ`.
pub fn may_go(here: &Ontology, there: &Ontology, name: &str, sees_private: bool, going: &[(String, String)]) -> Result<(), String> {
    let list = if entity(there, name).is_none() {
        rows_named(here, there, name, sees_private, going)
    } else if let Some(why) = stops(here, there, name, sees_private) {
        return Err(why);
    } else {
        differ(here, there, name, sees_private, going)
    };
    if list.is_empty() { Ok(()) } else { Err(words(&list)) }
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
    [a, b].into_iter().any(from_table).then(|| "one of them reads its rows from a table".into())
}

/// The fields the entity has here and the other hasn't, or has where this caller can't see it (the two are told the
/// same way). A field private here is left out for a caller who may not see it.
fn missing_there(here: &Ontology, there: &Ontology, name: &str, sees_private: bool) -> Vec<String> {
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
    } else if ka.iter().all(|k| theirs.field(b, k)) {
        // a key this caller may not see there is a field that isn't there: whether a row has it is never said
        let have: std::collections::HashSet<Vec<String>> = b.instances.iter().map(|r| row_key(&ka, r)).collect();
        let both: Vec<String> = a.instances.iter().filter(|r| have.contains(&row_key(&ka, r))).map(|r| row_name(&ka, r)).collect();
        if !both.is_empty() {
            let one = both.len() == 1;
            out.add("", if hidden_key(a) || hidden_key(b) { "a row here has the same key as one there".into() } else { format!("both have {} {}", if one { "a row" } else { "rows" }, listed(&both)) });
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
    // 5. the rows of others that its rows name
    named(&mut out, (here, a, &mine), (there, &theirs), going);
    out.said()
}

/// The things to settle before an entity with no namesake there goes as it is: a row of it that would name another thing
/// there, or nothing, than it does here. Told apart as in `differ`.
pub fn rows_named(here: &Ontology, there: &Ontology, name: &str, sees_private: bool, going: &[(String, String)]) -> Vec<Differ> {
    let Some(a) = entity(here, name) else { return Vec::new() };
    let mut out = List { all: Vec::new(), private: false };
    named(&mut out, (here, a, &Seen::of(here, sees_private)), (there, &Seen::of(there, sees_private)), going);
    out.said()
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
    fn said(mut self) -> Vec<Differ> {
        if self.private {
            self.add("", "it has something private here: a person moves it on the page".into());
        }
        self.all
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
    // what a number, a date or a word of a list counts or says is told by its description alone: a text says it itself
    let (was, now) = (p.description.trim(), q.description.trim());
    let same = |t: &str| t.trim_end_matches('.').split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if filled && !p.key && (kind(p) != "string" || !p.values.is_empty()) && kind(p) == kind(q) && same(was) != same(now) {
        let said = |t: &str| if t.is_empty() { "nothing".to_string() } else { format!("\u{201c}{}\u{201d}", short(t)) };
        out.add(f, format!("`{}` is described as {} here and {} there", f, said(was), said(now)));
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

/// Whether an entity's rows are read from somewhere else than its own file.
fn from_table(t: &TypeDef) -> bool {
    t.source.is_some() || t.sample.is_some() || t.rows_of.is_some() || t.rows.is_some() || !t.copies.is_empty()
}

/// How an entity's rows and another's name each other: by fields of its own that hold the other's key (`own`), or by fields
/// of the other that hold its key.
struct Meets {
    other: String,
    own: bool,
    fields: Vec<String>,
}

/// Every way the rows of `a` and of another entity name each other: a link (by its `via:`, on either end, or by a field
/// named as the other end's key), a field whose type is an entity, and a field that goes by the key of an entity it is
/// called after (`project_id`) with no link said. A link with a table of its own, or resolved elsewhere, is in no row; a
/// row that stays and names one of these goes on naming it, by the stub it leaves.
fn meets(ont: &Ontology, a: &TypeDef) -> Vec<Meets> {
    let written = |t: &TypeDef, f: &str| t.properties.keys().find(|p| p.eq_ignore_ascii_case(f.trim())).cloned();
    let lower = |k: &[String]| k.iter().map(|x| x.to_lowercase()).collect::<std::collections::BTreeSet<_>>();
    // the fields of `t` that go by the whole key of `o`, when that isn't its own key too
    let by_key = |t: &TypeDef, o: &TypeDef| -> Option<Vec<String>> {
        let keys = o.key_properties();
        (!keys.is_empty() && lower(&keys) != lower(&t.key_properties())).then(|| keys.iter().map(|k| written(t, k)).collect::<Option<Vec<_>>>()).flatten()
    };
    let mut out: Vec<Meets> = Vec::new();
    let links = ont.outgoing(&a.name).into_iter().map(|r| (r, true)).chain(ont.incoming(&a.name).into_iter().filter(|r| !ont.is_a(&a.name, &r.from)).map(|r| (r, false)));
    for (r, starts) in links.filter(|(r, _)| r.source.is_none() && r.resolved.is_none()) {
        let Some(o) = entity(ont, if starts { &r.to } else { &r.from }) else { continue };
        let (own, fields) = match r.via.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => match crate::rules::via_holder(ont, r, v) {
                Some(on_from) if on_from == starts => (true, written(a, v).map(|f| vec![f])),
                Some(_) => (false, written(o, v).map(|f| vec![f])),
                None => continue,
            },
            None => match by_key(a, o) {
                Some(f) => (true, Some(f)),
                None => (false, by_key(o, a)),
            },
        };
        if let Some(fields) = fields.filter(|_| own || starts) {
            out.push(Meets { other: o.name.clone(), own, fields });
        }
    }
    for (f, p) in &a.properties {
        if let Some(o) = entity(ont, p.normalize().kind.trim()) {
            out.push(Meets { other: o.name.clone(), own: true, fields: vec![f.clone()] });
        }
    }
    let of = crate::source_notes::words;
    for o in ont.types.values().filter(|o| o.name != a.name && !out.iter().any(|m| m.other == o.name)).collect::<Vec<_>>() {
        if let Some(fields) = by_key(a, o).filter(|k| of(&o.name).last().is_some_and(|w| k.iter().any(|f| of(f).contains(w)))) {
            out.push(Meets { other: o.name.clone(), own: true, fields });
        }
    }
    out
}

type Row = IndexMap<String, Yaml>;

fn cell(v: &Yaml) -> String {
    yaml_words(v).trim().to_lowercase()
}

/// The keys one row holds in these fields, for a key of `parts` fields: a single field may hold a list, or `a|b`.
fn keys_in(r: &Row, fields: &[String], parts: usize) -> Vec<Vec<String>> {
    let one = |v: &Yaml| if parts > 1 { cell(v).split('|').map(|p| p.trim().to_string()).collect() } else { vec![cell(v)] };
    let filled = |f: &String| r.get(f).filter(|v| !v.is_null());
    let keys: Vec<Vec<String>> = match fields {
        [f] => match filled(f) {
            Some(Yaml::Sequence(l)) => l.iter().map(one).collect(),
            v => v.map(one).into_iter().collect(),
        },
        _ => vec![fields.iter().map(|f| filled(f).map(cell).unwrap_or_default()).collect()],
    };
    keys.into_iter().filter(|k| k.iter().all(|p| !p.is_empty())).collect()
}

/// The rows an entity and its kinds have in their own files, by key, and whether some are read from a table. What this
/// caller may not see is as if it weren't there.
fn rows_by_key<'o>(ont: &'o Ontology, seen: &Seen, name: &str) -> (std::collections::BTreeMap<Vec<String>, (&'o TypeDef, &'o Row)>, bool) {
    let (mut all, mut table) = (std::collections::BTreeMap::new(), false);
    for t in ont.types.values().filter(|t| ont.is_a(&t.name, name) && seen.sees(Kind::Entity, &t.name) && t.key_properties().iter().all(|k| seen.field(t, k))) {
        table |= from_table(t);
        for r in &t.instances {
            all.entry(row_key(&t.key_properties(), r)).or_insert((t, r));
        }
    }
    (all, table)
}

/// The rows of other entities that these rows name, or that name them where a link of these says so: each has to be there
/// and be the same one (the same key, and no value that says otherwise), or go in the same change. A key means something
/// only among its own rows.
fn named(out: &mut List, (here, a, mine): (&Ontology, &TypeDef, &Seen), (there, theirs): (&Ontology, &Seen), going: &[(String, String)]) {
    for m in meets(here, a) {
        let (Some(o), Some(p)) = (entity(here, &m.other), entity(there, &m.other)) else { continue };
        let goes = o.name == a.name || going.iter().any(|(k, n)| k == "entity" && n.eq_ignore_ascii_case(&o.name));
        let ((ours, table), (others, their_table)) = (rows_by_key(here, &Seen { set: PrivateSet::of(here), all: true }, &o.name), rows_by_key(there, theirs, &p.name));
        // the same table read on both sides: the same rows
        let source = |ont: &Ontology, t: &TypeDef| t.source.as_ref().and_then(|s| Some((ont.sources.get(&s.connection)?.clone(), s.clone())));
        let shared = matches!((source(here, o), source(there, p)), (Some((c, s)), Some((d, q))) if same(&c, &d, &[]) && same(&s, &q, &[]));
        let called = |k: &Vec<String>| ours.get(k).or_else(|| others.get(k)).map(|(t, r)| row_name(&t.key_properties(), r)).unwrap_or_else(|| k.join(", "));
        let (parts, own_keys) = (o.key_properties().len(), a.key_properties());
        let wanted: std::collections::BTreeSet<Vec<String>> = if m.own {
            a.instances.iter().flat_map(|r| keys_in(r, &m.fields, parts)).collect()
        } else {
            let these: std::collections::HashSet<Vec<String>> = a.instances.iter().map(|r| row_key(&own_keys, r)).collect();
            ours.iter().chain(others.iter()).filter(|(_, (_, r))| keys_in(r, &m.fields, own_keys.len()).iter().any(|k| these.contains(k))).map(|(k, _)| k.clone()).collect()
        };
        let (mut not, mut another, mut unknown): (Vec<String>, Vec<String>, Vec<String>) = Default::default();
        for k in &wanted {
            let list = match (ours.get(k), others.get(k)) {
                (Some(_), _) if goes => continue,
                (Some((t, r)), Some((u, q))) => {
                    // what both rows say and differs, as far as this caller sees there
                    let differs: Vec<&String> = r.iter().filter(|(f, v)| f.as_str() != "decided" && !v.is_null() && theirs.field(u, f) && q.get(*f).is_some_and(|w| !w.is_null() && cell(w) != cell(v))).map(|(f, _)| f).collect();
                    if !differs.is_empty() && differs.iter().all(|f| !mine.field(t, f)) {
                        out.private = true;
                        continue;
                    }
                    if differs.is_empty() {
                        continue;
                    }
                    &mut another
                }
                (None, Some(_)) if !table => &mut another,
                (None, None) if shared || !(table || their_table) => continue,
                (Some(_), None) if !their_table => &mut not,
                _ => &mut unknown,
            };
            list.push(called(k));
        }
        let hidden = hidden_key(o) || hidden_key(p);
        for (list, one, many) in [(another, "is another one there", "are others there"), (not, "isn't there", "aren't there"), (unknown, "nobody can look up: its rows are read from a table", "nobody can look up: their rows are read from a table")] {
            if list.is_empty() {
                continue;
            }
            if !mine.sees(Kind::Entity, &o.name) {
                out.private = true;
                continue;
            }
            let (what, says) = if hidden { (crate::ontology::a_an(&o.name), one) } else { (format!("{} {}", o.name, listed(&list)), if list.len() == 1 { one } else { many }) };
            out.add("", format!("its rows {} {}, which {}", if m.own { "name" } else { "are linked to" }, what, says));
        }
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
        assert_eq!(may_go(&here, &other, "CallNote", false, &[]), Ok(()));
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
        assert_eq!(of(&note("", "", "").replace("key: true", "key: true, sensitivity: personal"), &there("", "").replace("a1", "G1").replace("key: true", "key: true, sensitivity: personal")), vec!["a row here has the same key as one there".to_string()], "a personal key is not quoted");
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

    /// A row's key means something only among its own rows (0.4.38 re-check: Globex's note about its Project p1 landed on
    /// the business's own p1): the row it names has to be there, and be the same one, however the two are linked.
    #[test]
    fn a_row_that_would_name_another_thing_there_stays() {
        let project = |rows: &str| format!("entity: Project\ndescription: One project.\nproperties:\n  project_id: {{ type: string, key: true }}\n  title: string\n  note_id: string\n{}", rows);
        let one = |title: &str| project(&format!("instances:\n  - {{ project_id: p1, title: {} }}\n", title));
        let link = "relationships:\n  about_project: { to: Project, cardinality: many_to_one }\n";
        let via = "relationships:\n  about_project: { to: Project, cardinality: many_to_one, via: about }\n";
        let (by_name, by_via, typed) = (note("  project_id: string\n", ", project_id: P1", link), note("  about: string\n", ", about: p1", via), note("  about: { type: Project }\n", ", about: p1", ""));
        let unsaid = note("  project_id: string\n", ", project_id: p1", "");
        for text in [&by_name, &by_via, &typed, &unsaid] {
            let bare = text.replace(", project_id: P1", "").replace(", project_id: p1", "").replace(", about: p1", "").replace("g1", "a1");
            let left = |here: &str, other: &str| say(&[TOP, ("types/note.yaml", text), ("types/project.yaml", here)], &[TOP, ("types/note.yaml", &bare), ("types/project.yaml", other)], true);
            assert_eq!(left(&one("Spring promo"), &one("Office move")), ["its rows name Project p1, which is another one there"], "{}", text);
            assert_eq!(left(&one("Spring promo"), &project("")), ["its rows name Project p1, which isn't there"]);
            assert_eq!(left(&project(""), &one("Office move")).len(), 1, "a name that says nothing here may not come to say something there");
            assert_eq!(left(&one("Spring promo"), &one("spring promo")), Vec::<String>::new());
            assert_eq!(left(&project(""), &project("")), Vec::<String>::new());
            // the entity it names goes along, or has no namesake there: said of a plain move too
            let (here, other) = (ontology_of(&[TOP, ("types/note.yaml", text), ("types/project.yaml", &one("Spring promo"))]), ontology_of(&[TOP, ("types/project.yaml", &one("Office move"))]));
            assert_eq!(may_go(&here, &other, "CallNote", true, &[]), Err("its rows name Project p1, which is another one there".into()));
            assert_eq!(may_go(&here, &other, "CallNote", true, &[("entity".into(), "Project".into())]), Ok(()));
        }
        // the other end holds the key
        let held = "relationships:\n  has_projects: { to: Project, cardinality: one_to_many, via: note_id }\n";
        let holds = project("instances:\n  - { project_id: p1, title: Spring promo, note_id: g1 }\n");
        assert_eq!(say(&[TOP, ("types/note.yaml", &note("", "", held)), ("types/project.yaml", &holds)], &[TOP, ("types/note.yaml", &there("", held)), ("types/project.yaml", &project(""))], true), ["its rows are linked to Project p1, which isn't there"]);
        assert_eq!(say(&[TOP, ("types/note.yaml", &note("", "", held)), ("types/project.yaml", &project(""))], &[TOP, ("types/note.yaml", &there("", held)), ("types/project.yaml", &holds)], true), ["its rows are linked to Project p1, which is another one there"]);
        // read from a table there: nobody can look it up
        let table = project("source: { connection: crm, table: projects }\n");
        let crm = ("sources/crm.yaml", "connection: crm\nkind: postgres\ndescription: Where projects are.\n");
        assert_eq!(say(&[TOP, crm, ("types/note.yaml", &by_name), ("types/project.yaml", &one("Spring promo"))], &[TOP, crm, ("types/note.yaml", &there("  project_id: string\n", link)), ("types/project.yaml", &table)], true), ["its rows name Project p1, which nobody can look up: its rows are read from a table"]);
        assert_eq!(say(&[TOP, crm, ("types/note.yaml", &by_name), ("types/project.yaml", &table)], &[TOP, crm, ("types/note.yaml", &there("  project_id: string\n", link)), ("types/project.yaml", &table)], true), Vec::<String>::new());
        // to who may not see it there, a project that is private there isn't there
        let private = format!("{}private: true\n", one("Office move"));
        assert_eq!(say(&[TOP, ("types/note.yaml", &unsaid), ("types/project.yaml", &one("Spring promo"))], &[TOP, ("types/note.yaml", &there("  project_id: string\n", "")), ("types/project.yaml", &private)], false), ["its rows name Project p1, which isn't there"]);
    }

    /// Two customers' days: told apart by the whole key, never by its first field.
    #[test]
    fn a_key_of_several_fields_is_one_key() {
        let day = |rows: &str| format!("entity: CallNote\ndescription: One day of one campaign.\nproperties:\n  day: {{ type: string, key: true }}\n  campaign: {{ type: string, key: true }}\n  spend: number\ninstances:\n{}", rows);
        let ours = day("  - { day: 2026-12-01, campaign: brand, spend: 5 }\n");
        assert_eq!(of(&ours, &day("  - { day: 2026-12-01, campaign: shop, spend: 7 }\n")), Vec::<String>::new());
        assert_eq!(of(&ours, &day("  - { day: 2026-12-01, campaign: Brand, spend: 7 }\n")), ["both have a row 2026-12-01, brand"]);
    }

    /// A key only some may see there: a guess at one is never told right or wrong (security re-check, R2).
    #[test]
    fn a_private_key_there_answers_no_guess() {
        let hidden = |id: &str| there("", "").replace("key: true }", "key: true, private: true }").replace("a1", id);
        let ask = |id: &str| say(&[TOP, ("types/note.yaml", &note("", "", ""))], &[TOP, ("types/note.yaml", &hidden(id))], false);
        assert_eq!(ask("g1"), ask("z9"));
        assert_eq!(ask("g1"), ["`note_id` has no field there you can fill"]);
        let personal = |rows: &str| there("", "").replace("key: true }", "key: true, sensitivity: personal }").replace("  - { note_id: a1, text: Weekly numbers please }\n", rows);
        let two = "  - { note_id: x1, text: a }\n  - { note_id: x2, text: b }\n";
        assert_eq!(of(&personal(two), &personal(two)), ["a row here has the same key as one there"], "and never how many");
    }

    /// What a number or a date counts is said by its description alone (ontology re-check, Should 5).
    #[test]
    fn a_number_described_another_way_is_another_number() {
        let fee = |says: &str| format!("  fee: {{ type: number, description: {} }}\n", says);
        for (here, other, why) in [
            (fee("Monthly fee in US dollars"), fee("Yearly fee in thousands of euros"), Some("`fee` is described as \u{201c}Monthly fee in US dollars\u{201d} here and \u{201c}Yearly fee in thousands of euros\u{201d} there")),
            (fee("Monthly fee"), "  fee: number\n".into(), Some("`fee` is described as \u{201c}Monthly fee\u{201d} here and nothing there")),
            ("  fee: number\n".into(), fee("Yearly fee"), Some("`fee` is described as nothing here and \u{201c}Yearly fee\u{201d} there")),
            (fee("Monthly fee"), fee("monthly  fee."), None),
        ] {
            assert_eq!(of(&note(&here, ", fee: 5", ""), &there(&other, "")), why.map(String::from).into_iter().collect::<Vec<_>>());
        }
        assert_eq!(of(&note("  tone: { type: string, description: How they sound. }\n", ", tone: glad", ""), &there("  tone: { type: string, description: Their mood. }\n", "")), Vec::<String>::new(), "a text says it itself");
    }

    #[test]
    fn a_refusal_names_a_few_things_and_counts_the_rest() {
        let list: Vec<Differ> = (1..=6).map(|n| Differ { field: String::new(), why: format!("thing {}", n) }).collect();
        assert_eq!(refusal("client-globex", "acme-internal", "CallNote", &list), "client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: thing 1; thing 2; thing 3; thing 4; and 2 more.");
        assert_eq!(refusal("client-globex", "acme-internal", "CallNote", &list[..1]), "client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: thing 1.");
    }
}
