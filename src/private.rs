//! Private definitions (format 5 spec, part B): the private set from `private: true`, the
//! `private/` folder and a `uses:` line, what follows a private definition, and what a shared file
//! needs from `private/` (E041). Filled by build step 5b; wired by step 9.
//!
//! Private changes what is shown, never what a check answers: nothing here runs a rule or changes
//! a verdict. It says which definitions are private, why, and whether a reader may see one.
#![allow(dead_code)] // wired by build step 9

use crate::loader::{self, Overrides};
use crate::ontology::{snake, Kind as OKind, Ontology, Relationship};
use crate::schema::{Constraint, Decision, PropertySpec, UseSpec, AREA_SEP};
use crate::validate::{Diag, Level, Subject};
use indexmap::IndexMap;
use serde_yaml::Value as Yaml;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The folder whose files never leave this computer: everything in it is private, with or without
/// the key, and Share never pushes it.
pub const FOLDER: &str = "private/";

/// What a reader who may not see a private definition reads in its place: an action's input, a
/// link's other end, a neighbour.
pub const PLACEHOLDER: &str = "(private)";

/// How deep `uses:` is followed to find what a private base brings (as `compose` follows it).
const MAX_DEPTH: usize = 4;

/// The kinds of definition that can be private (B3), with two that are parts of another: a field
/// (of an entity, a field set or a link) and one entry of `decided:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// An area (`Clients`) or a sub-area (`Clients / Billing`).
    Area,
    Entity,
    /// `Order.internal_note`; a field set's `validity.valid_from`; a link's `Order.refunds.reason`.
    Field,
    /// `Order.refunds`, named by the entity it starts at.
    Link,
    FieldSet,
    /// By its id: `CL-002`.
    Guardrail,
    Action,
    Metric,
    Function,
    /// By its connection: `shop_db`.
    Source,
    /// By its term, any case: `school run`.
    Word,
    /// One entry of a definition's `decided:`, named by `decision_name`.
    Decision,
}

impl Kind {
    pub const ALL: [Kind; 12] = [Kind::Area, Kind::Entity, Kind::Field, Kind::Link, Kind::FieldSet, Kind::Guardrail, Kind::Action, Kind::Metric, Kind::Function, Kind::Source, Kind::Word, Kind::Decision];

    /// The kind in the words a person reads: area, entity, field, link, field set, …
    pub fn word(self) -> &'static str {
        match self {
            Kind::Area => "area",
            Kind::Entity => "entity",
            Kind::Field => "field",
            Kind::Link => "link",
            Kind::FieldSet => "field set",
            Kind::Guardrail => "guardrail",
            Kind::Action => "action",
            Kind::Metric => "metric",
            Kind::Function => "function",
            Kind::Source => "source",
            Kind::Word => "word",
            Kind::Decision => "decision",
        }
    }

    /// A kind as an agent writes it (`set_private {kind, name}`): its word, a plural, `sub-area`,
    /// `field_set`, or `type`, `relationship`, `constraint`, `term` from older words.
    pub fn parse(s: &str) -> Option<Kind> {
        let w = s.trim().to_ascii_lowercase().replace(['_', '-'], " ");
        let one = match w.as_str() {
            "entities" => "entity",
            "properties" => "property",
            x => x.strip_suffix('s').unwrap_or(x),
        };
        match one {
            "area" | "sub area" | "subarea" | "domain" => Some(Kind::Area),
            "entity" | "type" => Some(Kind::Entity),
            "field" | "property" => Some(Kind::Field),
            "link" | "relationship" => Some(Kind::Link),
            "field set" | "fieldset" | "set" => Some(Kind::FieldSet),
            "guardrail" | "constraint" | "rule" => Some(Kind::Guardrail),
            "action" => Some(Kind::Action),
            "metric" => Some(Kind::Metric),
            "function" => Some(Kind::Function),
            "source" | "connection" => Some(Kind::Source),
            "word" | "term" => Some(Kind::Word),
            "decision" => Some(Kind::Decision),
            _ => None,
        }
    }

    /// The private kind of a search hit's kind; an owner is never private (it is a person).
    pub fn of_hit(k: OKind) -> Option<Kind> {
        match k {
            OKind::Type => Some(Kind::Entity),
            OKind::Relationship => Some(Kind::Link),
            OKind::Constraint => Some(Kind::Guardrail),
            OKind::Action => Some(Kind::Action),
            OKind::Source => Some(Kind::Source),
            OKind::Term => Some(Kind::Word),
            OKind::Metric => Some(Kind::Metric),
            OKind::Function => Some(Kind::Function),
            OKind::Area => Some(Kind::Area),
            OKind::FieldSet => Some(Kind::FieldSet),
            OKind::Owner => None,
        }
    }
}

/// One definition, by kind and name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
}

impl Item {
    pub fn new(kind: Kind, name: impl Into<String>) -> Item {
        Item { kind, name: name.into() }
    }

    /// How a message names it: `Client`, `Order.internal_note`, `word "school run"`, `action
    /// refund_order`, `sub-area Clients / Billing`, `decision 1 on Client`.
    pub fn words(&self) -> String {
        match self.kind {
            Kind::Entity | Kind::Field => self.name.clone(),
            Kind::Word => format!("word \"{}\"", self.name),
            Kind::Area if self.name.contains(AREA_SEP) => format!("sub-area {}", self.name),
            Kind::Decision => match self.name.rsplit_once(" #") {
                Some((on, n)) => format!("decision {} on {}", n, on),
                None => format!("decision {}", self.name),
            },
            k => format!("{} {}", k.word(), self.name),
        }
    }
}

/// The name of entry `n` (from 1) of a definition's `decided:`: `Client #1`, `action refund_order
/// #2`, `Order.internal_note #1`.
pub fn decision_name(owner_kind: Kind, owner: &str, n: usize) -> String {
    format!("{} #{}", Item::new(owner_kind, owner).words(), n)
}

/// Why a definition is private.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Its file is under `private/`: it stays on this computer.
    Folder,
    /// It came from a base whose `uses:` line says `private: true` (the base: `pack personal`).
    Base(String),
    /// It says `private: true` in a file that is shared: hidden, and still in the history.
    Key,
    /// It can't be shown without giving this one away (B3's table).
    With(Item),
}

/// One private definition: why, the file it is written in (`uses/<base>/…` for a base's), and the
/// definition it is part of, for a field, a decision or a sub-area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub why: Why,
    pub file: String,
    pub on: Option<Item>,
}

/// Everything private in a space, by kind and name, each with why. Worked out once from the
/// compiled space; `visible` answers from it.
#[derive(Debug, Clone, Default)]
pub struct PrivateSet {
    items: IndexMap<Item, Entry>,
    /// The private words, lower-cased: a word is asked for in any case.
    words: HashSet<String>,
}

impl PrivateSet {
    /// The private set of a compiled space.
    ///
    /// Until `ontology::Relationship` carries its link's `private:` (build step 9), a link's key is
    /// read from its entity's inline link, or from its own file on disk (`link_key_written`).
    pub fn of(ont: &Ontology) -> PrivateSet {
        Self::build(ont, None)
    }

    /// The private set, with each link's `private:` key given by `link_key`
    /// (`|r| r.private` once the compiled link carries it).
    pub fn with_link_keys(ont: &Ontology, link_key: &dyn Fn(&Relationship) -> bool) -> PrivateSet {
        Self::build(ont, Some(link_key))
    }

    /// Whether this definition is private: in the set, or a part (a field, a sub-area) of one that
    /// is. A word is matched in any case.
    pub fn is_private(&self, kind: Kind, name: &str) -> bool {
        let name = name.trim();
        match kind {
            Kind::Word => self.words.contains(&name.to_lowercase()),
            Kind::Field => self.has(kind, name) || name.rsplit_once('.').is_some_and(|(owner, _)| self.has(Kind::Entity, owner) || self.has(Kind::FieldSet, owner) || self.has(Kind::Link, owner)),
            Kind::Area => {
                let path = area_path(name);
                self.has(kind, &path) || path.split_once(AREA_SEP).is_some_and(|(top, _)| self.has(kind, top))
            }
            _ => self.has(kind, name),
        }
    }

    /// The one question every reader asks: may this definition be shown to a caller who may see
    /// private definitions (`include_private`) or not. An entity's binding, inline rows and
    /// waivers are shown with the entity and answer as it does.
    pub fn visible(&self, kind: Kind, name: &str, include_private: bool) -> bool {
        include_private || !self.is_private(kind, name)
    }

    /// Why a definition is private, and where it is written; `None` when it is not in the set
    /// (a field of a private field set or link answers through its owner).
    pub fn entry(&self, kind: Kind, name: &str) -> Option<&Entry> {
        let name = name.trim();
        if kind == Kind::Word {
            return self.items.iter().find(|(i, _)| i.kind == Kind::Word && i.name.eq_ignore_ascii_case(name)).map(|(_, e)| e);
        }
        let name = if kind == Kind::Area { area_path(name) } else { name.to_string() };
        self.items.get(&Item::new(kind, name))
    }

    /// Every private definition, in the order it was found.
    pub fn iter(&self) -> impl Iterator<Item = (&Item, &Entry)> {
        self.items.iter()
    }

    /// The private definitions of one kind, by name.
    pub fn names(&self, kind: Kind) -> Vec<&str> {
        self.items.keys().filter(|i| i.kind == kind).map(|i| i.name.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn has(&self, kind: Kind, name: &str) -> bool {
        self.items.contains_key(&Item::new(kind, name))
    }

    fn has_item(&self, item: &Item) -> bool {
        self.items.contains_key(item)
    }

    /// Adds a definition unless it is in already (the first reason found stays). True when added.
    fn add(&mut self, item: Item, why: Why, file: &str, on: Option<Item>) -> bool {
        if self.items.contains_key(&item) {
            return false;
        }
        if item.kind == Kind::Word {
            self.words.insert(item.name.to_lowercase());
        }
        self.items.insert(item, Entry { why, file: file.to_string(), on });
        true
    }

    fn build(ont: &Ontology, link_key: Option<&dyn Fn(&Relationship) -> bool>) -> PrivateSet {
        let bases = bases_of(ont);
        let written = |r: &Relationship| link_key_written(ont, &bases, r);
        let link_key: &dyn Fn(&Relationship) -> bool = match link_key {
            Some(k) => k,
            None => &written,
        };
        let mark = |file: &str, key: bool| marked(&bases, file, key);
        let mut s = PrivateSet::default();

        // 1. what is marked: the key, the folder, a private base
        let manifest_file = loader::manifest_rel(&ont.root, &Overrides::new()).to_string();
        let own_areas = if bases.is_empty() { None } else { own_area_names(ont) };
        for d in &ont.manifest.domains {
            let from: Vec<&Base> = if own_areas.as_ref().is_some_and(|o| o.contains(&d.name)) { Vec::new() } else { bases.iter().filter(|b| b.areas.contains(&d.name)).collect() };
            let file = from.first().map(|b| format!("{}ontology.yaml", b.at)).unwrap_or_else(|| manifest_file.clone());
            let by_base = from.iter().find(|b| b.private).map(|b| Why::Base(b.label.clone()));
            let top = Item::new(Kind::Area, d.name.clone());
            let top_why = if by_base.is_some() { by_base.clone() } else { d.private.then_some(Why::Key) };
            if let Some(w) = top_why {
                s.add(top.clone(), w, &file, None);
            }
            for sub in &d.areas {
                let sub_why = if by_base.is_some() { by_base.clone() } else { sub.private.then_some(Why::Key) };
                if let Some(w) = sub_why {
                    s.add(Item::new(Kind::Area, area_path(&format!("{}/{}", d.name, sub.name))), w, &file, Some(top.clone()));
                }
            }
        }
        for t in ont.types.values() {
            let ent = Item::new(Kind::Entity, t.name.clone());
            if let Some(w) = mark(&t.file, t.private) {
                s.add(ent.clone(), w, &t.file, None);
            }
            // its own fields; a parent's and a field set's are copies, settled in step 5
            for (f, spec) in t.own_properties() {
                if let Some(w) = mark(&t.file, spec.normalize().private) {
                    s.add(Item::new(Kind::Field, format!("{}.{}", t.name, f)), w, &t.file, Some(ent.clone()));
                }
            }
        }
        for fs in ont.field_sets.values() {
            let set = Item::new(Kind::FieldSet, fs.name.clone());
            if let Some(w) = mark(&fs.file, fs.private) {
                s.add(set.clone(), w, &fs.file, None);
            }
            for (f, spec) in &fs.properties {
                if let Some(w) = mark(&fs.file, spec.normalize().private) {
                    s.add(Item::new(Kind::Field, format!("{}.{}", fs.name, f)), w, &fs.file, Some(set.clone()));
                }
            }
        }
        for r in &ont.relationships {
            let link = Item::new(Kind::Link, r.qualified());
            if let Some(w) = mark(&r.file, link_key(r)) {
                s.add(link.clone(), w, &r.file, None);
            }
            for (f, p) in &r.properties {
                if let Some(w) = mark(&r.file, p.private) {
                    s.add(Item::new(Kind::Field, format!("{}.{}", r.qualified(), f)), w, &r.file, Some(link.clone()));
                }
            }
        }
        for c in ont.constraints.values() {
            if let Some(w) = mark(&c.file, c.private) {
                s.add(Item::new(Kind::Guardrail, c.id.clone()), w, &c.file, None);
            }
        }
        for a in ont.actions.values() {
            if let Some(w) = mark(&a.file, a.private) {
                s.add(Item::new(Kind::Action, a.name.clone()), w, &a.file, None);
            }
        }
        for m in ont.metrics.values() {
            if let Some(w) = mark(&m.file, m.private) {
                s.add(Item::new(Kind::Metric, m.name.clone()), w, &m.file, None);
            }
        }
        for f in ont.functions.values() {
            if let Some(w) = mark(&f.file, f.private) {
                s.add(Item::new(Kind::Function, f.name.clone()), w, &f.file, None);
            }
        }
        for x in ont.sources.values() {
            if let Some(w) = mark(&x.file, x.private) {
                s.add(Item::new(Kind::Source, x.connection.clone()), w, &x.file, None);
            }
        }
        for g in &ont.glossary {
            if let Some(w) = mark(g.file_or_default(), g.private) {
                s.add(Item::new(Kind::Word, g.term.clone()), w, g.file_or_default(), None);
            }
        }

        // 2. a private area: its sub-areas
        for d in &ont.manifest.domains {
            let top = Item::new(Kind::Area, d.name.clone());
            let Some(file) = s.items.get(&top).map(|e| e.file.clone()) else { continue };
            for sub in &d.areas {
                s.add(Item::new(Kind::Area, area_path(&format!("{}/{}", d.name, sub.name))), Why::With(top.clone()), &file, Some(top.clone()));
            }
        }

        // 3. ... and every entity in them: by the area it says (or its parent's), or the area that lists it
        let areas: IndexMap<String, Item> = s.items.keys().filter(|i| i.kind == Kind::Area).map(|i| (area_path(&i.name).to_lowercase(), i.clone())).collect();
        for t in ont.types.values() {
            let Some(a) = ont.domain_of(&t.name) else { continue };
            let key = area_path(&a).to_lowercase();
            let top = key.split(AREA_SEP).next().unwrap_or("").to_string();
            if let Some(area) = areas.get(&key).or_else(|| areas.get(&top)) {
                s.add(Item::new(Kind::Entity, t.name.clone()), Why::With(area.clone()), &t.file, None);
            }
        }
        for d in &ont.manifest.domains {
            let top = Item::new(Kind::Area, d.name.clone());
            if !s.has_item(&top) {
                continue;
            }
            for e in &d.types {
                if let Some(t) = ont.type_(e) {
                    s.add(Item::new(Kind::Entity, t.name.clone()), Why::With(top.clone()), &t.file, None);
                }
            }
        }

        // 4. a private entity: its fields, its links and links to it, words that mean it, and the
        // guardrails on it (its decisions come in step 8, its links' guardrails in step 6)
        let entities: Vec<String> = s.names(Kind::Entity).into_iter().map(str::to_string).collect();
        for e in &entities {
            let Some(t) = ont.types.get(e) else { continue };
            let ent = Item::new(Kind::Entity, e.clone());
            let with = Why::With(ent.clone());
            for f in t.properties.keys() {
                s.add(Item::new(Kind::Field, format!("{}.{}", e, f)), with.clone(), &t.file, Some(ent.clone()));
            }
            for r in &ont.relationships {
                if is_entity(ont, &r.from, e) || is_entity(ont, &r.to, e) {
                    s.add(Item::new(Kind::Link, r.qualified()), with.clone(), &r.file, None);
                }
            }
            for g in &ont.glossary {
                if is_entity(ont, &g.means, e) {
                    s.add(Item::new(Kind::Word, g.term.clone()), with.clone(), g.file_or_default(), None);
                }
            }
            for c in ont.rules_on(e) {
                s.add(Item::new(Kind::Guardrail, c.id.clone()), with.clone(), &c.file, None);
            }
        }

        // 5. a copy of a private field is private: a kind's field from its parent, an entity's from
        // a field set it includes
        loop {
            let mut more: Vec<(Item, Item, String)> = Vec::new();
            for t in ont.types.values() {
                for f in t.properties.keys() {
                    let item = Item::new(Kind::Field, format!("{}.{}", t.name, f));
                    if s.has_item(&item) {
                        continue;
                    }
                    if let Some(origin) = copied_from(ont, &t.name, f).map(|o| Item::new(Kind::Field, o)).filter(|o| s.has_item(o)) {
                        more.push((item, origin, t.file.clone()));
                    }
                }
            }
            if more.is_empty() {
                break;
            }
            for (item, origin, file) in more {
                let on = item.name.split_once('.').map(|(e, _)| Item::new(Kind::Entity, e));
                s.add(item, Why::With(origin), &file, on);
            }
        }

        // 6. a private link: its fields, and the guardrails that apply to it
        for r in &ont.relationships {
            let link = Item::new(Kind::Link, r.qualified());
            if !s.has_item(&link) {
                continue;
            }
            for f in r.properties.keys() {
                s.add(Item::new(Kind::Field, format!("{}.{}", r.qualified(), f)), Why::With(link.clone()), &r.file, Some(link.clone()));
            }
        }
        for c in ont.constraints.values() {
            if ont.kind_of(&c.applies_to) != Some(OKind::Relationship) {
                continue;
            }
            if let Some(link) = ont.relationship(&c.applies_to).into_iter().map(|r| Item::new(Kind::Link, r.qualified())).find(|l| s.has_item(l)) {
                s.add(Item::new(Kind::Guardrail, c.id.clone()), Why::With(link), &c.file, None);
            }
        }

        // 7. a private field: the guardrails whose rule reads it
        for c in ont.constraints.values() {
            let g = Item::new(Kind::Guardrail, c.id.clone());
            if s.has_item(&g) {
                continue;
            }
            if let Some(field) = fields_read(ont, c).into_iter().map(|f| Item::new(Kind::Field, f)).find(|f| s.has_item(f)) {
                s.add(g, Why::With(field), &c.file, None);
            }
        }

        // 8. decisions: one that says `private: true`, and every decision of a private definition
        for (owner, file, list) in decided_lists(ont) {
            let owner_private = s.is_private(owner.kind, &owner.name);
            for (i, d) in list.iter().enumerate() {
                let item = Item::new(Kind::Decision, decision_name(owner.kind, &owner.name, i + 1));
                let mut why = mark(&file, d.private);
                if why.is_none() && owner_private {
                    why = Some(Why::With(owner.clone()));
                }
                if let Some(w) = why {
                    s.add(item, w, &file, Some(owner.clone()));
                }
            }
        }
        s
    }
}

/// What `describe` and `instances` answer for a private definition to a caller who may not see it
/// (B5), and what `propose_patch`, `learn_run` and `learn_file` refuse with (M9).
pub fn not_shown(name: &str) -> String {
    format!("{} is private here. Ask with include_private: true on a local connection.", name)
}

/// `Clients/Billing`, ` Clients /  Billing ` → `Clients / Billing`.
fn area_path(name: &str) -> String {
    name.split('/').map(str::trim).collect::<Vec<_>>().join(AREA_SEP)
}

/// A path as the loader writes it, with `/` between folders on every system.
fn norm(file: &str) -> String {
    file.replace('\\', "/")
}

/// The file is in this space's `private/` folder: it stays on this computer.
pub fn under_private(file: &str) -> bool {
    norm(file).starts_with(FOLDER)
}

/// Share pushes the file: one of this space's own (a base's `uses/<base>/…` is not), outside
/// `private/`.
pub fn pushed(file: &str) -> bool {
    let f = norm(file);
    !f.is_empty() && !f.starts_with(FOLDER) && !f.starts_with("uses/")
}

/// Whether `name` (as written, any case or a word) is the entity `entity`.
fn is_entity(ont: &Ontology, name: &str, entity: &str) -> bool {
    ont.type_(name).is_some_and(|t| t.name == entity)
}

/// Why a definition written in `file` is private before anything follows: its file is under a
/// `private/` folder (this space's, or a base's), it came from a base made private by its `uses:`
/// line, or it says `private: true`.
fn marked(bases: &[Base], file: &str, key: bool) -> Option<Why> {
    let f = norm(file);
    if f.starts_with(FOLDER) || bases.iter().any(|b| f.strip_prefix(b.at.as_str()).is_some_and(|rest| rest.starts_with(FOLDER))) {
        return Some(Why::Folder);
    }
    if let Some(b) = bases.iter().find(|b| b.private && f.starts_with(&b.at)) {
        return Some(Why::Base(b.label.clone()));
    }
    key.then_some(Why::Key)
}

/// The field a copied field comes from, as `Entity.field` or `set.field`: a kind's field from the
/// parent that declares it, an entity's field from the field set it includes. `None` for a field
/// the entity writes itself.
fn copied_from(ont: &Ontology, entity: &str, field: &str) -> Option<String> {
    let t = ont.types.get(entity)?;
    if let Some(o) = t.inherited.get(field) {
        return Some(format!("{}.{}", o, field));
    }
    let set = ont.field_set(t.from_set.get(field)?)?;
    for inc in ont.includes_of(entity, &set.name) {
        if let Some(own) = set.properties.keys().find(|f| inc.field_name(f) == field) {
            return Some(format!("{}.{}", set.name, own));
        }
    }
    None
}

/// The fields a guardrail's rule reads, as `Entity.field`, `set.field` or `From.link.field`, by
/// what it applies to: on an entity, a bare field, `self.x` or `order.x`; on a link, `from.x`,
/// `to.x`, each end's snake_case name, and `edge.x`; on an action, `input.x` for each entity the
/// input takes; on a field set, a bare field, `self.x` or the set's name. A rule that does not
/// parse reads nothing.
fn fields_read(ont: &Ontology, c: &Constraint) -> Vec<String> {
    let Ok(p) = crate::rules::compile(&c.rule) else { return Vec::new() };
    let reads = crate::rules::field_reads(&p);
    let mut out = Vec::new();
    match ont.kind_of(&c.applies_to) {
        Some(OKind::Type) => {
            let Some(t) = ont.type_(&c.applies_to) else { return out };
            let mut names = vec!["self".to_string()];
            names.extend(ont.self_and_ancestors(&t.name).iter().map(|n| snake(n)));
            for (n, f) in &reads {
                if names.contains(n) {
                    entity_field(ont, &t.name, f, &mut out);
                }
            }
            for v in crate::rules::variables_of(&p) {
                entity_field(ont, &t.name, &v, &mut out);
            }
        }
        Some(OKind::Relationship) => {
            for r in ont.relationship(&c.applies_to) {
                for (n, f) in &reads {
                    if n == "edge" {
                        if r.properties.contains_key(f) {
                            out.push(format!("{}.{}", r.qualified(), f));
                        }
                    } else if n == "from" || *n == snake(&r.from) {
                        entity_field(ont, &r.from, f, &mut out);
                    } else if n == "to" || *n == snake(&r.to) {
                        entity_field(ont, &r.to, f, &mut out);
                    }
                }
            }
        }
        Some(OKind::Action) => {
            let Some(a) = ont.action(&c.applies_to) else { return out };
            for (n, f) in &reads {
                for e in a.input(n).map(|i| i.entities).unwrap_or_default() {
                    entity_field(ont, &e, f, &mut out);
                }
            }
        }
        Some(OKind::FieldSet) => {
            let Some(fs) = ont.field_set(&c.applies_to) else { return out };
            let names = ["self".to_string(), snake(&fs.name)];
            let mut field = |f: &str| {
                if fs.properties.contains_key(f) {
                    out.push(format!("{}.{}", fs.name, f));
                }
            };
            for (n, f) in &reads {
                if names.contains(n) {
                    field(f);
                }
            }
            for v in crate::rules::variables_of(&p) {
                field(&v);
            }
        }
        _ => {}
    }
    out
}

/// `Entity.field` for a field read off an entity: its own (or copied) field, else the field of a
/// kind of it that has one (a rule on a parent may read what only a kind has).
fn entity_field(ont: &Ontology, entity: &str, field: &str, out: &mut Vec<String>) {
    let Some(t) = ont.type_(entity) else { return };
    if t.properties.contains_key(field) {
        out.push(format!("{}.{}", t.name, field));
        return;
    }
    for k in ont.all_kinds_of(&t.name) {
        if ont.types.get(&k).is_some_and(|x| x.properties.contains_key(field)) {
            out.push(format!("{}.{}", k, field));
        }
    }
}

/// A field's `decided:` as written: none for the short form (`name: string`).
fn decided_of(spec: &PropertySpec) -> &[Decision] {
    match spec {
        PropertySpec::Full(p) => &p.decided,
        PropertySpec::Short(_) => &[],
    }
}

/// Every `decided:` list in the space, with the definition it is on and that definition's file.
fn decided_lists(ont: &Ontology) -> Vec<(Item, String, &[Decision])> {
    let mut out: Vec<(Item, String, &[Decision])> = Vec::new();
    for t in ont.types.values() {
        out.push((Item::new(Kind::Entity, t.name.clone()), t.file.clone(), &t.decided));
        for (f, spec) in t.own_properties() {
            out.push((Item::new(Kind::Field, format!("{}.{}", t.name, f)), t.file.clone(), decided_of(spec)));
        }
    }
    for fs in ont.field_sets.values() {
        for (f, spec) in &fs.properties {
            out.push((Item::new(Kind::Field, format!("{}.{}", fs.name, f)), fs.file.clone(), decided_of(spec)));
        }
    }
    for r in &ont.relationships {
        out.push((Item::new(Kind::Link, r.qualified()), r.file.clone(), &r.decided));
        for (f, p) in &r.properties {
            out.push((Item::new(Kind::Field, format!("{}.{}", r.qualified(), f)), r.file.clone(), &p.decided));
        }
    }
    for c in ont.constraints.values() {
        out.push((Item::new(Kind::Guardrail, c.id.clone()), c.file.clone(), &c.decided));
    }
    for a in ont.actions.values() {
        out.push((Item::new(Kind::Action, a.name.clone()), a.file.clone(), &a.decided));
    }
    for m in ont.metrics.values() {
        out.push((Item::new(Kind::Metric, m.name.clone()), m.file.clone(), &m.decided));
    }
    for f in ont.functions.values() {
        out.push((Item::new(Kind::Function, f.name.clone()), f.file.clone(), &f.decided));
    }
    for x in ont.sources.values() {
        out.push((Item::new(Kind::Source, x.connection.clone()), x.file.clone(), &x.decided));
    }
    for g in &ont.glossary {
        out.push((Item::new(Kind::Word, g.term.clone()), g.file_or_default().to_string(), &g.decided));
    }
    out.retain(|(_, _, list)| !list.is_empty());
    out
}

// ---------- the bases `uses:` loads ----------

/// Where a base's files are read from.
#[derive(Debug, Clone)]
enum Origin {
    Pack(String),
    Space(PathBuf),
}

/// One base the space is built on, as `compose` labels it: `pack personal`, whose files read
/// `uses/pack-personal/…`; private when its `uses:` line, or a line above it, says so; and the
/// areas it brings, under its prefix.
#[derive(Debug, Clone)]
struct Base {
    label: String,
    at: String,
    private: bool,
    origin: Origin,
    areas: Vec<String>,
}

/// Every base the space uses, its bases' bases too (as deep as `compose` goes).
fn bases_of(ont: &Ontology) -> Vec<Base> {
    let mut out = Vec::new();
    walk_bases(&ont.manifest.uses, &ont.root, false, 0, &mut out);
    out
}

fn walk_bases(uses: &[UseSpec], root: &Path, above_private: bool, depth: usize, out: &mut Vec<Base>) {
    if depth >= MAX_DEPTH {
        return;
    }
    for u in uses {
        // as `compose::used_files` names and finds them (it is private there; this is a small copy)
        let (label, origin, base_root) = match (u.pack.as_deref().map(str::trim), u.space.as_deref().map(str::trim)) {
            (Some(p), None) => (format!("pack {}", p), Origin::Pack(p.to_string()), root.to_path_buf()),
            (None, Some(s)) if !s.contains("..") && !Path::new(s).is_absolute() => {
                let Some(dir) = root.parent().map(|x| x.join(s)) else { continue };
                (format!("space {}", s), Origin::Space(dir.clone()), dir)
            }
            _ => continue,
        };
        let private = above_private || u.private;
        if out.iter().any(|b| b.label == label && (b.private || !private)) {
            continue;
        }
        let manifest = base_manifest(&origin).unwrap_or(Yaml::Null);
        let prefix = u.prefix.as_deref().map(str::trim).filter(|p| !p.is_empty());
        let areas = manifest.get("areas").or_else(|| manifest.get("domains")).and_then(|l| l.as_sequence()).into_iter().flatten().filter_map(|d| d.get("name").and_then(|n| n.as_str())).map(|n| match prefix {
            Some(p) => format!("{} {}", p, n),
            None => n.to_string(),
        }).collect();
        let at = format!("uses/{}/", label.replace(' ', "-"));
        out.push(Base { label, at, private, origin, areas });
        let nested: Vec<UseSpec> = manifest.get("uses").cloned().and_then(|v| serde_yaml::from_value(v).ok()).unwrap_or_default();
        walk_bases(&nested, &base_root, private, depth + 1, out);
    }
}

/// A base's `ontology.yaml`, parsed.
fn base_manifest(origin: &Origin) -> Option<Yaml> {
    let text = match origin {
        Origin::Pack(p) => {
            let files = crate::spaces::pack_files(p);
            files.iter().find(|(r, _)| r == "ontology.yaml").or_else(|| files.iter().find(|(r, _)| r == "ontology.yml")).map(|(_, t)| t.clone())?
        }
        Origin::Space(dir) => std::fs::read_to_string(dir.join("ontology.yaml")).or_else(|_| std::fs::read_to_string(dir.join("ontology.yml"))).ok()?,
    };
    serde_yaml::from_str(&text).ok()
}

/// The areas this space's own `ontology.yaml` names (on disk): a base's area of the same name is
/// this space's.
fn own_area_names(ont: &Ontology) -> Option<HashSet<String>> {
    let text = std::fs::read_to_string(ont.root.join(loader::manifest_rel(&ont.root, &Overrides::new()))).ok()?;
    let v: Yaml = serde_yaml::from_str(&text).ok()?;
    Some(v.get("areas").or_else(|| v.get("domains")).and_then(|l| l.as_sequence()).into_iter().flatten().filter_map(|d| d.get("name").and_then(|n| n.as_str())).map(str::to_string).collect())
}

/// A file's text, from this space's folder or the base it came from.
fn file_text(ont: &Ontology, bases: &[Base], file: &str) -> Option<String> {
    let f = norm(file);
    if let Some(b) = bases.iter().find(|b| f.starts_with(&b.at)) {
        let rel = &f[b.at.len()..];
        return match &b.origin {
            Origin::Pack(p) => crate::spaces::pack_files(p).into_iter().find(|(r, _)| r == rel).map(|(_, t)| t),
            Origin::Space(dir) => std::fs::read_to_string(dir.join(rel)).ok(),
        };
    }
    std::fs::read_to_string(ont.root.join(file)).ok()
}

/// Whether a link says `private: true`, until the compiled link carries the key (build step 9): an
/// inline link from its entity, a link in a file of its own from that file on disk. A link written
/// only in a proposal not yet saved reads as not marked here.
fn link_key_written(ont: &Ontology, bases: &[Base], r: &Relationship) -> bool {
    if let Some(x) = ont.types.get(&r.from).filter(|t| t.file == r.file).and_then(|t| t.relationships.get(&r.name)) {
        return x.private;
    }
    let Some(text) = file_text(ont, bases, &r.file) else { return false };
    let Ok(v) = serde_yaml::from_str::<Yaml>(&text) else { return false };
    let entries: Vec<&Yaml> = if v.get("relationship").is_some() { vec![&v] } else { v.get("relationships").and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default() };
    let word = |e: &Yaml, k: &str| e.get(k).and_then(|x| x.as_str()).map(str::trim).unwrap_or("").to_string();
    entries.into_iter().filter(|e| word(e, "relationship") == r.name).filter(|e| {
        let from = word(e, "from");
        // a base's prefix renames the entity: `Campaign` is `MetaCampaign` here
        !from.is_empty() && (from == r.from || r.from.ends_with(&from))
    }).any(|e| e.get("private").and_then(|p| p.as_bool()).unwrap_or(false))
}

// ---------- E041, W161, W162 ----------

/// The subject `validate` attaches a line about this definition to: a field's and a link's is its
/// entity, a decision's its definition's, an area has none.
fn subject_of(item: &Item, on: Option<&Item>) -> Option<Subject> {
    let s = |kind: &'static str, name: &str| Some(Subject { kind, name: name.to_string() });
    let first = |n: &str| n.split('.').next().unwrap_or("").to_string();
    match item.kind {
        Kind::Entity | Kind::FieldSet => s("entity", &item.name),
        Kind::Field | Kind::Link => s("entity", &first(&item.name)),
        Kind::Guardrail => s("guardrail", &item.name),
        Kind::Action => s("action", &item.name),
        Kind::Metric => s("metric", &item.name),
        Kind::Function => s("function", &item.name),
        Kind::Source => s("source", &item.name),
        Kind::Word => s("term", &item.name),
        Kind::Area => None,
        Kind::Decision => on.and_then(|o| subject_of(o, None)),
    }
}

/// `word "x"` → `Word "x"`: the first letter in capitals, to start a sentence.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The names defined in this space's `private/` folder, the likeliest first: entities, field sets,
/// sources, functions, actions, guardrails, metrics, then links (bare and `From.link`).
fn kept_in_private(ont: &Ontology) -> Vec<String> {
    let mut found: Vec<(&str, &str)> = Vec::new();
    found.extend(ont.types.values().map(|t| (t.file.as_str(), t.name.as_str())));
    found.extend(ont.field_sets.values().map(|x| (x.file.as_str(), x.name.as_str())));
    found.extend(ont.sources.values().map(|x| (x.file.as_str(), x.connection.as_str())));
    found.extend(ont.functions.values().map(|x| (x.file.as_str(), x.name.as_str())));
    found.extend(ont.actions.values().map(|x| (x.file.as_str(), x.name.as_str())));
    found.extend(ont.constraints.values().map(|x| (x.file.as_str(), x.id.as_str())));
    found.extend(ont.metrics.values().map(|x| (x.file.as_str(), x.name.as_str())));
    found.extend(ont.relationships.iter().map(|x| (x.file.as_str(), x.name.as_str())));
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for (file, name) in found {
        if under_private(file) && !name.trim().is_empty() && seen.insert(name) {
            out.push(name.to_string());
        }
    }
    for r in ont.relationships.iter().filter(|r| under_private(&r.file)) {
        out.push(r.qualified());
    }
    out
}

/// The first name kept in `private/` that a message names, as a whole word (case counts).
fn named_in(message: &str, kept: &[String]) -> Option<String> {
    let words: HashSet<&str> = message.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')).filter(|w| !w.is_empty()).collect();
    kept.iter().find(|k| if k.contains('.') { message.contains(k.as_str()) } else { words.contains(k.as_str()) }).cloned()
}

/// How E041 says what the shared file does with the name, by the error the shared copy gives.
fn verb(code: &str, message: &str) -> &'static str {
    match code {
        "E003" => "links to",
        "E005" if message.contains("writes back") => "writes back to",
        "E005" => "takes",
        "E006" => "checks",
        "E007" => "uses the link",
        "E008" => "reads from",
        "E020" => "extends",
        "E026" => "includes",
        "E031" => "does",
        "E004" => "has a rule on",
        _ => "needs",
    }
}

/// E041: what the shared files need from `private/`. Spec B2: "`validate` compiles the space a
/// second time without `private/` to check." So the space is loaded again with every file under
/// `private/` laid over as deleted (on top of `overrides`, the changes `ont` was compiled with),
/// compiled and checked, and each error that appears only then is said as E041, naming the file,
/// what it needs and what to move. `first` is what `validate` said of `ont`. A space with nothing
/// in `private/` skips the second compile.
///
/// Called from inside `validate` (step 9), the second compile's own call finds no `private/` file
/// and stops there.
pub fn needs_from_private(ont: &Ontology, overrides: &Overrides, first: &[Diag]) -> anyhow::Result<Vec<Diag>> {
    let private: Vec<&String> = ont.files.iter().filter(|f| under_private(f)).collect();
    if private.is_empty() {
        return Ok(Vec::new());
    }
    let mut ov = overrides.clone();
    for f in private {
        ov.insert(f.clone(), None);
    }
    let shared = Ontology::from_raw(loader::load_with(&ont.root, &ov)?);
    let report = crate::validate::validate(&shared);
    let before: HashSet<(&str, &str, &str)> = first.iter().filter(|d| d.level == Level::Error).map(|d| (d.code, d.file.as_str(), d.message.as_str())).collect();
    let before_on: HashSet<(&str, &str, Option<&str>)> = first.iter().filter(|d| d.level == Level::Error).map(|d| (d.code, d.file.as_str(), d.subject.as_ref().map(|s| s.name.as_str()))).collect();
    let kept = kept_in_private(ont);
    let mut out: Vec<Diag> = Vec::new();
    for d in report.errors() {
        if before.contains(&(d.code, d.file.as_str(), d.message.as_str())) || under_private(&d.file) {
            continue;
        }
        let needs = named_in(&d.message, &kept);
        // an error the space had already, worded a little differently without private/ (a "nearest"
        // list that named something there): not new
        if needs.is_none() && before_on.contains(&(d.code, d.file.as_str(), d.subject.as_ref().map(|s| s.name.as_str()))) {
            continue;
        }
        let file = if d.file.is_empty() { "A shared file".to_string() } else { d.file.clone() };
        let owner = d.subject.as_ref().map(|s| s.name.clone()).unwrap_or_else(|| file.clone());
        let message = match &needs {
            Some(name) => format!("{} {} {}, which lives in private/ and is not shared, so the shared copy would not compile. Move {} to private/ too, or move {} out and mark it `private: true`.", file, verb(d.code, &d.message), name, owner, name),
            None => format!("{} would not compile without private/, which is not shared: {}. Move {} to private/ too, or move what it needs out and mark it `private: true`.", file, d.message.trim_end_matches('.'), owner),
        };
        if !out.iter().any(|x| x.message == message) {
            out.push(Diag { level: Level::Error, code: "E041", message, file: d.file.clone(), subject: d.subject.clone(), pair: None });
        }
    }
    Ok(out)
}

/// W161: the definitions that say `private: true` in a file Share pushes, for a space that has a
/// remote (none without one). Each is hidden from agents and exports, and readable by anyone who
/// can read the repository. A part (a field, a decision, a sub-area) whose definition is listed
/// too is not said again.
pub fn pushed_private(set: &PrivateSet, has_remote: bool) -> Vec<Diag> {
    if !has_remote {
        return Vec::new();
    }
    let keyed: Vec<(&Item, &Entry)> = set.iter().filter(|(_, e)| e.why == Why::Key && pushed(&e.file)).collect();
    let listed: HashSet<&Item> = keyed.iter().map(|(i, _)| *i).collect();
    keyed
        .iter()
        .filter(|(_, e)| !e.on.as_ref().is_some_and(|o| listed.contains(o)))
        .map(|(i, e)| Diag {
            level: Level::Warning,
            code: "W161",
            message: format!("{} is private and {} is pushed to the remote. Anyone who can read the repository can read it.", capital(&i.words()), e.file),
            file: e.file.clone(),
            subject: subject_of(i, e.on.as_ref()),
            pair: None,
        })
        .collect()
}

/// W162: actions that are shown and lean on a private definition, which a reader who may not see
/// it reads as `(private)`: an input that takes a private entity, a `does:` that names a private
/// function. Said once per action, so the person can mark it too.
pub fn leaning_on_private(ont: &Ontology, set: &PrivateSet) -> Vec<Diag> {
    let mut out = Vec::new();
    for a in ont.actions.values() {
        if !set.visible(Kind::Action, &a.name, false) {
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        for (input, entity) in a.input_entities() {
            let name = ont.type_(&entity).map(|t| t.name.clone()).unwrap_or(entity);
            if set.is_private(Kind::Entity, &name) {
                parts.push(format!("input `{}` takes {}", input, name));
            }
        }
        for step in a.does_steps().unwrap_or_default() {
            if set.is_private(Kind::Function, &step.function) {
                parts.push(format!("`does:` names {}", step.function));
            }
        }
        if parts.is_empty() {
            continue;
        }
        out.push(Diag {
            level: Level::Warning,
            code: "W162",
            message: format!("Action {} is shown and leans on private definitions, which agents read as `{}`: {}. Mark {} `private: true` too if it should be hidden.", a.name, PLACEHOLDER, parts.join("; "), a.name),
            file: a.file.clone(),
            subject: Some(Subject { kind: "action", name: a.name.clone() }),
            pair: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A space in a fresh folder: (path, text) for each file.
    fn space(files: &[(&str, &str)]) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("lorefile-private-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&d);
        write(&d, files);
        d
    }

    fn write(d: &Path, files: &[(&str, &str)]) {
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    fn compile(d: &Path) -> Ontology {
        Ontology::from_raw(loader::load(d).unwrap())
    }

    fn with(kind: Kind, name: &str) -> Why {
        Why::With(Item::new(kind, name))
    }

    fn why(s: &PrivateSet, kind: Kind, name: &str) -> Option<Why> {
        s.entry(kind, name).map(|e| e.why.clone())
    }

    const MANIFEST: &str = "name: consultant\nformat: 5\n";

    #[test]
    fn a_private_area_takes_its_sub_areas_and_their_entities() {
        let d = space(&[
            ("ontology.yaml", "name: consultant\nformat: 5\nareas:\n  - name: Clients\n    private: true\n    entities: [Client]\n    areas:\n      - name: Billing\n  - name: Work\n    entities: [Task]\n    areas:\n      - name: Notes\n        private: true\n"),
            ("types/client.yaml", "entity: Client\ndescription: Someone who pays.\narea: Clients\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
            ("types/invoice.yaml", "entity: Invoice\ndescription: A bill.\narea: Clients / Billing\nproperties:\n  invoice_id: { type: string, key: true, description: id }\n"),
            ("types/task.yaml", "entity: Task\ndescription: Work to do.\narea: Work\nproperties:\n  task_id: { type: string, key: true, description: id }\n"),
            ("types/note.yaml", "entity: Note\ndescription: A note.\narea: Work / Notes\nproperties:\n  note_id: { type: string, key: true, description: id }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        assert_eq!(why(&s, Kind::Area, "Clients"), Some(Why::Key));
        assert_eq!(why(&s, Kind::Area, "Clients / Billing"), Some(with(Kind::Area, "Clients")));
        assert_eq!(why(&s, Kind::Entity, "Client"), Some(with(Kind::Area, "Clients")));
        assert!(s.is_private(Kind::Entity, "Invoice"), "an entity in a sub-area of a private area");
        assert!(s.is_private(Kind::Field, "Invoice.invoice_id"), "and its fields with it");
        // a private sub-area alone: its entities, not its area
        assert_eq!(why(&s, Kind::Area, "Work / Notes"), Some(Why::Key));
        assert_eq!(why(&s, Kind::Entity, "Note"), Some(with(Kind::Area, "Work / Notes")));
        assert!(!s.is_private(Kind::Area, "Work"));
        assert!(!s.is_private(Kind::Entity, "Task"));
        assert!(s.is_private(Kind::Area, "Clients/Billing"), "a path is read however it is spaced");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_private_entity_takes_its_parts_links_words_guardrails_and_decisions() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: Someone who pays for work.\nprivate: true\nproperties:\n  client_id: { type: string, key: true, description: id }\n  name: { type: string, description: n, decided: [{ by: Sam, at: 2026-11-20, statement: Names as the client writes them. }] }\nrelationships:\n  referred_by: { to: Client, cardinality: many-to-one, description: who sent them }\ndecided:\n  - { by: Sam, at: 2026-11-20, statement: Clients stay apart. }\n"),
            ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\n  fee: { type: number, description: f }\nrelationships:\n  client: { to: Client, cardinality: many-to-one, description: who pays }\n"),
            ("glossary.yaml", "terms:\n  - { term: customer, means: Client, description: c }\n  - { term: gig, means: Engagement, description: g }\n"),
            ("constraints/rules.yaml", "constraints:\n  - { id: CL-001, name: a client has a name, applies_to: Client, rule: 'name != \"\"', severity: warn }\n  - { id: CL-002, name: one payer, applies_to: Engagement.client, rule: 'true', severity: block }\n  - { id: CL-003, name: by its word, applies_to: customer, rule: 'client_id != \"\"', severity: warn }\n  - { id: EN-001, name: a fee, applies_to: Engagement, rule: 'fee > 0', severity: warn }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let client = with(Kind::Entity, "Client");
        assert_eq!(why(&s, Kind::Entity, "Client"), Some(Why::Key));
        assert_eq!(why(&s, Kind::Field, "Client.client_id"), Some(client.clone()));
        assert_eq!(why(&s, Kind::Field, "Client.name"), Some(client.clone()));
        assert_eq!(why(&s, Kind::Link, "Client.referred_by"), Some(client.clone()), "its own link");
        assert_eq!(why(&s, Kind::Link, "Engagement.client"), Some(client.clone()), "a link from another entity to it");
        assert_eq!(why(&s, Kind::Word, "customer"), Some(client.clone()), "a word that means it");
        assert_eq!(why(&s, Kind::Guardrail, "CL-001"), Some(client.clone()), "a guardrail on it");
        assert_eq!(why(&s, Kind::Guardrail, "CL-003"), Some(client.clone()), "a guardrail on it by one of its words");
        assert_eq!(why(&s, Kind::Guardrail, "CL-002"), Some(with(Kind::Link, "Engagement.client")), "a guardrail on a link to it");
        assert_eq!(why(&s, Kind::Decision, &decision_name(Kind::Entity, "Client", 1)), Some(client));
        assert_eq!(why(&s, Kind::Decision, "Client.name #1"), Some(with(Kind::Field, "Client.name")), "a decision on one of its fields");
        // the rest stays
        for (k, n) in [(Kind::Entity, "Engagement"), (Kind::Field, "Engagement.fee"), (Kind::Word, "gig"), (Kind::Guardrail, "EN-001")] {
            assert!(s.visible(k, n, false), "{:?} {} stays visible", k, n);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_private_field_takes_the_guardrails_that_read_it() {
        let d = space(&[
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: o\nproperties:\n  order_id: { type: string, key: true, description: id }\n  total: { type: number, description: t }\n  internal_note: { type: string, description: n, private: true }\n"),
            ("types/rush_order.yaml", "entity: RushOrder\ndescription: r\nextends: Order\nproperties:\n  promised_by: { type: date, description: p }\n"),
            ("actions/refund_order.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order, amount: number }\n"),
            ("constraints/orders.yaml", "constraints:\n  - { id: OR-001, name: bare, applies_to: Order, rule: 'internal_note != \"hold\"', severity: warn }\n  - { id: OR-002, name: named, applies_to: Order, rule: 'order.internal_note != \"hold\"', severity: warn }\n  - { id: OR-003, name: total only, applies_to: Order, rule: 'total >= 0', severity: block }\n  - { id: OR-004, name: on the action, applies_to: refund_order, rule: 'order.internal_note == \"\" || amount < order.total', severity: block }\n  - { id: OR-005, name: the action and the total, applies_to: refund_order, rule: 'amount <= order.total', severity: block }\n  - { id: RU-001, name: on the kind, applies_to: RushOrder, rule: 'rush_order.internal_note != \"late\"', severity: warn }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let note = with(Kind::Field, "Order.internal_note");
        assert_eq!(why(&s, Kind::Field, "Order.internal_note"), Some(Why::Key));
        assert_eq!(why(&s, Kind::Field, "RushOrder.internal_note"), Some(note.clone()), "a kind's copy of the field");
        for id in ["OR-001", "OR-002", "OR-004"] {
            assert_eq!(why(&s, Kind::Guardrail, id), Some(note.clone()), "{}", id);
        }
        assert_eq!(why(&s, Kind::Guardrail, "RU-001"), Some(with(Kind::Field, "RushOrder.internal_note")));
        for (k, n) in [(Kind::Guardrail, "OR-003"), (Kind::Guardrail, "OR-005"), (Kind::Entity, "Order"), (Kind::Field, "Order.total"), (Kind::Action, "refund_order"), (Kind::Entity, "RushOrder")] {
            assert!(s.visible(k, n, false), "{:?} {} stays visible", k, n);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_private_link_takes_the_guardrails_on_it() {
        let d = space(&[
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: o\nproperties:\n  order_id: { type: string, key: true, description: id }\nrelationships:\n  refunds: { to: Refund, cardinality: one-to-many, description: r, private: true, properties: { reason: { type: string, description: why } } }\n"),
            ("types/refund.yaml", "entity: Refund\ndescription: r\nproperties:\n  refund_id: { type: string, key: true, description: id }\n"),
            ("relationships/paid_by.yaml", "relationship: paid_by\nfrom: Refund\nto: Order\ncardinality: many-to-one\ndescription: p\nprivate: true\n"),
            ("constraints/refunds.yaml", "constraints:\n  - { id: RF-001, name: qualified, applies_to: Order.refunds, rule: 'true', severity: warn }\n  - { id: RF-002, name: bare, applies_to: refunds, rule: 'true', severity: warn }\n  - { id: RF-003, name: on its own file, applies_to: paid_by, rule: 'true', severity: warn }\n  - { id: RF-004, name: on the entity, applies_to: Refund, rule: 'true', severity: warn }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        assert_eq!(why(&s, Kind::Link, "Order.refunds"), Some(Why::Key));
        assert_eq!(why(&s, Kind::Link, "Refund.paid_by"), Some(Why::Key), "a link in a file of its own");
        assert_eq!(why(&s, Kind::Guardrail, "RF-001"), Some(with(Kind::Link, "Order.refunds")));
        assert_eq!(why(&s, Kind::Guardrail, "RF-002"), Some(with(Kind::Link, "Order.refunds")));
        assert_eq!(why(&s, Kind::Guardrail, "RF-003"), Some(with(Kind::Link, "Refund.paid_by")));
        assert!(s.is_private(Kind::Field, "Order.refunds.reason"), "the link's own field");
        for (k, n) in [(Kind::Guardrail, "RF-004"), (Kind::Entity, "Order"), (Kind::Entity, "Refund")] {
            assert!(s.visible(k, n, false), "{:?} {} stays visible", k, n);
        }
        // the key read some other way (the compiled link's, once it carries one)
        let none = PrivateSet::with_link_keys(&ont, &|_| false);
        assert!(none.is_empty(), "{:?}", none.iter().collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn nothing_else_follows_a_private_entity() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: c\nprivate: true\nproperties:\n  client_id: { type: string, key: true, description: id }\nrelationships:\n  projects: { to: Project, cardinality: one-to-many, description: p }\n"),
            ("types/vip_client.yaml", "entity: VipClient\ndescription: v\nextends: Client\nproperties:\n  tier: { type: string, description: t }\n"),
            ("types/project.yaml", "entity: Project\ndescription: p\nproperties:\n  project_id: { type: string, key: true, description: id }\n"),
            ("actions/book_session.yaml", "action: book_session\ndescription: Book a session.\ninputs: { client: Client, project: Project }\n"),
            ("functions/quote.yaml", "function: quote\ndescription: Price a project.\ninputs: { client: Client }\nruns: { kind: manual }\n"),
            ("constraints/book.yaml", "constraints:\n  - { id: BK-001, name: a project, applies_to: book_session, rule: 'project.project_id != \"\"', severity: block }\n  - { id: BK-002, name: a client, applies_to: book_session, rule: 'client.client_id != \"\"', severity: block }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        for (k, n) in [(Kind::Action, "book_session"), (Kind::Function, "quote"), (Kind::Entity, "Project"), (Kind::Entity, "VipClient"), (Kind::Field, "VipClient.tier"), (Kind::Guardrail, "BK-001")] {
            assert!(s.visible(k, n, false), "{:?} {} stays visible", k, n);
        }
        assert!(s.is_private(Kind::Link, "Client.projects"));
        assert_eq!(why(&s, Kind::Field, "VipClient.client_id"), Some(with(Kind::Field, "Client.client_id")), "a field a kind has from the private entity is that entity's field");
        assert_eq!(why(&s, Kind::Guardrail, "BK-002"), Some(with(Kind::Field, "Client.client_id")), "a rule on the action that reads the entity's field");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_base_made_private_by_its_uses_line() {
        let parent = space(&[
            ("base/ontology.yaml", "name: base\nformat: 5\nareas:\n  - name: Personal\n    entities: [Preference]\n"),
            ("base/types/preference.yaml", "entity: Preference\ndescription: How the owner likes to work.\narea: Personal\nproperties:\n  preference_id: { type: string, key: true, description: id }\n"),
            ("base/glossary.yaml", "terms:\n  - { term: school run, means: Preference, description: No calls on Mondays before 9:30. }\n"),
            ("mine/ontology.yaml", "name: mine\nformat: 5\nuses:\n  - { space: base, private: true }\nareas:\n  - name: Work\n    entities: [Task]\n"),
            ("mine/types/task.yaml", "entity: Task\ndescription: Work to do.\narea: Work\nproperties:\n  task_id: { type: string, key: true, description: id }\n"),
        ]);
        let mine = parent.join("mine");
        let ont = compile(&mine);
        assert!(ont.types.contains_key("Preference"), "{:?}", ont.load_problems);
        let s = PrivateSet::of(&ont);
        let base = Why::Base("space base".into());
        assert_eq!(s.entry(Kind::Entity, "Preference"), Some(&Entry { why: base.clone(), file: "uses/space-base/types/preference.yaml".into(), on: None }));
        assert_eq!(why(&s, Kind::Area, "Personal"), Some(base.clone()));
        assert_eq!(why(&s, Kind::Word, "school run"), Some(base));
        assert!(s.visible(Kind::Entity, "Task", false));
        assert!(s.visible(Kind::Area, "Work", false));
        // the same base used without the key: nothing is private
        write(&mine, &[("ontology.yaml", "name: mine\nformat: 5\nuses:\n  - { space: base }\nareas:\n  - name: Work\n    entities: [Task]\n")]);
        let s = PrivateSet::of(&compile(&mine));
        assert!(s.is_empty(), "{:?}", s.iter().collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn a_file_under_private_is_private_without_the_key() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/preference.yaml", "entity: Preference\ndescription: How the owner likes to work.\nproperties:\n  preference_id: { type: string, key: true, description: id }\n"),
            ("private/glossary.yaml", "terms:\n  - term: school run\n    means: Preference\n    description: No calls on Mondays before 9:30.\n"),
            ("private/types/note.yaml", "entity: Note\ndescription: A note to self.\nproperties:\n  note_id: { type: string, key: true, description: id }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        assert_eq!(why(&s, Kind::Word, "school run"), Some(Why::Folder));
        assert_eq!(why(&s, Kind::Entity, "Note"), Some(Why::Folder));
        assert!(!s.visible(Kind::Word, "School Run", false), "a word is asked for in any case");
        assert!(s.visible(Kind::Word, "School Run", true), "shown to a caller who may see private definitions");
        assert!(!s.visible(Kind::Field, "Note.note_id", false));
        assert!(s.visible(Kind::Entity, "Preference", false), "what the private word means stays shared");
        assert!(under_private("private/types/note.yaml") && !pushed("private/types/note.yaml") && pushed("types/preference.yaml") && !pushed("uses/pack-personal/types/x.yaml"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn e041_names_a_shared_file_that_needs_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\nrelationships:\n  client: { to: Client, cardinality: many-to-one, description: who pays }\n"),
            ("private/types/client.yaml", "entity: Client\ndescription: Someone who pays for work.\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
        ]);
        let ont = compile(&d);
        let first = crate::validate::validate(&ont).diags;
        assert!(first.iter().all(|x| x.level != Level::Error), "{:?}", first);
        let e041 = needs_from_private(&ont, &Overrides::new(), &first).unwrap();
        assert_eq!(e041.len(), 1, "{:?}", e041);
        assert_eq!(e041[0].code, "E041");
        assert_eq!(e041[0].level, Level::Error);
        assert_eq!(e041[0].file, "types/engagement.yaml");
        assert_eq!(e041[0].message, "types/engagement.yaml links to Client, which lives in private/ and is not shared, so the shared copy would not compile. Move Engagement to private/ too, or move Client out and mark it `private: true`.");
        assert_eq!(e041[0].subject.as_ref().map(|x| x.name.as_str()), Some("Engagement"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn e041_is_quiet_when_nothing_shared_needs_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\n"),
            ("private/types/client.yaml", "entity: Client\ndescription: Someone who pays for work.\nproperties:\n  client_id: { type: string, key: true, description: id }\nrelationships:\n  engagements: { to: Engagement, cardinality: one-to-many, description: their work }\n"),
            ("private/glossary.yaml", "terms:\n  - { term: gig, means: Engagement, description: g }\n"),
        ]);
        let ont = compile(&d);
        let first = crate::validate::validate(&ont).diags;
        assert!(needs_from_private(&ont, &Overrides::new(), &first).unwrap().is_empty(), "private/ may need what is shared");
        // a space with no private/ folder: nothing to compile twice
        let plain = space(&[("ontology.yaml", MANIFEST), ("types/engagement.yaml", "entity: Engagement\ndescription: Work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\nrelationships:\n  client: { to: Client, cardinality: many-to-one, description: who pays }\n")]);
        let ont = compile(&plain);
        let first = crate::validate::validate(&ont).diags;
        assert!(first.iter().any(|x| x.code == "E003"), "{:?}", first);
        assert!(needs_from_private(&ont, &Overrides::new(), &first).unwrap().is_empty(), "its own error is not E041");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&plain);
    }

    #[test]
    fn w161_names_keyed_definitions_in_pushed_files() {
        let d = space(&[
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: o\nproperties:\n  order_id: { type: string, key: true, description: id }\n  internal_note: { type: string, description: n, private: true }\n"),
            ("types/client.yaml", "entity: Client\ndescription: c\nprivate: true\nproperties:\n  client_id: { type: string, key: true, description: id }\n  name: { type: string, description: n, private: true }\n"),
            ("glossary.yaml", "terms:\n  - { term: school run, means: Order, description: d, private: true }\n"),
            ("private/types/note.yaml", "entity: Note\ndescription: n\nprivate: true\nproperties:\n  note_id: { type: string, key: true, description: id }\n"),
        ]);
        let s = PrivateSet::of(&compile(&d));
        assert!(pushed_private(&s, false).is_empty(), "no remote, nothing pushed");
        let w161 = pushed_private(&s, true);
        let lines: Vec<&str> = w161.iter().map(|x| x.message.as_str()).collect();
        assert!(lines.contains(&"Order.internal_note is private and types/order.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert!(lines.contains(&"Word \"school run\" is private and glossary.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert!(lines.contains(&"Client is private and types/client.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert_eq!(lines.len(), 3, "not Note (it stays here), not Client.name (Client is said): {:?}", lines);
        assert!(w161.iter().all(|x| x.code == "W161" && x.level == Level::Warning));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn w162_names_shown_actions_that_lean_on_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: c\nprivate: true\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
            ("types/project.yaml", "entity: Project\ndescription: p\nproperties:\n  project_id: { type: string, key: true, description: id }\n"),
            ("functions/notify.yaml", "function: notify_client\ndescription: Tell the client.\nprivate: true\nruns: { kind: manual }\n"),
            ("functions/log.yaml", "function: log_work\ndescription: Log it.\nruns: { kind: manual }\n"),
            ("actions/book_session.yaml", "action: book_session\ndescription: Book a session.\ninputs: { client: Client, project: Project }\ndoes: notify_client\n"),
            ("actions/close_project.yaml", "action: close_project\ndescription: Close it.\ninputs: { project: Project }\ndoes: log_work\n"),
            ("actions/bill_client.yaml", "action: bill_client\ndescription: Bill them.\nprivate: true\ninputs: { client: Client }\n"),
            ("actions/follow_up.yaml", "action: follow_up\ndescription: Follow up.\ninputs: { who: Client | Project }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let w162 = leaning_on_private(&ont, &s);
        let on = |a: &str| w162.iter().find(|x| x.subject.as_ref().is_some_and(|s| s.name == a)).map(|x| x.message.clone());
        assert_eq!(on("book_session").as_deref(), Some("Action book_session is shown and leans on private definitions, which agents read as `(private)`: input `client` takes Client; `does:` names notify_client. Mark book_session `private: true` too if it should be hidden."));
        assert_eq!(on("follow_up").as_deref(), Some("Action follow_up is shown and leans on private definitions, which agents read as `(private)`: input `who` takes Client. Mark follow_up `private: true` too if it should be hidden."));
        assert_eq!(w162.len(), 2, "not close_project (nothing private), not bill_client (private itself): {:?}", w162);
        assert!(w162.iter().all(|x| x.code == "W162" && x.level == Level::Warning && x.file.starts_with("actions/")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn visible_answers_by_what_the_caller_may_see() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: c\nprivate: true\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
            ("fields/contact.yaml", "field_set: contact\ndescription: How to reach someone.\nprivate: true\nproperties:\n  phone: { type: string, description: p }\n"),
        ]);
        let s = PrivateSet::of(&compile(&d));
        assert!(!s.visible(Kind::Entity, "Client", false));
        assert!(s.visible(Kind::Entity, "Client", true));
        assert!(!s.visible(Kind::Field, "contact.phone", false), "a field of a private field set is shown with it or not at all");
        assert!(s.entry(Kind::Field, "contact.phone").is_none(), "it is not in the set by itself");
        assert!(s.visible(Kind::Entity, "Nobody", false), "a name that isn't private is shown");
        assert_eq!(not_shown("Client"), "Client is private here. Ask with include_private: true on a local connection.");
        assert_eq!(Kind::parse("field_set"), Some(Kind::FieldSet));
        assert_eq!(Kind::parse("Entities"), Some(Kind::Entity));
        assert_eq!(Kind::parse("sources"), Some(Kind::Source));
        assert_eq!(Kind::parse("sub-area"), Some(Kind::Area));
        let _ = std::fs::remove_dir_all(&d);
    }
}
