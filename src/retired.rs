#![allow(dead_code)] // wired by build step 10

//! `retired:` (format 5 spec, D6): a definition replaced by another, kept so old reports still
//! read. This module reads it on the eight kinds that take it, finds what doesn't add up (W163),
//! and gives the words `describe`, a check's note and a list show. It never changes a verdict.
//!
//! ```yaml
//! metric: gross_revenue
//! retired:
//!   since: 2026-11-03
//!   use: net_revenue
//!   reason: Gross counted refunded orders.
//! ```

use crate::ontology::{Ontology, Relationship};
use crate::schema::{ActionDef, FunctionDef, GlossaryTerm, MetricDef, Property, PropertySpec, RelationshipInline, RelationshipStandalone, Retired, SourceDef, TypeDef};

/// A definition that may say `retired:`: an entity, a field, a link, a metric, a word, an action,
/// a function or a source. Never a guardrail: a rule runs or it doesn't, and a skip says which,
/// with its reason.
pub trait Retirable {
    /// Its `retired:`, when it says one.
    fn retired(&self) -> Option<&Retired>;
}

macro_rules! retirable {
    ($($t:ty),*) => {
        $(impl Retirable for $t {
            fn retired(&self) -> Option<&Retired> {
                self.retired.as_ref()
            }
        })*
    };
}

retirable!(TypeDef, Property, RelationshipInline, RelationshipStandalone, MetricDef, GlossaryTerm, ActionDef, FunctionDef, SourceDef);

impl Retirable for PropertySpec {
    fn retired(&self) -> Option<&Retired> {
        match self {
            PropertySpec::Full(p) => p.retired.as_ref(),
            PropertySpec::Short(_) => None,
        }
    }
}

/// A link's own `retired:`, inline or in a file of its own.
pub fn of_link<'a>(ont: &'a Ontology, r: &'a Relationship) -> Option<&'a Retired> {
    let _ = ont;
    r.retired.as_ref()
}

/// What retires a link: its own `retired:`, or its entity's.
fn link_retired<'a>(ont: &'a Ontology, r: &'a Relationship) -> Option<&'a Retired> {
    of_link(ont, r).or_else(|| ont.types.get(&r.from).and_then(|t| t.retired.as_ref()))
}

/// What retires a field: its own `retired:`, or its entity's.
fn field_retired<'a>(t: &'a TypeDef, field: &str) -> Option<&'a Retired> {
    t.properties.get(field).and_then(|p| p.retired()).or(t.retired.as_ref())
}

/// The guardrail's sentence for a `retired:` written on one, for the loader to give in place of
/// "unknown field".
pub fn on_a_guardrail(id: &str) -> String {
    format!("guardrail {} can't be retired: a rule runs or it doesn't. Skip it on an action, with the reason, or delete it.", id)
}

/// The kinds of definition that take `retired:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Entity,
    Field,
    Link,
    Metric,
    Word,
    Action,
    Function,
    Source,
}

impl What {
    /// `entity`, `field`, `link`, `metric`, `word`, `action`, `function` or `source`.
    pub fn word(self) -> &'static str {
        match self {
            What::Entity => "entity",
            What::Field => "field",
            What::Link => "link",
            What::Metric => "metric",
            What::Word => "word",
            What::Action => "action",
            What::Function => "function",
            What::Source => "source",
        }
    }

    /// The kind `validate` attaches a warning to: a field's and a link's is their entity, a word's
    /// is `term`.
    pub fn subject(self) -> &'static str {
        match self {
            What::Entity | What::Field | What::Link => "entity",
            What::Word => "term",
            other => other.word(),
        }
    }

    /// The kind with its article: "an entity", "a metric".
    fn with_article(self) -> String {
        let w = self.word();
        format!("{} {}", if matches!(self, What::Entity | What::Action) { "an" } else { "a" }, w)
    }
}

/// One retired definition in a space.
#[derive(Debug, Clone, PartialEq)]
pub struct Retiree<'a> {
    pub what: What,
    /// Its name: `Vendor`, `Supplier.fax`, `Supplier.old_supplies`, `gross_revenue`, `takings`.
    pub name: String,
    /// What `validate` attaches a warning about it to: the entity for a field or a link, else its
    /// own name.
    pub subject: String,
    pub file: String,
    pub retired: &'a Retired,
}

/// Every retired definition in the space: entities and their fields, links, metrics, words,
/// actions, functions and sources, in that order.
pub fn all(ont: &Ontology) -> Vec<Retiree<'_>> {
    let mut out = Vec::new();
    for t in ont.types.values() {
        if let Some(r) = t.retired() {
            out.push(Retiree { what: What::Entity, name: t.name.clone(), subject: t.name.clone(), file: t.file.clone(), retired: r });
        }
        for (f, p) in t.local_properties() {
            if let Some(r) = p.retired() {
                out.push(Retiree { what: What::Field, name: format!("{}.{}", t.name, f), subject: t.name.clone(), file: t.file.clone(), retired: r });
            }
        }
    }
    for l in &ont.relationships {
        if let Some(r) = of_link(ont, l) {
            out.push(Retiree { what: What::Link, name: l.qualified(), subject: l.from.clone(), file: l.file.clone(), retired: r });
        }
    }
    for m in ont.metrics.values() {
        if let Some(r) = m.retired() {
            out.push(Retiree { what: What::Metric, name: m.name.clone(), subject: m.name.clone(), file: m.file.clone(), retired: r });
        }
    }
    for g in &ont.glossary {
        if let Some(r) = g.retired() {
            out.push(Retiree { what: What::Word, name: g.term.clone(), subject: g.term.clone(), file: g.file_or_default().to_string(), retired: r });
        }
    }
    for a in ont.actions.values() {
        if let Some(r) = a.retired() {
            out.push(Retiree { what: What::Action, name: a.name.clone(), subject: a.name.clone(), file: a.file.clone(), retired: r });
        }
    }
    for f in ont.functions.values() {
        if let Some(r) = f.retired() {
            out.push(Retiree { what: What::Function, name: f.name.clone(), subject: f.name.clone(), file: f.file.clone(), retired: r });
        }
    }
    for s in ont.sources.values() {
        if let Some(r) = s.retired() {
            out.push(Retiree { what: What::Source, name: s.connection.clone(), subject: s.connection.clone(), file: s.file.clone(), retired: r });
        }
    }
    out
}

/// A definition a name resolves to, with what retires it (for a field or a link, its own
/// `retired:` or its entity's).
struct Target<'a> {
    what: What,
    name: String,
    retired: Option<&'a Retired>,
}

fn entity<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    ont.type_(name.trim()).map(|t| Target { what: What::Entity, name: t.name.clone(), retired: t.retired.as_ref() })
}

/// A link by `Entity.link`, or by its name: first among the links of `from` (its own and its
/// parents'), then anywhere. Of several of one name, a link that isn't retired.
fn link<'a>(ont: &'a Ontology, name: &str, from: Option<&str>) -> Option<Target<'a>> {
    let name = name.trim();
    let mut rels: Vec<&Relationship> = match from.filter(|_| !name.contains('.')) {
        Some(f) => ont.outgoing(f).into_iter().filter(|r| r.name.eq_ignore_ascii_case(name)).collect(),
        None => Vec::new(),
    };
    if rels.is_empty() {
        rels = ont.relationship(name);
    }
    let r = match rels.iter().find(|r| link_retired(ont, r).is_none()) {
        Some(r) => r,
        None => rels.first()?,
    };
    Some(Target { what: What::Link, name: r.qualified(), retired: link_retired(ont, r) })
}

/// A field by `Entity.field`, or by its name on the entity `on`.
fn field<'a>(ont: &'a Ontology, name: &str, on: Option<&str>) -> Option<Target<'a>> {
    let (owner, f) = match name.trim().split_once('.') {
        Some((e, f)) => (e, f),
        None => (on?, name.trim()),
    };
    let t = ont.type_(owner)?;
    let key = t.properties.keys().find(|k| k.eq_ignore_ascii_case(f))?;
    Some(Target { what: What::Field, name: format!("{}.{}", t.name, key), retired: field_retired(t, key) })
}

/// A metric by name; a `[variant]` after it names the metric.
fn metric<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    let n = name.split_once('[').map_or(name, |(m, _)| m).trim();
    let m = ont.metrics.get(n).or_else(|| ont.metrics.values().find(|m| m.name.eq_ignore_ascii_case(n)))?;
    Some(Target { what: What::Metric, name: m.name.clone(), retired: m.retired.as_ref() })
}

fn word<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    let g = ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name.trim()))?;
    Some(Target { what: What::Word, name: g.term.clone(), retired: g.retired.as_ref() })
}

fn action<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    ont.action(name.trim()).map(|a| Target { what: What::Action, name: a.name.clone(), retired: a.retired.as_ref() })
}

fn function<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    let n = name.trim();
    let f = ont.functions.get(n).or_else(|| ont.functions.values().find(|f| f.name.eq_ignore_ascii_case(n)))?;
    Some(Target { what: What::Function, name: f.name.clone(), retired: f.retired.as_ref() })
}

fn source<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let s = ont.sources.get(n).or_else(|| ont.sources.values().find(|s| s.connection.eq_ignore_ascii_case(n)))?;
    Some(Target { what: What::Source, name: s.connection.clone(), retired: s.retired.as_ref() })
}

/// Whatever a name names, in the order `Ontology::kind_of` asks, then a field (`Entity.field`)
/// and a word.
fn any<'a>(ont: &'a Ontology, name: &str) -> Option<Target<'a>> {
    entity(ont, name)
        .or_else(|| link(ont, name, None))
        .or_else(|| action(ont, name))
        .or_else(|| source(ont, name))
        .or_else(|| metric(ont, name))
        .or_else(|| function(ont, name))
        .or_else(|| field(ont, name, None))
        .or_else(|| word(ont, name))
}

/// Whether the definition a decision row opens (`on`, `open`, as `decisions::Row` has them) is a stub a move left
/// behind (`use: b:entity:X`): its questions went with it, so none of them is still to settle here.
pub fn moved_away(ont: &Ontology, on: &str, open: &str) -> bool {
    let t = match on {
        "metric" | "variant" => metric(ont, open),
        "word" => word(ont, open),
        "action" | "skip" => action(ont, open),
        "function" => function(ont, open),
        "guardrail" | "source" => None,
        _ => entity(ont, open),
    };
    gone(t).and_then(elsewhere).is_some()
}

/// One W163: the file, what it is about (as `validate` names a subject) and the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub file: String,
    /// `entity` (for a field or a link too), `metric`, `term`, `action`, `function`, `source` or
    /// `guardrail`.
    pub kind: &'static str,
    pub name: String,
    pub message: String,
}

/// W163: `retired:` that doesn't add up. A `use:` that names nothing, names something retired, or
/// names the definition itself; and a definition that isn't retired still pointing at one that
/// is: a link's `to`, an entity's `extends`, an action's input entity and its `does:`, a word's
/// `means`, a guardrail's `applies_to`, a metric's `derived` parts, and the `connection` of a
/// binding (with its sample and copies), a link's table, a metric and a variant. A field or a link
/// of a retired entity is retired with it.
pub fn w163(ont: &Ontology) -> Vec<Warning> {
    let mut out: Vec<Warning> = all(ont)
        .iter()
        .filter_map(|r| use_problem(ont, r).map(|message| Warning { file: r.file.clone(), kind: r.what.subject(), name: r.subject.clone(), message }))
        .collect();
    pointers(ont, &mut out);
    out
}

/// What is wrong with a retired definition's `use:`, in words.
fn use_problem(ont: &Ontology, r: &Retiree) -> Option<String> {
    let wanted = successor(r.retired)?;
    // a definition moved to another space of the workspace leaves a stub that names its new home there, the way a
    // rule names another space's definition (`globex-eu:entity:Order`): taken as written, never read from there
    if wanted.contains(':') && crate::rules::parse_ref(wanted).is_some() {
        return None;
    }
    let head = format!("`use: {}` on retired {} {}", wanted, r.what.word(), r.name);
    let found = match r.what {
        What::Entity => entity(ont, wanted),
        What::Field => field(ont, wanted, Some(&r.subject)).or_else(|| link(ont, wanted, Some(&r.subject))),
        What::Link => link(ont, wanted, Some(&r.subject)).or_else(|| field(ont, wanted, Some(&r.subject))),
        What::Metric => metric(ont, wanted),
        What::Word => word(ont, wanted),
        What::Action => action(ont, wanted),
        What::Function => function(ont, wanted),
        What::Source => source(ont, wanted),
    };
    let Some(t) = found else {
        return Some(match any(ont, wanted) {
            Some(other) => format!("{} names {}, not {}.", head, other.what.with_article(), r.what.with_article()),
            None => format!("{} names nothing.", head),
        });
    };
    if t.what == r.what && t.name.eq_ignore_ascii_case(&r.name) {
        return Some(format!("{} names itself.", head));
    }
    let gone = t.retired?;
    Some(format!("{} names {}, which {}{}", head, t.name, was_retired(gone), point_at(gone, &r.name)))
}

/// What retires the definition a name resolved to, when it names one that is retired.
fn gone(t: Option<Target<'_>>) -> Option<&Retired> {
    t.and_then(|t| t.retired)
}

/// Each definition that isn't retired and still points at one that is.
fn pointers(ont: &Ontology, out: &mut Vec<Warning>) {
    let mut warn = |file: &str, kind: &'static str, name: &str, lead: String, gone: &Retired| {
        // moved to another space (`use: b:entity:X`): a change this space can make, never a pointer format 5 can't hold
        let message = match elsewhere(gone) {
            Some((space, moved)) => format!("{}, retired{} when {} moved to {}: move this {} to {} too, or remove it.", lead, when(gone, false).map(|w| format!(" {}", w)).unwrap_or_default(), moved, space, lead.split(' ').next().unwrap_or("definition"), space),
            None => format!("{}, which {}{}", lead, was_retired(gone), point_at(gone, "")),
        };
        out.push(Warning { file: file.to_string(), kind, name: name.to_string(), message });
    };
    for l in ont.relationships.iter().filter(|l| link_retired(ont, l).is_none()) {
        if let Some(g) = gone(entity(ont, &l.to)) {
            warn(&l.file, "entity", &l.from, format!("link {} goes to {}", l.qualified(), l.to), g);
        }
        let table = l.source.as_ref().map_or("", |s| s.connection.as_str());
        if let Some(g) = gone(source(ont, table)) {
            warn(&l.file, "entity", &l.from, format!("link {} reads source {}", l.qualified(), table), g);
        }
    }
    for t in ont.types.values().filter(|t| t.retired.is_none()) {
        for parent in t.extends.as_ref().map(|e| e.all()).unwrap_or_default() {
            if let Some(g) = gone(entity(ont, &parent)) {
                warn(&t.file, "entity", &t.name, format!("entity {} extends {}", t.name, parent), g);
            }
        }
        let mut bindings: Vec<(String, &str)> = Vec::new();
        if let Some(b) = &t.source {
            bindings.push((format!("entity {} is bound to source", t.name), &b.connection));
        }
        if let Some(b) = &t.sample {
            bindings.push((format!("entity {}'s sample reads source", t.name), &b.connection));
        }
        for (i, c) in t.copies.iter().enumerate() {
            bindings.push((format!("entity {}'s copy {} reads source", t.name, i + 1), &c.connection));
        }
        for (lead, connection) in bindings {
            if let Some(g) = gone(source(ont, connection)) {
                warn(&t.file, "entity", &t.name, format!("{} {}", lead, connection), g);
            }
        }
    }
    for a in ont.actions.values().filter(|a| a.retired.is_none()) {
        for (input, e) in a.input_entities() {
            if let Some(g) = gone(entity(ont, &e)) {
                warn(&a.file, "action", &a.name, format!("action {}'s input {} takes {}", a.name, input, e), g);
            }
        }
        let mut named: Vec<String> = Vec::new();
        for step in a.does_steps().unwrap_or_default() {
            if named.contains(&step.function) {
                continue;
            }
            if let Some(g) = gone(function(ont, &step.function)) {
                warn(&a.file, "action", &a.name, format!("action {} does {}", a.name, step.function), g);
            }
            named.push(step.function);
        }
    }
    for g in ont.glossary.iter().filter(|g| g.retired.is_none()) {
        if let Some(r) = gone(any(ont, &g.means)) {
            warn(g.file_or_default(), "term", &g.term, format!("word {} means {}", g.term, g.means), r);
        }
    }
    for c in ont.constraints.values() {
        let on = entity(ont, &c.applies_to).or_else(|| link(ont, &c.applies_to, None)).or_else(|| action(ont, &c.applies_to));
        if let Some(g) = gone(on) {
            warn(&c.file, "guardrail", &c.id, format!("guardrail {} applies to {}", c.id, c.applies_to), g);
        }
    }
    for m in ont.metrics.values().filter(|m| m.retired.is_none()) {
        let variant = |v: &crate::schema::MetricVariant| format!("metric {} [{}]", m.name, v.name.clone().unwrap_or_else(|| v.when.clone()));
        let mut derived: Vec<(String, &crate::schema::DerivedSpec)> = m.derived.iter().map(|d| (format!("metric {}", m.name), d)).collect();
        derived.extend(m.variants.iter().filter_map(|v| v.derived.as_ref().map(|d| (variant(v), d))));
        for (what, d) in derived {
            for part in &d.from {
                if let Some(g) = gone(metric(ont, part)) {
                    warn(&m.file, "metric", &m.name, format!("{} is derived from {}", what, part.trim()), g);
                }
            }
        }
        let mut reads: Vec<(String, &str)> = m.source.iter().map(|s| (format!("metric {}", m.name), s.connection.as_str())).collect();
        reads.extend(m.variants.iter().map(|v| (variant(v), v.source.connection.as_str())));
        for (what, connection) in reads.into_iter().filter(|(_, c)| !c.trim().is_empty()) {
            if let Some(g) = gone(source(ont, connection)) {
                warn(&m.file, "metric", &m.name, format!("{} reads source {}", what, connection), g);
            }
        }
    }
}

/// A successor in another space, `b:entity:X` (a move, specs/2026-12-18-changing-spaces-on-your-branch.md): the space
/// and the name.
fn elsewhere(r: &Retired) -> Option<(String, String)> {
    let mut parts = successor(r)?.splitn(3, ':');
    let (space, kind, name) = (parts.next()?.trim(), parts.next()?.trim(), parts.next()?.trim());
    (!space.is_empty() && !kind.is_empty() && !name.is_empty()).then(|| (space.to_string(), name.to_string()))
}

/// `use:` as written, when it names something.
fn successor(r: &Retired) -> Option<&str> {
    r.successor.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// `since` read as a date (`2026-11-03`), when it is one.
fn day(r: &Retired) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(r.since.trim(), "%Y-%m-%d").ok()
}

/// `since` as the words show it: a date as `3 Nov 2026`, anything else as written.
pub fn since_words(r: &Retired) -> String {
    match day(r) {
        Some(d) => d.format("%-d %b %Y").to_string(),
        None => r.since.trim().to_string(),
    }
}

/// When it was retired, after the word "retired": "on 3 Nov 2026" (or "on 3 Nov", `short`) for a
/// date, "since Q3 2026" for anything else; nothing when `since` is empty.
fn when(r: &Retired, short: bool) -> Option<String> {
    let since = r.since.trim();
    if since.is_empty() {
        return None;
    }
    Some(match day(r) {
        Some(d) => format!("on {}", d.format(if short { "%-d %b" } else { "%-d %b %Y" })),
        None => format!("since {}", since),
    })
}

/// "was retired on 3 Nov 2026", or "has been retired since Q3 2026" when `since` is no date.
fn was_retired(r: &Retired) -> String {
    match (when(r, false), day(r)) {
        (Some(w), Some(_)) => format!("was retired {}", w),
        (Some(w), None) => format!("has been retired {}", w),
        (None, _) => "was retired".into(),
    }
}

/// The end of a W163 sentence: ": point it at net_revenue." when the retired one names a
/// successor (other than `not`), else a full stop.
fn point_at(r: &Retired, not: &str) -> String {
    match successor(r).filter(|s| !s.eq_ignore_ascii_case(not)) {
        Some(s) => format!(": point it at {}.", s),
        None => ".".into(),
    }
}

/// What `describe` says first about a retired definition: "RETIRED on 3 Nov 2026. Use
/// net_revenue." and, when it gives a reason, "Why: Gross counted refunded orders."
pub fn describe_lines(r: &Retired) -> Vec<String> {
    let mut first = "RETIRED".to_string();
    if let Some(w) = when(r, false) {
        first.push(' ');
        first.push_str(&w);
    }
    first.push('.');
    if let Some(s) = successor(r) {
        first.push_str(&format!(" Use {}.", s));
    }
    let mut out = vec![first];
    if let Some(why) = r.reason.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
        let stop = if why.ends_with(['.', '!', '?']) { "" } else { "." };
        out.push(format!("Why: {}{}", why, stop));
    }
    out
}

/// The note on a check of a retired action: "retired on 3 Nov; use issue_refund". The verdict is
/// what it would be anyway.
pub fn check_note(r: &Retired) -> String {
    let mut note = "retired".to_string();
    if let Some(w) = when(r, true) {
        note.push(' ');
        note.push_str(&w);
    }
    if let Some(s) = successor(r) {
        note.push_str(&format!("; use {}", s));
    }
    note
}

/// The short tag `list` and `search` show beside a retired definition: "retired, use net_revenue",
/// or "retired".
pub fn tag(r: &Retired) -> String {
    match successor(r) {
        Some(s) => format!("retired, use {}", s),
        None => "retired".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_still_names_a_definition_moved_to_another_space_is_told_a_change_it_can_make() {
        let dir = std::env::temp_dir().join(format!("lorefile-retired-pointer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: a\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/x.yaml"), "entity: X\ndescription: One sale.\nretired:\n  since: 2026-12-15\n  use: b:entity:X\n  reason: Moved to b.\nproperties:\n  x_id: { type: string, key: true }\ndecided:\n  - id: x-q\n    by: Space owner\n    statement: \"Is an X one thing or two?\"\n    status: open\n").unwrap();
        std::fs::write(dir.join("types/y.yaml"), "entity: Y\ndescription: A refund.\nproperties:\n  y_id: { type: string, key: true }\n  x_id: { type: string }\nrelationships:\n  of_x: { to: X, via: x_id }\n").unwrap();
        let ont = Ontology::from_raw(crate::loader::load(&dir).unwrap());
        let said: Vec<String> = w163(&ont).iter().map(|w| w.message.clone()).collect();
        assert!(said.iter().any(|m| m.contains("X moved to b: move this link to b too, or remove it")), "{:?}", said);
        assert!(!said.iter().any(|m| m.contains("point it at b:")), "never a change format 5 can't hold: {:?}", said);
        // a retired definition's questions are no longer to settle
        assert!(crate::decisions::to_settle(&ont).iter().all(|r| !r.statement.contains("one thing or two")), "{:?}", crate::decisions::to_settle(&ont).iter().map(|r| r.statement.clone()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stub_may_name_its_new_home_in_another_space() {
        let dir = std::env::temp_dir().join(format!("lorefile-retired-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: client-globex\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One order.\nretired:\n  since: 2026-12-15\n  use: globex-eu:entity:Order\n  reason: Moved to globex-eu.\nproperties:\n  order_id: { type: string, key: true }\n").unwrap();
        let ont = Ontology::from_raw(crate::loader::load(&dir).unwrap());
        assert!(w163(&ont).is_empty(), "{:?}", w163(&ont).iter().map(|w| w.message.clone()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn space(tag: &str, files: &[(&str, &str)]) -> Ontology {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-retired-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
        assert!(ont.load_problems.is_empty(), "{:?}", ont.load_problems);
        ont
    }

    fn messages(ont: &Ontology) -> Vec<String> {
        w163(ont).into_iter().map(|w| w.message).collect()
    }

    const MANIFEST: (&str, &str) = ("ontology.yaml", "name: shop\nformat: 5\n");
    const SOURCES: (&str, &str) = ("sources/all.yaml", "sources:\n  - { connection: wh, kind: postgres, description: The warehouse. }\n  - { connection: old_wh, kind: postgres, description: The old warehouse., retired: { since: 2026-11-03, use: wh, reason: Moved to the new warehouse. } }\n");

    #[test]
    fn retired_is_read_on_each_of_the_eight_kinds() {
        let ont = space(
            "kinds",
            &[
                MANIFEST,
                SOURCES,
                ("types/supplier.yaml", "entity: Supplier\ndescription: A firm we buy from.\nproperties:\n  supplier_id: { type: string, key: true }\n  email: { type: string }\n  fax: { type: string, retired: { since: 2026-11-03, use: email, reason: Nobody sends faxes. } }\nrelationships:\n  supplies: { to: Supplier, cardinality: one-to-many }\n  old_supplies: { to: Supplier, cardinality: many-to-many, retired: { since: 2026-10-01, use: supplies } }\n"),
                ("types/vendor.yaml", "entity: Vendor\ndescription: The old word.\nretired: { since: 2026-11-03, use: Supplier }\nproperties:\n  vendor_id: { type: string, key: true }\n"),
                ("metrics/money.yaml", "metrics:\n  - metric: net_revenue\n    source: { connection: wh, table: orders, measure: sum(net) }\n  - metric: gross_revenue\n    retired: { since: 2026-11-03, use: net_revenue, reason: Gross counted refunded orders. }\n    source: { connection: wh, table: orders, measure: sum(total) }\n"),
                ("glossary.yaml", "terms:\n  - { term: turnover, means: net_revenue }\n  - { term: takings, means: net_revenue, retired: { since: 2026-11-03, use: turnover } }\n"),
                ("functions/refunds.yaml", "functions:\n  - function: send_refund\n    description: Pay it.\n  - function: send_refund_v1\n    description: Pay it the old way.\n    retired: { since: 2026-11-03, use: send_refund }\n"),
                ("actions/refund.yaml", "actions:\n  - action: issue_refund\n    description: Refund.\n  - action: refund_order\n    description: Refund, the old way.\n    retired: { since: 2026-11-03, use: issue_refund }\n"),
            ],
        );
        let found: Vec<(What, String, String)> = all(&ont).into_iter().map(|r| (r.what, r.name, r.subject)).collect();
        let want = [
            (What::Entity, "Vendor", "Vendor"),
            (What::Field, "Supplier.fax", "Supplier"),
            (What::Link, "Supplier.old_supplies", "Supplier"),
            (What::Metric, "gross_revenue", "gross_revenue"),
            (What::Word, "takings", "takings"),
            (What::Action, "refund_order", "refund_order"),
            (What::Function, "send_refund_v1", "send_refund_v1"),
            (What::Source, "old_wh", "old_wh"),
        ];
        assert_eq!(found.len(), want.len(), "{:?}", found);
        for w in want {
            assert!(found.contains(&(w.0, w.1.to_string(), w.2.to_string())), "{:?} in {:?}", w, found);
        }
        // every successor exists and is not retired, and nothing points at a retired one
        assert_eq!(messages(&ont), Vec::<String>::new());
        assert_eq!(ont.metrics["gross_revenue"].retired().and_then(|r| r.successor.clone()).as_deref(), Some("net_revenue"));
    }

    #[test]
    fn use_naming_nothing_something_retired_or_itself() {
        let ont = space(
            "use",
            &[
                MANIFEST,
                SOURCES,
                ("types/supplier.yaml", "entity: Supplier\ndescription: A firm we buy from.\nproperties:\n  supplier_id: { type: string, key: true }\n  email: { type: string }\n  fax: { type: string, retired: { since: 2026-11-03, use: email } }\n  telex: { type: string, retired: { since: 2026-11-03, use: pager } }\n  phone: { type: string, retired: { since: 2026-11-03, use: Supplier.phone } }\n"),
                ("metrics/money.yaml", "metrics:\n  - metric: gross_revenue\n    retired: { since: 2026-11-03, use: net_revenue }\n    source: { connection: wh, table: orders, measure: sum(total) }\n  - metric: tax_v0\n    retired: { since: 2026-09-01, use: tax_v1 }\n    source: { connection: wh, table: tax, measure: sum(v0) }\n  - metric: tax_v1\n    retired: { since: 2026-10-01, use: tax_v2 }\n    source: { connection: wh, table: tax, measure: sum(v1) }\n  - metric: tax_v2\n    source: { connection: wh, table: tax, measure: sum(v2) }\n  - metric: fees\n    retired: { since: 2026-11-03, use: Supplier }\n    source: { connection: wh, table: fees, measure: sum(fee) }\n  - metric: selfish\n    retired: { since: Q3 2026, use: selfish }\n    source: { connection: wh, table: x, measure: count(*) }\n"),
                ("glossary.yaml", "terms:\n  - { term: takings, means: tax_v2, retired: { since: 2026-11-03, use: turnover } }\n"),
            ],
        );
        let mut got = messages(&ont);
        got.sort();
        let mut want = vec![
            "`use: net_revenue` on retired metric gross_revenue names nothing.",
            "`use: tax_v1` on retired metric tax_v0 names tax_v1, which was retired on 1 Oct 2026: point it at tax_v2.",
            "`use: Supplier` on retired metric fees names an entity, not a metric.",
            "`use: selfish` on retired metric selfish names itself.",
            "`use: pager` on retired field Supplier.telex names nothing.",
            "`use: Supplier.phone` on retired field Supplier.phone names itself.",
            "`use: turnover` on retired word takings names nothing.",
        ];
        want.sort();
        assert_eq!(got, want);
        let w = w163(&ont);
        let telex = w.iter().find(|w| w.message.contains("telex")).unwrap();
        assert_eq!((telex.kind, telex.name.as_str(), telex.file.as_str()), ("entity", "Supplier", "types/supplier.yaml"), "a field's warning is on its entity");
        let word = w.iter().find(|w| w.message.contains("takings")).unwrap();
        assert_eq!((word.kind, word.name.as_str(), word.file.as_str()), ("term", "takings", "glossary.yaml"));
    }

    /// One space with a retired entity, function, action, metric and source, and something that
    /// isn't retired pointing at each in every way W163 knows.
    const POINTERS: [(&str, &str); 10] = [
        MANIFEST,
        SOURCES,
        ("types/supplier.yaml", "entity: Supplier\ndescription: A firm we buy from.\nproperties:\n  supplier_id: { type: string, key: true }\n"),
        ("types/vendor.yaml", "entity: Vendor\ndescription: The old word.\nretired: { since: 2026-11-03, use: Supplier }\nproperties:\n  vendor_id: { type: string, key: true }\n"),
        ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true }\nrelationships:\n  vendor: { to: Vendor, cardinality: many-to-one }\n  lines: { to: Supplier, cardinality: many-to-many, source: { connection: old_wh, table: order_lines, from_key: order_id, to_key: supplier_id } }\nsource: { connection: old_wh, table: orders, key: order_id }\nsample: { connection: old_wh, table: orders_sample, key: order_id }\n"),
        ("types/local_vendor.yaml", "entity: LocalVendor\ndescription: A vendor nearby.\nextends: Vendor\n"),
        ("functions/refunds.yaml", "functions:\n  - function: send_refund\n    description: Pay it.\n  - function: send_refund_v1\n    description: Pay it the old way.\n    retired: { since: 2026-11-03, use: send_refund }\n"),
        ("actions/actions.yaml", "actions:\n  - action: pay_vendor\n    description: Pay a vendor.\n    inputs: { vendor: Vendor }\n  - action: issue_refund\n    description: Refund an order.\n    inputs: { order: Order }\n    does: send_refund_v1\n  - action: refund_v1\n    description: Refund, the old way.\n    retired: { since: 2026-11-03, use: issue_refund }\n    inputs: { order: Order }\n"),
        ("constraints/rules.yaml", "constraints:\n  - { id: OR-007, name: Small refunds only, applies_to: refund_v1, rule: \"true\" }\n"),
        ("metrics/money.yaml", "metrics:\n  - metric: gross_revenue\n    retired: { since: 2026-11-03, use: net_revenue }\n    source: { connection: wh, table: orders, measure: sum(total) }\n  - metric: net_revenue\n    source: { connection: old_wh, table: orders, measure: sum(net) }\n  - metric: margin\n    derived: { from: [gross_revenue, net_revenue], op: subtract }\n  - metric: by_channel\n    variants:\n      - when: channel == \"web\"\n        source: { connection: old_wh, table: web, measure: count(*) }\n      - when: channel == \"shop\"\n        name: shop\n        derived: { from: [gross_revenue, net_revenue], op: add }\n"),
    ];

    #[test]
    fn each_kind_of_pointer_to_a_retired_definition() {
        let mut files = POINTERS.to_vec();
        files.push(("glossary.yaml", "terms:\n  - { term: takings, means: gross_revenue }\n"));
        let ont = space("pointers", &files);
        let got = messages(&ont);
        let want = [
            "link Order.vendor goes to Vendor, which was retired on 3 Nov 2026: point it at Supplier.",
            "link Order.lines reads source old_wh, which was retired on 3 Nov 2026: point it at wh.",
            "entity Order is bound to source old_wh, which was retired on 3 Nov 2026: point it at wh.",
            "entity Order's sample reads source old_wh, which was retired on 3 Nov 2026: point it at wh.",
            "entity LocalVendor extends Vendor, which was retired on 3 Nov 2026: point it at Supplier.",
            "action pay_vendor's input vendor takes Vendor, which was retired on 3 Nov 2026: point it at Supplier.",
            "action issue_refund does send_refund_v1, which was retired on 3 Nov 2026: point it at send_refund.",
            "word takings means gross_revenue, which was retired on 3 Nov 2026: point it at net_revenue.",
            "guardrail OR-007 applies to refund_v1, which was retired on 3 Nov 2026: point it at issue_refund.",
            "metric margin is derived from gross_revenue, which was retired on 3 Nov 2026: point it at net_revenue.",
            "metric by_channel [shop] is derived from gross_revenue, which was retired on 3 Nov 2026: point it at net_revenue.",
            "metric net_revenue reads source old_wh, which was retired on 3 Nov 2026: point it at wh.",
            "metric by_channel [channel == \"web\"] reads source old_wh, which was retired on 3 Nov 2026: point it at wh.",
        ];
        for w in want {
            assert!(got.contains(&w.to_string()), "missing: {}\nin {:#?}", w, got);
        }
        assert_eq!(got.len(), want.len(), "{:#?}", got);
        let w = w163(&ont);
        let on = |needle: &str| w.iter().find(|w| w.message.starts_with(needle)).map(|w| (w.kind, w.name.clone(), w.file.clone())).unwrap();
        assert_eq!(on("link Order.vendor"), ("entity", "Order".into(), "types/order.yaml".into()), "a link's warning is on its entity");
        assert_eq!(on("guardrail OR-007"), ("guardrail", "OR-007".into(), "constraints/rules.yaml".into()));
        assert_eq!(on("word takings"), ("term", "takings".into(), "glossary.yaml".into()));
        assert_eq!(on("metric margin"), ("metric", "margin".into(), "metrics/money.yaml".into()));
    }

    #[test]
    fn a_retired_definition_pointing_at_a_retired_one_is_no_warning() {
        let ont = space(
            "quiet",
            &[
                MANIFEST,
                SOURCES,
                ("types/supplier.yaml", "entity: Supplier\ndescription: A firm we buy from.\nproperties:\n  supplier_id: { type: string, key: true }\nrelationships:\n  old_vendor: { to: Vendor, cardinality: many-to-one, retired: { since: 2026-11-03 } }\n"),
                // a retired entity: its own links, binding and parent are retired with it
                ("types/vendor.yaml", "entity: Vendor\ndescription: The old word.\nretired: { since: 2026-11-03, use: Supplier }\nextends: Party\nproperties:\n  vendor_id: { type: string, key: true }\nrelationships:\n  parts: { to: OldPart, cardinality: one-to-many }\nsource: { connection: old_wh, table: vendors, key: vendor_id }\n"),
                ("types/party.yaml", "entity: Party\ndescription: Anyone.\nretired: { since: 2026-11-03 }\nproperties:\n  party_id: { type: string, key: true }\n"),
                ("types/old_part.yaml", "entity: OldPart\ndescription: A part.\nretired: { since: 2026-11-03 }\nproperties:\n  part_id: { type: string, key: true }\n"),
                ("functions/refunds.yaml", "function: send_refund_v1\ndescription: Pay it the old way.\nretired: { since: 2026-11-03 }\n"),
                ("actions/refund.yaml", "action: refund_v1\ndescription: Refund, the old way.\nretired: { since: 2026-11-03 }\ninputs: { vendor: Vendor }\ndoes: send_refund_v1\n"),
                ("metrics/money.yaml", "metrics:\n  - metric: gross_revenue\n    retired: { since: 2026-11-03 }\n    source: { connection: old_wh, table: orders, measure: sum(total) }\n  - metric: old_margin\n    retired: { since: 2026-11-03 }\n    derived: { from: [gross_revenue, gross_revenue], op: subtract }\n    variants:\n      - when: channel == \"web\"\n        source: { connection: old_wh, table: web, measure: count(*) }\n"),
                ("glossary.yaml", "terms:\n  - { term: takings, means: gross_revenue, retired: { since: 2026-11-03 } }\n"),
            ],
        );
        assert_eq!(messages(&ont), Vec::<String>::new());
    }

    fn retired(since: &str, successor: Option<&str>, reason: Option<&str>) -> Retired {
        Retired { since: since.into(), successor: successor.map(String::from), reason: reason.map(String::from) }
    }

    #[test]
    fn the_words_for_a_date() {
        let r = retired("2026-11-03", Some("net_revenue"), Some("Gross counted refunded orders."));
        assert_eq!(describe_lines(&r), vec!["RETIRED on 3 Nov 2026. Use net_revenue.", "Why: Gross counted refunded orders."]);
        assert_eq!(check_note(&retired("2026-11-03", Some("issue_refund"), None)), "retired on 3 Nov; use issue_refund");
        assert_eq!(tag(&r), "retired, use net_revenue");
        assert_eq!(since_words(&r), "3 Nov 2026");
        assert_eq!(was_retired(&r), "was retired on 3 Nov 2026");
        let plain = retired("2026-01-09", None, Some("Nobody sends faxes"));
        assert_eq!(describe_lines(&plain), vec!["RETIRED on 9 Jan 2026.", "Why: Nobody sends faxes."]);
        assert_eq!(check_note(&plain), "retired on 9 Jan");
        assert_eq!(tag(&plain), "retired");
    }

    #[test]
    fn the_words_for_a_since_that_is_no_date() {
        for since in ["Q3 2026", "the move to the new warehouse", "2026-13-01", "2026"] {
            let r = retired(since, Some("net_revenue"), None);
            assert_eq!(describe_lines(&r), vec![format!("RETIRED since {}. Use net_revenue.", since)]);
            assert_eq!(check_note(&r), format!("retired since {}; use net_revenue", since));
            assert_eq!(since_words(&r), since, "as written");
            assert_eq!(was_retired(&r), format!("has been retired since {}", since));
        }
        let none = retired("", None, None);
        assert_eq!(describe_lines(&none), vec!["RETIRED."]);
        assert_eq!(check_note(&none), "retired");
        assert_eq!(was_retired(&none), "was retired");
        assert_eq!(on_a_guardrail("OR-007"), "guardrail OR-007 can't be retired: a rule runs or it doesn't. Skip it on an action, with the reason, or delete it.");
    }

    #[test]
    fn since_written_as_a_bare_yaml_date_or_number_reads_as_written() {
        let ont = space(
            "since",
            &[
                MANIFEST,
                ("metrics/money.yaml", "metrics:\n  - metric: a\n    retired: { since: 2026-11-03 }\n    sql: select 1\n  - metric: b\n    retired: { since: 2026 }\n    sql: select 1\n  - metric: c\n    retired: { since: \"Q3 2026\" }\n    sql: select 1\n"),
            ],
        );
        let notes: Vec<String> = ["a", "b", "c"].iter().map(|m| check_note(ont.metrics[*m].retired().unwrap())).collect();
        assert_eq!(notes, vec!["retired on 3 Nov", "retired since 2026", "retired since Q3 2026"]);
    }
}
