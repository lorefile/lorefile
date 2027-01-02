//! Private definitions (format 5 spec, part B): the private set from `private: true`, the
//! `private/` folder and a `uses:` line, what follows a private definition, and what a shared file
//! needs from `private/` (E041). Filled by build step 5b; wired by step 9.
//!
//! Private changes what is shown, never what a check answers: nothing here runs a rule or changes
//! a verdict. It says which definitions are private, why, and whether a reader may see one.

use crate::loader::{self, Overrides};
use crate::ontology::{snake, Kind as OKind, Ontology, Relationship};
use crate::schema::{Constraint, Decision, PropertySpec, UseSpec, AREA_SEP};
use crate::validate::{Diag, Level, Subject};
use indexmap::IndexMap;
use serde_yaml::Value as Yaml;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The folder whose files never leave this computer: everything in it is private, with or without
/// the key, and Share never pushes it.
pub const FOLDER: &str = "private/";

/// What a reader who may not see a private definition reads in its place: an action's input, a
/// link's other end, a neighbour.
pub const PLACEHOLDER: &str = "(private)";

/// What such a reader reads where a kind picks its rows by a private field (`Ontology::where_said`): not which field,
/// nor the value.
pub const PICKED: &str = "a private field has a certain value";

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
    /// A known question (preview `known-questions@1`): private when it says so, or when it uses a
    /// private definition.
    Question,
}

impl Kind {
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
            Kind::Question => "known question",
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
            "question" | "known question" => Some(Kind::Question),
            _ => None,
        }
    }

    /// The private kind of a search hit's kind; an owner is never private (it is a person).
    /// The private kind of a search hit's `kind` as an answer writes it (`type`, `relationship`,
    /// `constraint`, `term`, `field_set`, …); an owner is never private.
    pub fn of_hit_word(k: &str) -> Option<Kind> {
        Some(match k {
            "type" => Kind::Entity,
            "relationship" => Kind::Link,
            "constraint" => Kind::Guardrail,
            "action" => Kind::Action,
            "source" => Kind::Source,
            "term" => Kind::Word,
            "metric" => Kind::Metric,
            "function" => Kind::Function,
            "area" => Kind::Area,
            "field_set" => Kind::FieldSet,
            "question" => Kind::Question,
            _ => return None,
        })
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
    /// The entities whose binding or sample reads a private source, as `public_view` drops it: their decisions
    /// (`binding`, `sample`) are as private as the binding (0.4.21 review).
    hidden_bindings: HashSet<String>,
    /// A private guardrail's name as people write it, by its id: the last guard takes it out of any text, also where
    /// the space it guards no longer holds the guardrail (a named release keeps nothing of `private/`, 0.4.23 review).
    guardrail_names: std::collections::HashMap<String, String>,
}

impl PrivateSet {
    /// The private set of a compiled space: each link's key is the compiled link's `private`.
    pub fn of(ont: &Ontology) -> PrivateSet {
        Self::build(ont, &|r: &Relationship| r.private)
    }

    /// The private set, with each link's `private:` key given by `link_key` (a test reads it some
    /// other way).
    #[cfg(test)]
    pub fn with_link_keys(ont: &Ontology, link_key: &dyn Fn(&Relationship) -> bool) -> PrivateSet {
        Self::build(ont, link_key)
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

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Everything `other` holds private, added to this set (what is here keeps its reason). A named release is
    /// read with main's set joined to its own (0.4.23): a release keeps nothing from `private/`, and it holds the
    /// old, public text of a definition made private since, so main's set is what guards it.
    pub fn join(&mut self, other: &PrivateSet) {
        for (item, entry) in other.items.iter() {
            if !self.items.contains_key(item) {
                if item.kind == Kind::Word {
                    self.words.insert(item.name.to_lowercase());
                }
                self.items.insert(item.clone(), entry.clone());
            }
        }
        self.hidden_bindings.extend(other.hidden_bindings.iter().cloned());
        for (id, n) in &other.guardrail_names {
            self.guardrail_names.entry(id.clone()).or_insert_with(|| n.clone());
        }
    }

    /// A short print of what is private (kinds and names, words, hidden bindings), for a cache that must be read
    /// again when it changes.
    pub fn print(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut items: Vec<&Item> = self.items.keys().collect();
        items.sort();
        items.hash(&mut h);
        let mut hidden: Vec<&String> = self.hidden_bindings.iter().collect();
        hidden.sort();
        hidden.hash(&mut h);
        // a private guardrail renamed on main: the last guard takes out its new name
        let mut named: Vec<(&String, &String)> = self.guardrail_names.iter().collect();
        named.sort();
        named.hash(&mut h);
        h.finish()
    }

    /// Whether an entity's binding (or sample) reads a private source, so it is hidden with it (0.4.21 review).
    pub fn binding_hidden(&self, entity: &str) -> bool {
        self.hidden_bindings.contains(entity.trim())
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

    fn build(ont: &Ontology, link_key: &dyn Fn(&Relationship) -> bool) -> PrivateSet {
        let bases = bases_of(ont);
        let mark = |file: &str, key: bool| marked(&bases, file, key);
        let mut s = PrivateSet::default();

        // 1. what is marked: the key, the folder, a private base
        let manifest_file = match &ont.own_manifest {
            Some((name, _)) => name.clone(),
            None => loader::manifest_rel(&ont.root, &Overrides::new()).to_string(),
        };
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
                // a field an extension adds (#71) is written in this space's file, not the base's
                let file = t.added.get(f).unwrap_or(&t.file);
                if let Some(w) = mark(file, spec.normalize().private) {
                    s.add(Item::new(Kind::Field, format!("{}.{}", t.name, f)), w, file, Some(ent.clone()));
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
        for q in ont.questions.values() {
            if let Some(w) = mark(&q.file, q.private) {
                s.add(Item::new(Kind::Question, q.name.clone()), w, &q.file, None);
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

        // nothing marked: nothing follows (validate asks this of every space, so it stops here)
        if s.items.is_empty() && !decided_lists(ont).iter().any(|(_, _, list)| list.iter().any(|d| d.private)) {
            return s;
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
        // a field set it includes, and every field it takes from a private field set (0.4.35)
        loop {
            let mut more: Vec<(Item, Item, String)> = Vec::new();
            for t in ont.types.values() {
                for f in t.properties.keys() {
                    let item = Item::new(Kind::Field, format!("{}.{}", t.name, f));
                    if s.has_item(&item) {
                        continue;
                    }
                    let set = t.from_set.get(f).and_then(|n| ont.field_set(n)).map(|fs| Item::new(Kind::FieldSet, fs.name.clone())).filter(|i| s.has_item(i));
                    if let Some(origin) = set.or_else(|| copied_from(ont, &t.name, f).map(|o| Item::new(Kind::Field, o)).filter(|o| s.has_item(o))) {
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

        // 5b. a word for a private field (0.4.21: `means: Client.onboarding_contact`), its entity's private fields too
        for g in ont.glossary.iter().filter(|g| g.means.contains('.')) {
            let Some((e, f)) = ont.word_field(&g.means) else { continue };
            let field = Item::new(Kind::Field, format!("{}.{}", e, f));
            if s.has_item(&field) {
                s.add(Item::new(Kind::Word, g.term.clone()), Why::With(field), g.file_or_default(), None);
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

        // a binding or a sample that reads a private source is hidden with it, its decisions too
        for t in ont.types.values() {
            if t.source.iter().chain(t.sample.iter()).any(|b| s.is_private(Kind::Source, b.connection.trim())) {
                s.hidden_bindings.insert(t.name.clone());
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
        // 9. a known question that uses a private definition, or runs on a private source, is private
        for q in ont.questions.values() {
            let item = Item::new(Kind::Question, q.name.clone());
            if s.has_item(&item) {
                continue;
            }
            let by = crate::questions::used(ont, q).into_iter().find_map(|u| {
                let i = match &u {
                    crate::questions::Used::Entity(e) => Item::new(Kind::Entity, e.clone()),
                    crate::questions::Used::Field(e, f) => Item::new(Kind::Field, format!("{e}.{f}")),
                    crate::questions::Used::Link(e, l) => Item::new(Kind::Link, format!("{e}.{l}")),
                    crate::questions::Used::Metric(m) => Item::new(Kind::Metric, m.clone()),
                    crate::questions::Used::Function(f) => Item::new(Kind::Function, f.clone()),
                };
                s.is_private(i.kind, &i.name).then_some(i)
            });
            // the run's source, or (0.4.37) any source one of its steps calls
            let by = by.or_else(|| q.run.as_ref().and_then(|r| r.connections().into_iter().map(|c| Item::new(Kind::Source, c)).find(|i| s.is_private(i.kind, &i.name))));
            if let Some(i) = by {
                s.add(item.clone(), Why::With(i), &q.file, None);
                // its decisions are private with it, as step 8 makes a private definition's (0.4.22 review)
                for n in 1..=q.decided.len() {
                    s.add(Item::new(Kind::Decision, decision_name(Kind::Question, &q.name, n)), Why::With(item.clone()), &q.file, Some(item.clone()));
                }
            }
        }
        // each private guardrail's name as people write it, for the last guard (`Scrub::new`)
        let names: Vec<(String, String)> = s.items.keys().filter(|i| i.kind == Kind::Guardrail).filter_map(|i| ont.constraints.get(&i.name).map(|c| (i.name.clone(), c.name.clone()))).collect();
        s.guardrail_names.extend(names);
        s
    }
}

/// What a change that names a private definition is refused with, to a caller who may not see it
/// (M9): `propose_patch`, `propose_change`, `propose_bundle`, `learn_run`, `learn_file`, and the
/// library's `plan` and `propose`. A read answers such a name as one that isn't there (#36).
pub fn not_shown(name: &str) -> String {
    format!("{}{}", name, NOT_SHOWN_TAIL)
}

/// The end of `not_shown`'s sentence: an answer that is this refusal names what the caller asked
/// for, and is left as it is.
pub const NOT_SHOWN_TAIL: &str = " is private here. Ask with include_private: true on a local connection.";

/// Said at the end of an unknown-name answer in a space that keeps private definitions, to a
/// caller who didn't ask to see them (#36): the same for a private name and a made-up one, so it
/// confirms nothing; `summary` already says the space keeps some.
pub const MAYBE_PRIVATE: &str = "If it may be private, ask with include_private: true on a local connection.";
/// `MAYBE_PRIVATE` as the command line says it.
pub const MAYBE_PRIVATE_CLI: &str = "If it may be private, ask with --include-private.";

/// `text` then `hint`, as one answer: the end of `text` trimmed, a `.` added when it doesn't end
/// with one, a space, and the hint. An empty hint gives `text` unchanged.
pub fn with_hint(text: &str, hint: &str) -> String {
    if hint.is_empty() {
        return text.to_string();
    }
    let t = text.trim_end();
    format!("{}{} {}", t, if t.ends_with('.') { "" } else { "." }, hint)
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

/// The private definitions that leave this computer with the files that do: Push, Sync, a one-file
/// export. Each says `private: true` in a file outside `private/`. `uses/<base>/…` is the name a base's
/// file is shown by, and it stays where the base is; but the space may have a folder of that name (a copy
/// made by importing a space built on packs has one), so `has` is asked whether the file really lies there.
/// In one that does, whatever hides a definition counts: where a file lies hides it from readers only. A
/// part (a field, a decision, a sub-area) whose definition is listed too is left out.
pub fn leaving(set: &PrivateSet, has: impl Fn(&str) -> bool) -> Vec<(&Item, &Entry)> {
    let leaves = |e: &Entry| {
        let f = norm(&e.file);
        !f.is_empty() && !f.starts_with(FOLDER) && if f.starts_with("uses/") { !matches!(e.why, Why::With(_)) && has(&f) } else { e.why == Why::Key }
    };
    let all: Vec<(&Item, &Entry)> = set.iter().filter(|(_, e)| leaves(e)).collect();
    let listed: HashSet<&Item> = all.iter().map(|(i, _)| *i).collect();
    all.iter().filter(|(_, e)| !e.on.as_ref().is_some_and(|o| listed.contains(o))).copied().collect()
}

/// `leaving` with the files of a compiled space: `Ontology::files` are those in its folder, never a base's.
pub fn leaving_with<'s>(ont: &Ontology, set: &'s PrivateSet) -> Vec<(&'s Item, &'s Entry)> {
    let there: HashSet<String> = ont.files.iter().map(|f| norm(f)).filter(|f| f.starts_with("uses/")).collect();
    leaving(set, |f| there.contains(f))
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
    // a known question's decisions (preview `known-questions@1`, 0.4.22 review): private as any other's
    for q in ont.questions.values() {
        out.push((Item::new(Kind::Question, q.name.clone()), q.file.clone(), &q.decided));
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
                // a space in a bucket or a host reads nothing beside it (`rules::alone`)
                if crate::rules::is_alone(root) {
                    continue;
                }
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
        out.push(Base { label, at, private, areas });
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
/// this space's. For a space kept in a store (#72), as it was loaded: the set made from this is kept
/// for as long as the space is, so it is never made from a read that failed.
fn own_area_names(ont: &Ontology) -> Option<HashSet<String>> {
    let text = match &ont.own_manifest {
        Some((_, text)) => text.clone(),
        None => std::fs::read_to_string(ont.root.join(loader::manifest_rel(&ont.root, &Overrides::new()))).ok()?,
    };
    let v: Yaml = serde_yaml::from_str(&text).ok()?;
    Some(v.get("areas").or_else(|| v.get("domains")).and_then(|l| l.as_sequence()).into_iter().flatten().filter_map(|d| d.get("name").and_then(|n| n.as_str())).map(str::to_string).collect())
}

// ---------- what a caller who may not see private definitions reads (step 9) ----------

/// Whether `name` (as written, any case, `Client?`) is an entity that is private.
fn entity_private(ont: &Ontology, set: &PrivateSet, name: &str) -> bool {
    let n = name.trim().trim_end_matches('?').trim();
    match ont.type_(n) {
        Some(t) => set.is_private(Kind::Entity, &t.name),
        None => set.is_private(Kind::Entity, n),
    }
}

/// A list of decisions with the private ones taken out, each judged by its place as written
/// (`decision_name` counts from 1).
fn public_decisions(set: &PrivateSet, kind: Kind, owner: &str, list: &mut Vec<Decision>) {
    if list.is_empty() {
        return;
    }
    let mut n = 0;
    list.retain(|_| {
        n += 1;
        !set.is_private(Kind::Decision, &decision_name(kind, owner, n))
    });
}

/// An input's type with each private entity read as `(private)`: `Client?` → `(private)?`.
fn public_input(ont: &Ontology, set: &PrivateSet, spec: &str) -> String {
    let mut s = crate::schema::InputSpec::parse(spec);
    if !s.entities.iter().any(|e| entity_private(ont, set, e)) {
        return spec.to_string();
    }
    for e in s.entities.iter_mut() {
        if entity_private(ont, set, e) {
            *e = PLACEHOLDER.to_string();
        }
    }
    s.entities.dedup();
    s.text()
}

/// A `does:` with each private function's name read as `(private)`.
fn public_does(set: &PrivateSet, v: &mut Yaml) {
    match v {
        Yaml::String(s) if set.is_private(Kind::Function, s.trim()) => *s = PLACEHOLDER.to_string(),
        Yaml::Sequence(l) => l.iter_mut().for_each(|x| public_does(set, x)),
        Yaml::Mapping(m) => {
            for (k, x) in m.iter_mut() {
                if k.as_str() == Some("function") || matches!(x, Yaml::Sequence(_) | Yaml::Mapping(_)) {
                    public_does(set, x);
                }
            }
        }
        _ => {}
    }
}

/// A field's own decisions, the private ones out.
fn public_field_decisions(set: &PrivateSet, owner: &str, spec: &mut PropertySpec) {
    if let PropertySpec::Full(p) = spec {
        public_decisions(set, Kind::Field, owner, &mut p.decided);
    }
}

/// The space as a caller who may not see private definitions reads it (format 5 spec, B5): every
/// private definition taken out, and what is shown and leans on one reads `(private)` in its place
/// (an action's input, a `does:`, a function's input or output). The grades are the whole space's,
/// narrowed to what is shown. Private changes what is shown, never what a check answers: checks
/// run on the whole space, never on this.
pub fn public_view(ont: &Ontology, set: &PrivateSet) -> Ontology {
    let hid = |k: Kind, n: &str| set.is_private(k, n);
    let ent = |n: &str| entity_private(ont, set, n);
    // the keys each shown entity's rows carry for a private field or link
    let mut of_kinds = OfKinds::new(ont, set);
    let keys: HashMap<String, Vec<String>> = ont.types.keys().filter(|n| !hid(Kind::Entity, n)).map(|n| (n.clone(), of_kinds.hidden_columns(n))).filter(|(_, c)| !c.is_empty()).collect();
    ont.copy_with(|o| {
        // areas, and the entities they list
        o.manifest.domains.retain(|d| !hid(Kind::Area, &d.name));
        for d in o.manifest.domains.iter_mut() {
            let top = d.name.clone();
            d.areas.retain(|s| !hid(Kind::Area, &format!("{}/{}", top, s.name)));
            d.types.retain(|e| !ent(e));
        }
        // entities: their private fields, links, rows' private values, decisions, waivers
        o.types.retain(|n, _| !hid(Kind::Entity, n));
        let sets_hidden: HashSet<String> = ont.field_sets.keys().filter(|n| hid(Kind::FieldSet, n)).map(|n| n.to_lowercase()).collect();
        for t in o.types.values_mut() {
            let name = t.name.clone();
            let field_hid = |f: &str| hid(Kind::Field, &format!("{}.{}", name, f));
            let gone: Vec<String> = t.properties.keys().filter(|f| field_hid(f)).cloned().collect();
            // and the keys its rows carry for a private link (S1)
            let columns = keys.get(&name).cloned().unwrap_or_default();
            t.properties.retain(|f, _| !field_hid(f));
            t.inherited.retain(|f, _| !field_hid(f));
            t.from_set.retain(|f, _| !field_hid(f));
            for (f, spec) in t.properties.iter_mut() {
                public_field_decisions(set, &format!("{}.{}", name, f), spec);
            }
            t.relationships.retain(|r, _| !hid(Kind::Link, &format!("{}.{}", name, r)));
            if t.parent.as_ref().is_some_and(|p| ent(p)) || t.extends_name().is_some_and(|p| ent(&p)) {
                t.parent = None;
                t.extends = None;
                t.where_ = None;
                t.where_all.clear();
                t.rows_of = None;
            }
            // a private field it picks its rows by: neither which one nor the value (`where_all` keeps them, for its rows are
            // still picked by them here, and is never written out: `Ontology::where_said`)
            if let Some(w) = t.where_.as_mut() {
                let of: Vec<&String> = [Some(&name), t.rows_of.as_ref()].into_iter().flatten().filter_map(|n| keys.get(n)).flatten().collect();
                let all = w.len();
                w.retain(|f, _| !of.iter().any(|c| c.eq_ignore_ascii_case(f)));
                if w.len() < all {
                    w.insert(PLACEHOLDER.to_string(), crate::schema::OneOrMany::One(Yaml::String(PLACEHOLDER.to_string())));
                }
            }
            t.includes.retain(|i| !sets_hidden.contains(&i.set().trim().to_lowercase()));
            let source_hid = |s: &crate::schema::TypeSource| hid(Kind::Source, s.connection.trim());
            if t.source.as_ref().is_some_and(source_hid) {
                t.source = None;
            }
            if t.sample.as_ref().is_some_and(source_hid) {
                t.sample = None;
            }
            t.copies.retain(|c| !hid(Kind::Source, c.connection.trim()));
            for b in t.source.iter_mut().chain(t.sample.iter_mut()) {
                b.columns.retain(|f, _| !gone.contains(f));
                b.convert.retain(|f, _| !gone.contains(f));
            }
            let stays = |f: &str| !gone.iter().any(|g| g == f) && !columns.iter().any(|c| c.eq_ignore_ascii_case(f));
            if t.instances.iter().any(|row| row.keys().any(|f| !stays(f))) {
                o.written.insert(name.clone(), t.instances.clone());
                t.instances.iter_mut().for_each(|row| row.retain(|f, _| stays(f)));
            }
            t.waivers.retain(|w| !hid(Kind::Guardrail, w.rule.trim()));
            public_decisions(set, Kind::Entity, &name, &mut t.decided);
        }
        for k in o.kind_problems.iter_mut().filter(|k| says_picked_value(set, k.code, &k.entity, &k.message)) {
            k.message = held_back_diag(true).to_string();
        }
        o.odd_marks.retain(|(t, f, _)| !hid(Kind::Entity, t) && !hid(Kind::Field, &format!("{}.{}", t, f)));
        // links
        o.relationships.retain(|r| !hid(Kind::Link, &r.qualified()));
        for r in o.relationships.iter_mut() {
            let q = r.qualified();
            r.properties.retain(|f, _| !hid(Kind::Field, &format!("{}.{}", q, f)));
            if let Some(s) = r.source.as_mut() {
                s.columns.retain(|f, _| !hid(Kind::Field, &format!("{}.{}", q, f)));
            }
            for (f, p) in r.properties.iter_mut() {
                public_decisions(set, Kind::Field, &format!("{}.{}", q, f), &mut p.decided);
            }
            if r.source.as_ref().is_some_and(|s| hid(Kind::Source, s.connection.trim())) {
                r.source = None;
            }
            public_decisions(set, Kind::Link, &q, &mut r.decided);
        }
        // field sets
        o.field_sets.retain(|n, _| !hid(Kind::FieldSet, n));
        for fs in o.field_sets.values_mut() {
            let name = fs.name.clone();
            fs.properties.retain(|f, _| !hid(Kind::Field, &format!("{}.{}", name, f)));
            for (f, spec) in fs.properties.iter_mut() {
                public_field_decisions(set, &format!("{}.{}", name, f), spec);
            }
        }
        // guardrails
        o.constraints.retain(|id, _| !hid(Kind::Guardrail, id));
        for c in o.constraints.values_mut() {
            let id = c.id.clone();
            public_decisions(set, Kind::Guardrail, &id, &mut c.decided);
        }
        // actions: an input that takes a private entity reads `(private)`; checks, skips and
        // waivers of private guardrails, and effects on private links, are not shown
        o.actions.retain(|n, _| !hid(Kind::Action, n));
        for a in o.actions.values_mut() {
            let name = a.name.clone();
            let entity_of = |input: &str| ont.action(&name).and_then(|x| x.input(input)).map(|i| i.entities).unwrap_or_default();
            let link_hid = |x: &crate::schema::EdgeRef| {
                let froms = entity_of(&x.from);
                froms.iter().chain(entity_of(&x.to).iter()).any(|t| ent(t)) || ont.relationships.iter().any(|r| r.name == x.relationship && froms.iter().any(|f| ont.type_(f).is_some_and(|t| t.name == r.from)) && hid(Kind::Link, &r.qualified()))
            };
            a.effects.retain(|e| !e.create.iter().chain(e.remove.iter()).any(link_hid));
            a.inputs = a.inputs.iter().map(|(k, v)| (k.clone(), public_input(ont, set, v))).collect();
            a.checks.retain(|id| !hid(Kind::Guardrail, id.trim()));
            a.skips.retain(|k| !hid(Kind::Guardrail, k.id.trim()));
            a.waivers.retain(|w| !hid(Kind::Guardrail, w.rule.trim()));
            if let Some(d) = a.does.as_mut() {
                public_does(set, d);
            }
            public_decisions(set, Kind::Action, &name, &mut a.decided);
        }
        // metrics: a recipe that reads a private source names no source
        o.metrics.retain(|n, _| !hid(Kind::Metric, n));
        for m in o.metrics.values_mut() {
            let name = m.name.clone();
            for s in m.source.iter_mut().chain(m.variants.iter_mut().map(|v| &mut v.source)) {
                if hid(Kind::Source, s.connection.trim()) {
                    s.connection = PLACEHOLDER.to_string();
                }
            }
            public_decisions(set, Kind::Metric, &name, &mut m.decided);
        }
        // functions: an input or output of a private entity reads `(private)`
        o.questions.retain(|n, _| !hid(Kind::Question, n));
        // a kept question's private decisions are taken out, as every definition's are (0.4.22 review)
        for q in o.questions.values_mut() {
            let name = q.name.clone();
            public_decisions(set, Kind::Question, &name, &mut q.decided);
        }
        o.functions.retain(|n, _| !hid(Kind::Function, n));
        for f in o.functions.values_mut() {
            let name = f.name.clone();
            for v in f.inputs.values_mut().chain(f.outputs.values_mut()) {
                if ent(v) {
                    *v = PLACEHOLDER.to_string();
                }
            }
            if let Some(w) = f.writes_back.take() {
                let kept: Vec<crate::schema::WritesBack> = match w {
                    crate::schema::OneOrMany::One(x) => vec![x],
                    crate::schema::OneOrMany::Many(l) => l,
                }
                .into_iter()
                .filter(|x| !ent(&x.entity))
                .collect();
                f.writes_back = match kept.len() {
                    0 => None,
                    1 => kept.into_iter().next().map(crate::schema::OneOrMany::One),
                    _ => Some(crate::schema::OneOrMany::Many(kept)),
                };
            }
            public_decisions(set, Kind::Function, &name, &mut f.decided);
        }
        // sources and words
        o.sources.retain(|n, _| !hid(Kind::Source, n));
        for s in o.sources.values_mut() {
            let name = s.connection.clone();
            public_decisions(set, Kind::Source, &name, &mut s.decided);
        }
        o.glossary.retain(|g| !hid(Kind::Word, &g.term));
        for g in o.glossary.iter_mut() {
            let term = g.term.clone();
            public_decisions(set, Kind::Word, &term, &mut g.decided);
        }
        // grades: what is shown keeps the grade the whole space gives it
        let shown = |k: crate::trust::Kind, n: &str| !trust_private(set, k, n);
        o.graded.retain(shown);
        if let Some(book) = o.trust.as_mut() {
            for k in crate::trust::Kind::ALL {
                crate::trust::entries_mut(book, k).retain(|n, _| shown(k, n));
            }
            book.distinct.retain(|d| ![&d.a, &d.b].iter().any(|x| distinct_private(set, x)));
        }
        // the columns that hold a shown entity's or link's private fields: the SQL door leaves them out
        o.hidden_columns = keys;
        o.hidden_columns.extend(ont.relationships.iter().filter(|r| !hid(Kind::Link, &r.qualified())).map(|r| (r.qualified(), hidden_in_link(set, r))).filter(|(_, c)| !c.is_empty()));
        // (a kind that is left out above marks its parent's rows all the same)
        if ont.types.keys().any(|n| hid(Kind::Entity, n)) {
            o.marked_too = o.types.keys().map(|n| (n.clone(), crate::data::masked_in(ont, n))).filter(|(_, f)| !f.is_empty()).collect();
        }
        // a private name a shown definition's text mentions reads `(private)` to this caller, and
        // search, list's words and a summary's task match the text so (`Ontology::seen`)
        o.masked = Some(Scrub::new(ont, set)).filter(|s| !s.is_empty());
        // the files under private/ are not named
        o.files.retain(|f| !under_private(f));
        o.logic_files.retain(|f| !under_private(f));
        o.failed_files.retain(|(f, _)| !under_private(f));
    })
}

/// Whether the thing a `trust.yaml` entry grades is private: a binding is its entity's.
pub fn trust_private(set: &PrivateSet, k: crate::trust::Kind, n: &str) -> bool {
    use crate::trust::Kind as T;
    match k {
        T::Metric => set.is_private(Kind::Metric, n),
        T::Binding | T::Entity => set.is_private(Kind::Entity, n),
        T::Term => set.is_private(Kind::Word, n),
        T::Guardrail => set.is_private(Kind::Guardrail, n),
        T::Link => set.is_private(Kind::Link, n),
        T::Action => set.is_private(Kind::Action, n),
        T::Function => set.is_private(Kind::Function, n),
        T::Source => set.is_private(Kind::Source, n),
        T::Question => set.is_private(Kind::Question, n),
    }
}

/// Whether one side of a `distinct:` pair (`metric:name`, `entity:Name`, `term:word`) is private.
pub fn distinct_private(set: &PrivateSet, side: &str) -> bool {
    match side.split_once(':') {
        Some(("metric", n)) => set.is_private(Kind::Metric, n),
        Some(("entity", n)) => set.is_private(Kind::Entity, n),
        Some(("term", n)) => set.is_private(Kind::Word, n),
        _ => false,
    }
}

/// A one-word name's capitalised plural, as a sentence writes it: "Contact" → "Contacts", "Class"
/// → "Classes", "Company" → "Companies", "patron" → "Patrons". `None` for a name of more than one
/// word, or one that doesn't start with a letter.
pub fn capitalised_plural(name: &str) -> Option<String> {
    let n = name.trim();
    let mut chars = n.chars();
    let first = chars.next().filter(|c| c.is_alphabetic())?;
    if n.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let cap: String = first.to_uppercase().chain(chars).collect();
    let lower = cap.to_lowercase();
    let before_y = lower.strip_suffix('y').and_then(|s| s.chars().last());
    Some(if ["s", "x", "z", "ch", "sh"].iter().any(|e| lower.ends_with(e)) {
        format!("{}es", cap)
    } else if before_y.is_some_and(|c| c.is_alphabetic() && !"aeiou".contains(c)) {
        format!("{}ies", &cap[..cap.len() - 1])
    } else {
        format!("{}s", cap)
    })
}

/// Words that are never taken out of an answer, though a private definition is named so: they
/// are the answers' own keys and plain words, and taking them out would break every answer.
const NEVER_SCRUBBED: &[&str] = &[
    "action", "actions", "applies_to", "area", "areas", "by", "checks", "description", "entity", "entities", "error", "field", "fields", "file", "files", "function", "functions",
    "grade", "guardrail", "guardrails", "id", "inputs", "key", "kind", "link", "links", "message", "metric", "metrics", "name", "names", "note", "notes", "owner", "private",
    "properties", "query", "reason", "results", "rule", "rules", "source", "sources", "summary", "table", "tables", "text", "type", "types", "value", "values", "verdict", "word", "words",
];

/// The last guard on an answer for a caller who may not see private definitions: every name of a
/// private definition (an entity, a field or link by its full name, a field set, a guardrail by
/// its name (its id stays: a check's line carries it, B4), an action, a metric, a function, a source, a word in any case, an area,
/// a file under `private/`) reads `(private)` wherever it is written, in a sentence, a list or a
/// key. What the public view left out is not there to begin with; this catches a name in words
/// (a message, an error, a description that names one). A name that is also a shown definition's,
/// or one of the answers' own words, is left alone.
#[derive(Debug, Clone, Default)]
pub struct Scrub {
    exact: Option<regex::Regex>,
    any_case: Option<regex::Regex>,
    /// A private field's or link's own name (`rate`, `vetted`): taken out only of the text
    /// Lorefile writes itself about a check (notes, a check's summary, diagnostics, errors) and of
    /// keys, never of a person's prose in a shown definition (re-check of #27, R2): "The day rate
    /// card" in a description stays as written.
    names: Option<regex::Regex>,
    /// What a kind picks its rows by, where that is private. Only `picked` reads it. The longest first, so none leaves
    /// a part of another.
    picks: Vec<Pick>,
}

/// One thing kinds pick their rows by that is private: a private field's value, or any of a private kind's.
#[derive(Debug, Clone)]
struct Pick {
    /// As the whole space says it: "email is priya@acme.example".
    said: String,
    /// What stands for it.
    safe: &'static str,
    /// The kinds that pick by it, and for a private field the entities whose rows those are.
    kinds: HashSet<String>,
    of: HashSet<String>,
}

impl Scrub {
    pub fn new(ont: &Ontology, set: &PrivateSet) -> Scrub {
        if set.is_empty() {
            return Scrub::default();
        }
        // what is shown is never taken out (`shown` as written, `shown_lower` as `keep` reads it)
        let mut shown: HashSet<String> = HashSet::new();
        for t in ont.types.values().filter(|t| !set.is_private(Kind::Entity, &t.name)) {
            shown.insert(t.name.clone());
        }
        let named: [(Kind, Vec<&String>); 6] = [
            (Kind::Action, ont.actions.keys().collect()),
            (Kind::Metric, ont.metrics.keys().collect()),
            (Kind::Function, ont.functions.keys().collect()),
            (Kind::Source, ont.sources.keys().collect()),
            (Kind::Guardrail, ont.constraints.keys().collect()),
            (Kind::FieldSet, ont.field_sets.keys().collect()),
        ];
        for (k, names) in named {
            for n in names.into_iter().filter(|n| !set.is_private(k, n)) {
                shown.insert(n.to_string());
            }
        }
        for g in ont.glossary.iter().filter(|g| !set.is_private(Kind::Word, &g.term)) {
            shown.insert(g.term.clone());
        }
        for d in ont.manifest.domains.iter().filter(|d| !set.is_private(Kind::Area, &d.name)) {
            shown.insert(d.name.clone());
        }
        // and the names an answer writes as keys or words of what is shown: a shown entity's fields
        // and links, a shown field set's fields, a shown action's or function's inputs and outputs
        // (a private metric called `budget` never takes the field `budget` out of a row)
        for t in ont.types.values().filter(|t| !set.is_private(Kind::Entity, &t.name)) {
            shown.extend(t.properties.keys().filter(|f| !set.is_private(Kind::Field, &format!("{}.{}", t.name, f))).cloned());
        }
        for r in ont.relationships.iter().filter(|r| !set.is_private(Kind::Link, &r.qualified())) {
            shown.insert(r.name.clone());
            shown.extend(r.properties.keys().cloned());
        }
        for fs in ont.field_sets.values().filter(|s| !set.is_private(Kind::FieldSet, &s.name)) {
            shown.extend(fs.properties.keys().cloned());
        }
        for a in ont.actions.values().filter(|a| !set.is_private(Kind::Action, &a.name)) {
            shown.extend(a.inputs.keys().cloned());
        }
        for f in ont.functions.values().filter(|f| !set.is_private(Kind::Function, &f.name)) {
            shown.extend(f.inputs.keys().chain(f.outputs.keys()).cloned());
        }
        let shown_lower: HashSet<String> = shown.iter().map(|s| s.to_lowercase()).collect();
        let keep = |n: &str| {
            let l = n.trim().to_lowercase();
            l.chars().count() >= 3 && !shown_lower.contains(&l) && !NEVER_SCRUBBED.contains(&l.as_str())
        };
        let mut exact: Vec<String> = Vec::new();
        let mut any_case: Vec<String> = Vec::new();
        let mut own: Vec<String> = Vec::new();
        for (item, _) in set.iter() {
            match item.kind {
                Kind::Decision => {}
                Kind::Word => any_case.push(item.name.clone()),
                Kind::Area => {
                    exact.push(item.name.clone());
                    if let Some((_, sub)) = item.name.split_once(AREA_SEP) {
                        exact.push(sub.to_string());
                    }
                }
                // a check's line carries a private guardrail's id and result (B4): its name goes
                Kind::Guardrail => {
                    if let Some(n) = ont.constraints.get(&item.name).map(|c| c.name.clone()).or_else(|| set.guardrail_names.get(&item.name).cloned()) {
                        exact.push(n);
                    }
                }
                // a field or link by its full name, and by its own name, as a message or a CEL
                // error writes it (`quokkarate is not in the row`, `No such key: vetted`): one a
                // shown definition also has is left alone (`shown`)
                Kind::Field | Kind::Link => {
                    exact.push(item.name.clone());
                    if let Some((_, name)) = item.name.rsplit_once('.') {
                        own.push(name.to_string());
                    }
                }
                _ => exact.push(item.name.clone()),
            }
        }
        exact.extend(ont.files.iter().filter(|f| under_private(f)).cloned());
        exact.retain(|n| keep(n));
        any_case.retain(|n| keep(n));
        own.retain(|n| keep(n));
        // a hidden entity's or word's capitalised plural ("Contacts", "Classes"), as a sentence
        // writes it (the 0.4.3 review, sec S1), unless a shown name is written exactly so. Lower
        // case and a name inside a longer word stay as written: they are everyday words.
        exact.extend(
            set.iter()
                .filter(|(i, _)| matches!(i.kind, Kind::Entity | Kind::Word))
                .filter_map(|(i, _)| capitalised_plural(&i.name))
                .filter(|p| p.chars().count() >= 3 && !shown.contains(p) && !NEVER_SCRUBBED.contains(&p.to_lowercase().as_str())),
        );
        let build = |mut names: Vec<String>, case: bool| -> Option<regex::Regex> {
            names.iter_mut().for_each(|n| *n = n.trim().to_string());
            names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
            names.dedup();
            if names.is_empty() {
                return None;
            }
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            let alts: Vec<String> = names.iter().map(|n| format!("{}{}{}", if word(n.chars().next()) { r"\b" } else { "" }, regex::escape(n), if word(n.chars().last()) { r"\b" } else { "" })).collect();
            regex::Regex::new(&format!("{}(?:{})", if case { "" } else { "(?i)" }, alts.join("|"))).ok()
        };
        let mut picks: HashMap<(String, &'static str), Pick> = HashMap::new();
        let mut of_kinds = OfKinds::new(ont, set);
        let mut keys: HashMap<&str, Vec<String>> = HashMap::new();
        for t in ont.types.values().filter(|t| t.is_where_kind()) {
            let whole = set.is_private(Kind::Entity, &t.name);
            let of: Vec<&str> = [Some(t.name.as_str()), t.rows_of.as_deref()].into_iter().flatten().collect();
            for n in &of {
                keys.entry(n).or_insert_with(|| of_kinds.hidden_columns(n));
            }
            for (f, v) in t.where_all.iter().filter(|(f, _)| whole || of.iter().any(|n| keys[n].iter().any(|c| c.eq_ignore_ascii_case(f)))) {
                let (said, safe) = (Ontology::where_words(&IndexMap::from([(f.clone(), v.clone())])), if whole { PLACEHOLDER } else { PICKED });
                let pick = picks.entry((said.clone(), safe)).or_insert_with(|| Pick { said, safe, kinds: HashSet::new(), of: HashSet::new() });
                pick.kinds.insert(t.name.clone());
                pick.of.extend(t.rows_of.clone().filter(|_| !whole));
            }
        }
        let mut picks: Vec<Pick> = picks.into_values().collect();
        picks.sort_by(|a, b| b.said.len().cmp(&a.said.len()).then_with(|| (&a.said, a.safe).cmp(&(&b.said, b.safe))));
        Scrub { exact: build(exact, true), any_case: build(any_case, false), names: build(own, true), picks }
    }

    /// A sentence Lorefile wrote about a kind's rows (a check's "because …", W116, a review's "now picks …"), with what
    /// the kind picks them by taken out where that is private. Never for a person's words: theirs stay as written.
    /// `new` where the kind may be one a save brings, which only the entity its rows are of tells then.
    pub fn picked(&self, s: &str, new: bool) -> String {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        // each place a phrase stands whole in a text
        let places = |text: &str, phrase: &str| -> Vec<usize> { text.match_indices(phrase).map(|(i, _)| i).filter(|i| !word(text[..*i].chars().next_back()) && !word(text[i + phrase.len()..].chars().next())).collect() };
        let mut out = s.to_string();
        for p in &self.picks {
            let at = places(&out, &p.said);
            if at.is_empty() || !p.kinds.iter().chain(p.of.iter().filter(|_| new)).any(|n| !places(s, n).is_empty()) {
                continue;
            }
            for i in at.into_iter().rev() {
                out.replace_range(i..i + p.said.len(), p.safe);
            }
        }
        out
    }

    /// The same in what a save or a suggestion changes (`review::compare_whole`): each sentence about a kind's rows.
    pub fn picked_in_changes(&self, changes: &mut [serde_json::Value]) {
        for c in changes {
            for k in ["sentence", "summary", "rows"] {
                if let Some(s) = c[k].as_str().map(|s| self.picked(s, true)) {
                    c[k] = s.into();
                }
            }
        }
    }

    /// Nothing to take out: the space has no private definition.
    pub fn is_empty(&self) -> bool {
        self.exact.is_none() && self.any_case.is_none() && self.names.is_none()
    }

    /// Every private name taken out of any text, but a private field's or link's own name, which
    /// is an everyday word in a person's prose (`generated` takes that out too).
    pub fn text(&self, s: &str) -> String {
        self.apply(s, false)
    }

    /// `text`, borrowed when no private name is in it: a shown definition's text as a caller who
    /// may not see private definitions reads it, which search, `list`'s words and a summary's task
    /// match (`Ontology::seen`).
    pub fn seen<'s>(&self, s: &'s str) -> std::borrow::Cow<'s, str> {
        if self.exact.iter().chain(self.any_case.iter()).any(|re| re.is_match(s)) {
            std::borrow::Cow::Owned(self.apply(s, false))
        } else {
            std::borrow::Cow::Borrowed(s)
        }
    }

    /// `text`, and a private field's or link's own name: for the text Lorefile writes itself about
    /// a check (notes, its summary, diagnostics, a CEL error's "No such key: rate") and for names
    /// standing as names (keys, a rule's words).
    pub fn generated(&self, s: &str) -> String {
        self.apply(s, true)
    }

    fn apply(&self, s: &str, own_names: bool) -> String {
        let mut out = s.to_string();
        for re in self.exact.iter().chain(self.any_case.iter()).chain(self.names.iter().filter(|_| own_names)) {
            if re.is_match(&out) {
                out = re.replace_all(&out, PLACEHOLDER).into_owned();
            }
        }
        out
    }

    /// `text`, with each of `keep` (the caller's own words said back, as a task summary echoes its
    /// task) left as written wherever it stands: saying a guess back changed would confirm it.
    pub fn text_keeping(&self, s: &str, keep: &[String]) -> String {
        self.keeping(s, keep, false)
    }

    /// `generated`, keeping `keep` as `text_keeping` does.
    pub fn generated_keeping(&self, s: &str, keep: &[String]) -> String {
        self.keeping(s, keep, true)
    }

    fn keeping(&self, s: &str, keep: &[String], own_names: bool) -> String {
        let keep: Vec<&str> = keep.iter().map(|k| k.as_str()).filter(|k| !k.trim().is_empty()).collect();
        // a phrase kept only where it stands whole: never the middle of a longer name
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let whole_at = |hay: &str, k: &str| -> Option<usize> {
            let mut from = 0;
            while let Some(i) = hay[from..].find(k) {
                let at = from + i;
                let before = !word(k.chars().next()) || !word(hay[..at].chars().next_back());
                let after = !word(k.chars().last()) || !word(hay[at + k.len()..].chars().next());
                if before && after {
                    return Some(at);
                }
                from = at + k.chars().next().map(char::len_utf8).unwrap_or(1);
            }
            None
        };
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while !rest.is_empty() {
            match keep.iter().filter_map(|k| whole_at(rest, k).map(|i| (i, *k))).min_by_key(|(i, k)| (*i, std::cmp::Reverse(k.len()))) {
                Some((i, k)) => {
                    out.push_str(&self.apply(&rest[..i], own_names));
                    out.push_str(k);
                    rest = &rest[i + k.len()..];
                }
                None => {
                    out.push_str(&self.apply(rest, own_names));
                    break;
                }
            }
        }
        out
    }

    /// Every name in an answer read as `(private)`, but a row's values and the caller's own words
    /// (`DATA_KEYS`): ordinary data that happens to read like a private name stays as it is (S5).
    pub fn json(&self, j: serde_json::Value) -> serde_json::Value {
        self.json_with(j, true, &[])
    }

    /// `json`, with the rows too when `data` is false (the rows of the ontology's own tables,
    /// `nodes`, `constraints` and the rest, are definitions, not data), and each of `keep` (the
    /// caller's own words: a file's column names it sent) left as written.
    pub fn json_with(&self, j: serde_json::Value, data: bool, keep: &[String]) -> serde_json::Value {
        if self.is_empty() {
            return j;
        }
        self.json_in(j, data, keep, false)
    }

    /// `json_with` over a value: `generated` when it is text Lorefile writes itself (under one of
    /// `GENERATED_KEYS`), `text` for the rest; a key is a name, so it is always `generated`.
    fn json_in(&self, j: serde_json::Value, data: bool, keep: &[String], generated: bool) -> serde_json::Value {
        use serde_json::Value as J;
        let say = |s: &str, own: bool| if keep.is_empty() { self.apply(s, own) } else { self.keeping(s, keep, own) };
        match j {
            J::String(s) => J::String(say(&s, generated)),
            J::Array(a) => J::Array(a.into_iter().map(|x| self.json_in(x, data, keep, generated)).collect()),
            J::Object(o) => J::Object(
                o.into_iter()
                    .map(|(k, x)| if data && DATA_KEYS.contains(&k.as_str()) { (k, x) } else { let g = generated || GENERATED_KEYS.contains(&k.as_str()); (say(&k, true), self.json_in(x, data, keep, g)) })
                    .collect(),
            ),
            other => other,
        }
    }

    /// `json_with` where every text is Lorefile's own (a check's whole answer): `generated`
    /// throughout, but a row's values and the caller's own words.
    pub fn json_generated(&self, j: serde_json::Value, keep: &[String]) -> serde_json::Value {
        if self.is_empty() {
            return j;
        }
        self.json_in(j, true, keep, true)
    }

    /// An export's document with its prose read as a caller who may not see private definitions
    /// reads it, so a private name that a shown description mentions reads `(private)` ("Ask the
    /// (private) first."): the values under `PROSE_KEYS`, and a guardrail's name (an object with a
    /// `rule`). Everything else is written as the public view has it (the 0.4.3 review, ont S1): a
    /// name, a key, an IRI, an enum's values, a rule's expression, a source's settings, an inline
    /// row (`instances`), since another tool reads or runs them and `(private)` there would be a
    /// different value or rule. What `ossie::export` and `rdf::export` write from the public view
    /// (`Ontology::masked`).
    pub fn export_json(&self, j: serde_json::Value) -> serde_json::Value {
        if self.is_empty() {
            return j;
        }
        self.export_in(j, false, false)
    }

    /// `export_json` over a value: `prose` under one of `PROSE_KEYS`, `generated` under one of
    /// `GENERATED_KEYS` too, as `json_in`.
    fn export_in(&self, j: serde_json::Value, prose: bool, generated: bool) -> serde_json::Value {
        use serde_json::Value as J;
        match j {
            J::String(s) if prose => J::String(self.apply(&s, generated)),
            J::Array(a) => J::Array(a.into_iter().map(|x| self.export_in(x, prose, generated)).collect()),
            J::Object(o) => {
                let guardrail = o.contains_key("rule");
                J::Object(
                    o.into_iter()
                        .map(|(k, x)| {
                            if k == "instances" {
                                return (k, x);
                            }
                            let p = prose || PROSE_KEYS.contains(&k.as_str()) || (guardrail && k == "name");
                            let g = generated || GENERATED_KEYS.contains(&k.as_str());
                            let x = self.export_in(x, p, g);
                            (k, x)
                        })
                        .collect(),
                )
            }
            other => other,
        }
    }
}

/// The keys of an answer whose values are data, never a definition's name: a row's values (an
/// `instances` or `query` row, a check's `record`, a row's `key`, the rows a check suggests instead)
/// and the caller's own words (its name, the task it said). The last guard leaves them as they are
/// (S5): a private word is an ordinary word, and "the whale song" in a row is a row's value.
pub const DATA_KEYS: &[&str] = &["rows", "record", "key", "suggestions", "caller", "task"];

/// The keys of an answer whose values are text Lorefile writes itself, about a check or a change:
/// a private field's own name is taken out there (`Scrub::generated`), and left in a person's
/// prose (R2).
/// The keys of an export's documents whose values are prose a person wrote, or that Lorefile writes
/// about one: what `Scrub::export_json` reads as a caller who may not see private definitions reads
/// it. A description, a rationale or reason, a note, an action's side effects, a source's caveats,
/// retention and other notes in its settings.
pub const PROSE_KEYS: &[&str] = &["description", "rationale", "reason", "why", "comment", "note", "notes", "caveats", "side_effects", "lorefile:note", "retention", "feeds_from", "values_from", "tool_note", "amounts", "api_version_note"];

pub const GENERATED_KEYS: &[&str] = &["notes", "message", "error", "diagnostics", "because", "unverified"];

/// What a check line says in place of a private guardrail's message (B4): the id and the result
/// stay, the name and the words are held back.
pub fn held_back(passed: bool, error: bool) -> &'static str {
    if error {
        "(a private rule could not be worked out; ask the owner)"
    } else if passed {
        "(a private rule holds)"
    } else {
        "(a private rule stops this; ask the owner)"
    }
}

/// A check's answer for a caller who may not see private definitions (B4): the verdict, every
/// id and every result as they are; a private guardrail's line holds back its name, rule and
/// message and says `private: true`; an input that takes a private entity reads `(private)` and
/// shows no row; a private field's value is not shown. Then every private name left reads
/// `(private)` (`Scrub`). The verdict never changes.
pub fn hold_back_check(j: &mut serde_json::Value, ont: &Ontology, set: &PrivateSet, scrub: &Scrub, slots: &[String]) {
    use serde_json::json;
    if set.is_empty() {
        return;
    }
    // the words a private rule left in the summary and the notes, before its line is held back
    let mut held: Vec<(String, Option<String>)> = Vec::new();
    for list in ["results", "skipped"] {
        for r in j.get(list).and_then(|r| r.as_array()).into_iter().flatten() {
            let id = r["id"].as_str().unwrap_or("").to_string();
            if set.is_private(Kind::Guardrail, &id) && !held.iter().any(|(h, _)| *h == id) {
                held.push((id, r["error"].as_str().map(str::to_string)));
            }
        }
    }
    if !held.is_empty() {
        if let Some(s) = j["summary"].as_str().map(str::to_string) {
            j["summary"] = json!(held_back_summary(&s, &held));
        }
        if let Some(notes) = j.get_mut("notes").and_then(|n| n.as_array_mut()) {
            let kept: Vec<serde_json::Value> = notes.iter().filter_map(|n| n.as_str()).filter_map(|n| held_back_note(n, &held)).map(|n| json!(n)).collect();
            *notes = kept;
        }
    }
    if let Some(notes) = j.get_mut("notes").and_then(|n| n.as_array_mut()) {
        notes.iter_mut().for_each(|n| *n = json!(scrub.picked(n.as_str().unwrap_or(""), false)));
    }
    if let Some(results) = j.get_mut("results").and_then(|r| r.as_array_mut()) {
        for r in results.iter_mut() {
            let id = r["id"].as_str().unwrap_or("").to_string();
            if !set.is_private(Kind::Guardrail, &id) {
                continue;
            }
            let passed = r["passed"].as_bool().unwrap_or(false);
            let error = !r["error"].is_null();
            if let Some(o) = r.as_object_mut() {
                o.insert("name".into(), json!(""));
                o.insert("message".into(), json!(held_back(passed, error)));
                for k in ["rule", "rationale", "because", "upgrade", "note"] {
                    o.remove(k);
                }
                if error {
                    o.insert("error".into(), json!("could not be worked out"));
                }
                if o.contains_key("waived") {
                    o.insert("waived".into(), json!("waived for this row"));
                }
                if o.get("applies_to").and_then(|a| a.as_str()).is_some_and(|a| !a.is_empty()) {
                    o.insert("applies_to".into(), json!(PLACEHOLDER));
                }
                o.insert("private".into(), json!(true));
            }
        }
    }
    if let Some(skipped) = j.get_mut("skipped").and_then(|r| r.as_array_mut()) {
        for r in skipped.iter_mut() {
            let id = r["id"].as_str().unwrap_or("").to_string();
            if set.is_private(Kind::Guardrail, &id) {
                if let Some(o) = r.as_object_mut() {
                    o.insert("name".into(), json!(""));
                    o.insert("private".into(), json!(true));
                }
            }
        }
    }
    if let Some(inputs) = j.get_mut("inputs").and_then(|r| r.as_array_mut()) {
        for i in inputs.iter_mut() {
            let ty = i["type"].as_str().unwrap_or("").to_string();
            if entity_private(ont, set, &ty) {
                i["type"] = json!(PLACEHOLDER);
                i["record"] = json!({});
                if let Some(o) = i.as_object_mut() {
                    o.remove("checked_as");
                }
                continue;
            }
            let entity = ont.type_(&ty).map(|t| t.name.clone()).unwrap_or(ty);
            let hidden = hidden_columns(ont, set, &entity);
            if let Some(rec) = i.get_mut("record").and_then(|r| r.as_object_mut()) {
                rec.retain(|f, _| !set.is_private(Kind::Field, &format!("{}.{}", entity, f)) && !hidden.iter().any(|h| h.eq_ignore_ascii_case(f)));
            }
            if let Some(kinds) = i.get_mut("checked_as").and_then(|k| k.as_array_mut()) {
                kinds.retain(|k| !k.as_str().is_some_and(|k| entity_private(ont, set, k)));
            }
        }
    }
    // the caller's own name is said back as it was sent (S5), in `caller` and where a sentence
    // names it, and so is each word it sent where the answer repeats it (`slots`: the action, an
    // input's value, a `kinds` entity), as an unknown one would be (#36). Anywhere else a private
    // name reads `(private)`, the caller's guess or not (sec B2).
    let mut keep: Vec<String> = j["caller"]["name"].as_str().map(caller_slots).unwrap_or_default();
    keep.extend(slots.iter().cloned());
    let whole = std::mem::take(j);
    *j = scrub.json_generated(whole, &keep);
}

/// A caller's word as the answers that say it back quote it: `'word'`, `"word"` and `` `word` ``,
/// as sent and trimmed (#36). The last guard keeps a word only in its slots, so a guess sent in a
/// spare argument, or one an answer repeats, never brings a hidden name back anywhere else in that
/// answer (sec B2).
pub fn quoted(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in [word, word.trim()] {
        if w.trim().is_empty() {
            continue;
        }
        for q in ['\'', '"', '`'] {
            let s = format!("{}{}{}", q, w, q);
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// The caller's own words a task summary says back (#36): the task (as written, and as its first
/// line shows it, cut when long), and the task words it found nothing named for. MCP's `summary`
/// and the CLI's `summary --task` keep them as written.
pub fn task_slots(task: &str, text: &str) -> Vec<String> {
    let mut keep = quoted(task);
    for line in text.lines() {
        if let Some((_, rest)) = line.split_once(" · for: \"") {
            if let Some(end) = rest.rfind("\"   (") {
                keep.extend(quoted(&rest[..end]));
            }
        }
        if line.starts_with("Nothing here is named for: ") {
            keep.push(line.to_string());
        }
    }
    keep
}

/// Where a check says the caller's words back (#36): the action's name, quoted; each input's
/// value as `` `engagement` = E-1 ``, `engagement=E-1` and quoted; each `kinds` entity as
/// `` `kinds.payer` names X ``; and the caller's name (`caller_slots`).
pub fn check_slots(action: &str, inputs: &[(String, String)], kinds: &[(String, String)], caller: Option<&str>) -> Vec<String> {
    let mut out = quoted(action);
    for (k, v) in inputs {
        for v in [v.as_str(), v.trim()] {
            if v.trim().is_empty() {
                continue;
            }
            out.push(format!("`{}` = {}", k, v));
            out.push(format!("{}={}", k, v));
            out.extend(quoted(v));
        }
    }
    for (k, v) in kinds {
        out.push(format!("`kinds.{}` names {}", k, v.trim()));
    }
    out.extend(caller.map(caller_slots).unwrap_or_default());
    out
}

/// Where a check names the caller (S5): `caller "X"`, `` `X` ``, `X may call`, `X may not call`
/// and `X is not in may_be_called_by`.
pub fn caller_slots(name: &str) -> Vec<String> {
    let n = name.trim();
    if n.is_empty() {
        return Vec::new();
    }
    let mut out = quoted(n);
    out.extend([" may call", " may not call", " is not in may_be_called_by"].iter().map(|tail| format!("{}{}", n, tail)));
    out
}

/// What a diagnostic about a private definition says in place of its words, to a caller who may
/// not see it (B2): its code and level stay.
pub fn held_back_diag(error: bool) -> &'static str {
    if error {
        "A private definition has an error with this change; ask the owner."
    } else {
        "A private definition has a warning with this change; ask the owner."
    }
}

/// Whether a diagnostic (E024: "score is a whole number in Client; high isn't one") says the value a kind picks by of a field that is private.
fn says_picked_value(set: &PrivateSet, code: &str, entity: &str, message: &str) -> bool {
    code == "E024" && message.split_once(" is ").is_some_and(|(f, _)| set.is_private(Kind::Field, &format!("{}.{}", entity, f)))
}

/// A write's answer (`propose_patch`, `propose_change`, `propose_bundle`, `learn_*`) for a caller
/// who may not see private definitions (B2): its diagnostics as that caller reads the space. A
/// diagnostic about a private definition keeps its code and level and holds back its words; any
/// other names only what is shown: a private name reads `(private)` and leaves a list (`fields:
/// a, b`) or a "did you mean" it was in. Whether the change was written never changes.
pub fn hold_back_diags(j: &mut serde_json::Value, set: &PrivateSet, scrub: &Scrub) {
    use serde_json::Value as J;
    if set.is_empty() {
        return;
    }
    match j {
        J::Object(o) => {
            for (k, v) in o.iter_mut() {
                match (k.as_str(), v) {
                    // the warnings still open in what a suggestion changed (0.4.15) are diagnostics too
                    ("diagnostics" | "still_open", J::Array(list)) => {
                        // W189 exists only because two questions ask the same: held back, it would still say so
                        list.retain(|d| !(d["code"] == "W189" && same_as_private(d, set)));
                        for d in list.iter_mut() {
                            hold_back_diag(d, set, scrub);
                        }
                    }
                    (_, v) => hold_back_diags(v, set, scrub),
                }
            }
        }
        J::Array(a) => a.iter_mut().for_each(|x| hold_back_diags(x, set, scrub)),
        _ => {}
    }
}

/// Whether a W189 ("known questions a and b ask the same thing") names a private question (0.4.22 review).
fn same_as_private(d: &serde_json::Value, set: &PrivateSet) -> bool {
    d["message"].as_str().and_then(|m| m.strip_prefix("known questions ")).and_then(|m| m.split_once(" ask the same thing")).and_then(|(two, _)| two.split_once(" and ")).is_some_and(|(a, b)| set.is_private(Kind::Question, a.trim()) || set.is_private(Kind::Question, b.trim()))
}

/// One diagnostic, as `hold_back_diags` says it.
fn hold_back_diag(d: &mut serde_json::Value, set: &PrivateSet, scrub: &Scrub) {
    use serde_json::json;
    let kind = match d["subject"]["kind"].as_str().unwrap_or("") {
        "entity" | "type" => Some(Kind::Entity),
        "guardrail" | "constraint" => Some(Kind::Guardrail),
        "action" => Some(Kind::Action),
        "metric" => Some(Kind::Metric),
        "function" => Some(Kind::Function),
        "source" => Some(Kind::Source),
        "term" | "word" => Some(Kind::Word),
        "question" => Some(Kind::Question),
        _ => None,
    };
    let name = d["subject"]["name"].as_str().unwrap_or("").to_string();
    // W189 names two known questions and quotes what both ask: held back whole when either is private (0.4.22 review)
    let pair_private = same_as_private(d, set);
    // a diagnostic about a link (W135, W172: "link `Order.refunds` …") is the link's, whose subject is its
    // start: a private link's is held back whole, its two ends included (0.4.14 review)
    let link = d["message"].as_str().and_then(|m| m.strip_prefix("link `")).and_then(|m| m.split('`').next()).map(str::to_string);
    // W194 on a link's field ("link `Order.refunds`'s field reason's description …", 0.4.24) is that field's: held back
    // whole when the field is private, though the link is shown (0.4.24 review, B1)
    let link_field = d["message"].as_str().and_then(|m| m.strip_prefix("link `")).and_then(|m| m.split_once("`'s field ")).map(|(l, rest)| format!("{}.{}", l, rest.split("'s ").next().unwrap_or("")));
    // a warning about a decision on a field or a link (W139, W181, W184: "the open entry on field Client.fee …") has the
    // entity as its subject and quotes the entry: held back whole when that field or link is private (0.4.21 review)
    let part = d["message"].as_str().and_then(|m| m.strip_prefix("the open entry on ").or_else(|| m.strip_prefix("the decision on "))).and_then(|rest| {
        [("field ", Some(Kind::Field)), ("link ", Some(Kind::Link)), ("binding ", None), ("sample ", None)].into_iter().find_map(|(w, k)| rest.strip_prefix(w).map(|r| (k, r.split(|c: char| c.is_whitespace() || c == ':').next().unwrap_or("").to_string())))
    });
    // `None` is a binding or a sample: hidden when it reads a private source
    let part_private = |(k, n): (Option<Kind>, String)| match k {
        Some(k) => set.is_private(k, &n),
        None => set.binding_hidden(&n),
    };
    let private = kind.is_some_and(|k| set.is_private(k, &name)) || pair_private || link.is_some_and(|l| set.is_private(Kind::Link, &l)) || link_field.is_some_and(|f| set.is_private(Kind::Field, &f)) || part.is_some_and(part_private) || d["file"].as_str().is_some_and(under_private);
    // a warning about one field's marks (W129, W200: "`Pro.email` is …") is that field's: held back whole when it is private
    let private = private || (matches!(d["code"].as_str(), Some("W129" | "W200")) && d["message"].as_str().and_then(|m| m.strip_prefix('`')).and_then(|m| m.split('`').next()).is_some_and(|f| set.is_private(Kind::Field, f)));
    let private = private || says_picked_value(set, d["code"].as_str().unwrap_or(""), &name, d["message"].as_str().unwrap_or(""));
    let Some(o) = d.as_object_mut() else { return };
    if private {
        let error = o.get("level").and_then(|l| l.as_str()) == Some("error");
        o.insert("message".into(), json!(held_back_diag(error)));
        o.remove("subject");
        o.remove("pair");
        if o.get("file").and_then(|f| f.as_str()).is_some_and(under_private) {
            o.insert("file".into(), json!(PLACEHOLDER));
        }
        return;
    }
    if let Some(m) = o.get("message").and_then(|m| m.as_str()).map(str::to_string) {
        let m = if o["code"] == "W116" { scrub.picked(&m, true) } else { m };
        o.insert("message".into(), json!(shown_only(&scrub.generated(&m))));
    }
}

/// A message with each `(private)` the last guard left taken out of the list or the "did you
/// mean" it stands in: "fields: amount, (private), hours" → "fields: amount, hours".
pub fn shown_only(message: &str) -> String {
    static GUESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\s*\(did you mean [^?]*\(private\)[^?]*\?\)|;?\s*did you mean [^?]*\(private\)[^?]*\?").unwrap());
    if !message.contains(PLACEHOLDER) {
        return message.to_string();
    }
    let mut out = message.to_string();
    for (from, to) in [(", (private)", ""), ("(private), ", ""), ("`(private)`, ", ""), (", `(private)`", "")] {
        while out.contains(from) {
            out = out.replace(from, to);
        }
    }
    GUESS.replace_all(&out, "").into_owned()
}

/// Whether `text` names `id` as a whole word (`EN-009`, not `EN-0091`).
fn names_id(text: &str, id: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let mut from = 0;
    while let Some(i) = text[from..].find(id) {
        let at = from + i;
        if !word(text[..at].chars().next_back()) && !word(text[at + id.len()..].chars().next()) {
            return true;
        }
        from = at + id.len();
    }
    false
}

/// A check's summary with each private rule's words held back (B1): "EN-009 could not be
/// evaluated (found no matching overload …)" reads "EN-009 could not be worked out". The ids and
/// the verdict stay (B4).
pub fn held_back_summary(summary: &str, held: &[(String, Option<String>)]) -> String {
    let mut out = summary.to_string();
    for (id, error) in held {
        if let Some(e) = error {
            out = out.replace(&format!("{} could not be evaluated ({})", id, e), &format!("{} could not be worked out", id));
        }
    }
    out
}

/// A check's note with its private rules held back (B1), or `None` when nothing is left of it. A
/// note that ends by naming the rules that read a field ("… (EN-001, EN-009 read it)") keeps the
/// shown rules and drops the private ones, and goes when only private ones read it (the field is
/// then one only a private rule reads, often a private field); any other note about a private
/// rule goes whole.
pub fn held_back_note(note: &str, held: &[(String, Option<String>)]) -> Option<String> {
    let named: Vec<&String> = held.iter().map(|(id, _)| id).filter(|id| names_id(note, id)).collect();
    if named.is_empty() {
        return Some(note.to_string());
    }
    for tail in [" reads it)", " read it)"] {
        let Some(body) = note.strip_suffix(tail) else { continue };
        let Some(open) = body.rfind(" (") else { continue };
        let ids: Vec<&str> = body[open + 2..].split(", ").map(str::trim).collect();
        if ids.iter().any(|x| x.is_empty() || x.contains(' ')) {
            continue;
        }
        let kept: Vec<&str> = ids.iter().copied().filter(|x| !named.iter().any(|n| n.as_str() == *x)).collect();
        if kept.is_empty() {
            return None;
        }
        let words = &body[..open];
        if held.iter().any(|(id, _)| names_id(words, id)) {
            return None;
        }
        return Some(format!("{} ({} {} it)", words, kept.join(", "), if kept.len() == 1 { "reads" } else { "read" }));
    }
    None
}

/// Keys of an op whose values are words a person reads, never names: not looked at.
const OP_WORDS: &[&str] = &["description", "text", "reason", "rationale", "statement", "note", "caveats", "side_effects", "rule", "sql", "filter", "measure", "why", "label", "evidence_step", "notes", "when"];

/// The private definition a value names, as `describe` would name it: an entity, a field set, an
/// action, a metric, a function, a source, a guardrail, a word, a link or field by its full name,
/// an area, or an entity inside an input's type (`Client?`, `A | Client`).
pub fn names_private(ont: &Ontology, set: &PrivateSet, v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() || v.len() > 200 {
        return None;
    }
    // said back as it was asked: a word that means a private entity never names the entity (S3)
    if entity_private(ont, set, v) {
        return Some(v.trim_end_matches('?').trim().to_string());
    }
    for k in [Kind::FieldSet, Kind::Action, Kind::Metric, Kind::Function, Kind::Source, Kind::Guardrail, Kind::Word, Kind::Link, Kind::Field, Kind::Question] {
        if set.is_private(k, v) {
            return Some(v.to_string());
        }
    }
    if v.contains('/') || ont.manifest.domains.iter().any(|d| d.name.eq_ignore_ascii_case(v)) {
        let path = area_path(v);
        if set.items.keys().any(|i| i.kind == Kind::Area && i.name.eq_ignore_ascii_case(&path)) {
            return Some(path);
        }
    }
    // a word's `means: client.MARGIN` names the field `Client.margin`, as `add_term` reads it (0.4.21 review)
    if let Some((e, f)) = v.contains('.').then(|| ont.word_field(v)).flatten() {
        if set.is_private(Kind::Field, &format!("{}.{}", e, f)) || entity_private(ont, set, &e) {
            return Some(v.to_string());
        }
    }
    if v.contains('|') {
        for e in crate::schema::InputSpec::parse(v).entities {
            if entity_private(ont, set, &e) {
                return Some(e.trim_end_matches('?').trim().to_string());
            }
        }
    }
    None
}

/// The keys of an op whose text a check, a recipe or a binding reads: a guardrail's `rule`, an
/// approval's or a `does:` step's `when`, a metric's `sql`, `filter` and `measure`, a kind's
/// `where`, and the column a field is read from (`column`, a binding's `columns`). What it reads is
/// looked at (B3): a rule an agent writes over a private field gives the field's value back in its
/// result, and a shown field read from a private one's column gives its values.
const OP_READS: &[&str] = &["rule", "when", "sql", "filter", "measure", "where", "column", "columns"];

/// What a rule's or a recipe's text may read off: the words that stand for a row (`self`, an
/// entity's snake_case name, an action's input, a link's `from`, `to` and `edge`), each with the
/// entity or link it is a row of, from the op (or the file's definition) it is written in.
#[derive(Clone, Default)]
struct Heads(Vec<(String, String)>);

impl Heads {
    fn within(&self, ont: &Ontology, o: &serde_json::Map<String, serde_json::Value>) -> Heads {
        let mut h = self.clone();
        let mut add = |word: &str, owner: &str| h.0.push((word.to_lowercase(), owner.to_string()));
        if let Some(a) = o.get("applies_to").and_then(|x| x.as_str()).map(str::trim) {
            if let Some(t) = ont.type_(a) {
                add("self", &t.name);
                add(&snake(&t.name), &t.name);
            }
            if let Some(act) = ont.action(a) {
                for (input, e) in act.input_entities() {
                    if let Some(t) = ont.type_(&e) {
                        add(&input, &t.name);
                    }
                }
            }
            for r in ont.relationship(a) {
                for (w, end) in [("from", &r.from), ("to", &r.to)] {
                    if let Some(t) = ont.type_(end) {
                        add(w, &t.name);
                        add(&snake(&t.name), &t.name);
                    }
                }
                add("edge", &r.qualified());
            }
        }
        // an action an op names (`set_approvals`, `set_does`), or the action a file defines
        for k in ["action", "name"] {
            if let Some(act) = o.get(k).and_then(|x| x.as_str()).and_then(|a| ont.action(a.trim())) {
                for (input, e) in act.input_entities() {
                    if let Some(t) = ont.type_(&e) {
                        add(&input, &t.name);
                    }
                }
            }
        }
        // the inputs an op or a file writes (`add_action`, a new action's file)
        if let Some(inputs) = o.get("inputs").and_then(|x| x.as_object()) {
            for (input, spec) in inputs {
                for e in spec.as_str().map(|s| crate::schema::InputSpec::parse(s).entities).unwrap_or_default() {
                    if let Some(t) = ont.type_(&e) {
                        add(input, &t.name);
                    }
                }
            }
        }
        h
    }
}

/// The first private name a rule's or a recipe's text reads (B3), as the text writes it: a field
/// read off a row (`engagement.quokkarate`, a bare `quokkarate` on the entity the rule is on), a
/// private entity's row (`narwhalpatron.vetted`), or any word that is a private definition's name
/// and no shown one's (what the last guard takes out of an answer).
fn reads_private(ont: &Ontology, set: &PrivateSet, scrub: &Scrub, heads: &Heads, text: &str) -> Option<String> {
    static CHAIN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"[A-Za-z_][A-Za-z0-9_]*(?:\s*\.\s*[A-Za-z_][A-Za-z0-9_]*)*").unwrap());
    let snakes: Vec<(String, String)> = ont.types.values().map(|t| (snake(&t.name), t.name.clone())).collect();
    let entity_of = |w: &str| ont.type_(w).map(|t| t.name.clone()).or_else(|| snakes.iter().find(|(s, _)| s == w).map(|(_, n)| n.clone()));
    for m in CHAIN.find_iter(text) {
        let written = m.as_str();
        let parts: Vec<&str> = written.split('.').map(str::trim).collect();
        // a word that is a private name and no shown one's
        if parts.iter().any(|p| scrub.generated(p) != *p) {
            return Some(written.to_string());
        }
        let head = parts[0].to_lowercase();
        if parts.len() == 1 {
            // a bare field, on the row the rule is on
            if heads.0.iter().any(|(w, o)| w == "self" && set.is_private(Kind::Field, &format!("{}.{}", o, parts[0]))) {
                return Some(written.to_string());
            }
            continue;
        }
        let mut owners: Vec<String> = heads.0.iter().filter(|(w, _)| *w == head).map(|(_, o)| o.clone()).collect();
        if owners.is_empty() {
            owners.extend(entity_of(parts[0]));
        }
        if owners.iter().any(|o| set.is_private(Kind::Entity, o) || set.is_private(Kind::Field, &format!("{}.{}", o, parts[1]))) {
            return Some(written.to_string());
        }
    }
    None
}

/// The first private definition a `propose_patch` op (or a `learn_run` claim, or a file
/// `learn_file` would save, or a whole file `propose_change` would write) names: any value, or
/// key of a map of names, that is a private definition's name, a field or link named by its
/// entity and its own name (`type` with `property`, `relationship`, `field` or `link`), and a
/// private name a rule, a `when`, a metric's `sql` or `filter` reads (B3). Other words a person
/// reads (a description, a reason) are not names and are not looked at.
pub fn touched_by_op(ont: &Ontology, set: &PrivateSet, op: &serde_json::Value) -> Option<String> {
    if set.is_empty() {
        return None;
    }
    if let Some(n) = decision_op_private(ont, set, op) {
        return Some(n);
    }
    OpWalk { ont, set, scrub: Scrub::new(ont, set) }.walk(op, &Heads::default(), 0)
}

/// The decision a `set_decision_status` or `remove_question` op names, when that decision says `private: true` (0.4.21
/// review; 0.4.31 reviews for `remove_question`): the op
/// answers with the entry's words, so one a caller may not see is refused as private, named as the op named it.
/// Any entry on the definition the op names that its `decision` could mean counts (by id, or with no id by the day
/// it was made and its words when given), so the answer never says how many private ones were made that day. A
/// decision on a private definition is refused already, by the definition's name.
fn decision_op_private(ont: &Ontology, set: &PrivateSet, op: &serde_json::Value) -> Option<String> {
    let s = |k: &str| op.get(k).and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    let op_name = s("op").to_ascii_lowercase();
    if !matches!(op_name.as_str(), "set_decision_status" | "add_decision" | "remove_question") {
        return None;
    }
    let name = s("name");
    let ent = ont.type_(name).map(|t| t.name.clone()).unwrap_or_else(|| name.to_string());
    // a binding that reads a private source is hidden with it: its decisions are refused as the binding's
    // as `decision_target` reads it: `binding: true`, or `kind: binding` when it says no `binding`
    // exactly as `decision_target` reads it (anything but a true or false falls back to the kind), and "true" too
    let b = op.get("binding");
    let binding = b.and_then(|b| b.as_bool()).unwrap_or_else(|| s("kind").eq_ignore_ascii_case("binding")) || b.and_then(|b| b.as_str()).is_some_and(|t| t.trim().eq_ignore_ascii_case("true"));
    if binding && set.binding_hidden(&ent) {
        return Some(format!("{}'s binding", name));
    }
    // remove_question answers with the entry's words too (0.4.31 reviews): the same guard, the same refusal
    if !matches!(op_name.as_str(), "set_decision_status" | "remove_question") {
        return None;
    }
    let (which, words) = (s("decision"), s("statement"));
    if which.is_empty() || name.is_empty() {
        return None;
    }
    let on_it = |open: &str| open.eq_ignore_ascii_case(name) || open.eq_ignore_ascii_case(&ent) || open.split_once('.').is_some_and(|(e, _)| e.eq_ignore_ascii_case(&ent));
    let by_day = crate::decisions::is_day(which);
    crate::decisions::all(ont)
        .iter()
        .filter(|r| r.private && on_it(&r.open))
        .any(|r| r.id.as_deref().map(str::trim) == Some(which) || (by_day && r.id.as_deref().is_none_or(|i| i.trim().is_empty()) && r.at.trim() == which && (words.is_empty() || r.statement.trim() == words)))
        .then(|| format!("decision {} on {}", which, name))
}

/// `touched_by_op`'s walk over an op, a claim or a file's definitions.
struct OpWalk<'a> {
    ont: &'a Ontology,
    set: &'a PrivateSet,
    scrub: Scrub,
}

impl OpWalk<'_> {
    fn walk(&self, v: &serde_json::Value, heads: &Heads, depth: usize) -> Option<String> {
        use serde_json::Value as J;
        let (ont, set) = (self.ont, self.set);
        if depth > 8 {
            return None;
        }
        match v {
            J::String(s) => names_private(ont, set, s),
            J::Array(a) => a.iter().find_map(|x| self.walk(x, heads, depth + 1)),
            J::Object(o) => {
                let heads = heads.within(ont, o);
                // (the entity as the op writes it, and its own name)
                let entity = ["type", "entity", "from", "applies_to", "name", "means", "kind_of"].iter().filter_map(|k| o.get(*k).and_then(|x| x.as_str())).find_map(|e| ont.type_(e.trim()).map(|t| (e.trim().to_string(), t.name.clone())));
                if let Some((written, e)) = &entity {
                    for k in ["property", "field", "relationship", "link"] {
                        if let Some(part) = o.get(k).and_then(|x| x.as_str()) {
                            let q = format!("{}.{}", e, part.trim());
                            if set.is_private(Kind::Field, &q) || set.is_private(Kind::Link, &q) {
                                // said back as the op wrote it (S3)
                                return Some(format!("{}.{}", written, part.trim()));
                            }
                        }
                    }
                }
                // a binding that reads a private entity's own table reads its rows
                if let (Some(conn), Some(table)) = (o.get("connection").and_then(|x| x.as_str()), o.get("table").and_then(|x| x.as_str())) {
                    let theirs = |b: &crate::schema::TypeSource| b.connection.trim().eq_ignore_ascii_case(conn.trim()) && b.table.trim().eq_ignore_ascii_case(table.trim());
                    if ont.types.values().any(|t| set.is_private(Kind::Entity, &t.name) && t.source.iter().chain(t.sample.iter()).any(theirs)) {
                        return Some(table.trim().to_string());
                    }
                }
                for (k, x) in o {
                    if OP_READS.contains(&k.as_str()) {
                        if let Some(n) = self.reads(x, &heads, depth + 1) {
                            return Some(n);
                        }
                        continue;
                    }
                    if OP_WORDS.contains(&k.as_str()) {
                        continue;
                    }
                    // a map of names (properties, inputs, columns, set): its keys are names too
                    if depth > 0 {
                        if let Some(n) = names_private(ont, set, k) {
                            return Some(n);
                        }
                    }
                    if let Some(n) = self.walk(x, &heads, depth + 1) {
                        return Some(n);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// What a rule's, a `when`'s or a recipe's text reads: a text, or a filter written as a map
    /// (`{status: paid}`: its keys are what it reads) or a list of them.
    fn reads(&self, v: &serde_json::Value, heads: &Heads, depth: usize) -> Option<String> {
        use serde_json::Value as J;
        if depth > 8 {
            return None;
        }
        match v {
            J::String(s) => reads_private(self.ont, self.set, &self.scrub, heads, s),
            J::Array(a) => a.iter().find_map(|x| self.reads(x, heads, depth + 1)),
            J::Object(o) => o.iter().find_map(|(k, x)| reads_private(self.ont, self.set, &self.scrub, heads, k).or_else(|| self.reads(x, heads, depth + 1))),
            _ => None,
        }
    }
}

/// Whether a YAML text marks a definition private, which no set read from the space before the
/// change knows yet: a `private` key that is true, at any depth, however it is spelled (`"private":
/// true`, `private:  true # note`, a flow map). Read as YAML, never matched as text (re-check of
/// the 0.4.5 review, 1). A text that isn't YAML and says "private" anywhere counts as one: an event
/// stays quiet when in doubt.
pub fn marks_private(text: &str) -> bool {
    // a key `private` is in the text as that word, in any case, unless a quoted key spells it with escapes: a text
    // with neither marks nothing, and isn't read as YAML (0.4.24: each waiting suggestion is asked this on each read)
    if !text.contains('\\') && !text.as_bytes().windows(7).any(|w| w.eq_ignore_ascii_case(b"private")) {
        return false;
    }
    fn walk(v: &serde_yaml::Value) -> bool {
        match v {
            serde_yaml::Value::Mapping(m) => m.iter().any(|(k, v)| {
                let private = k.as_str().is_some_and(|k| k.trim().eq_ignore_ascii_case("private"));
                // `private: {{hide}}`, before the param is filled in, reads as a map of a map
                let param = v.as_mapping().is_some_and(|m| m.keys().any(|k| k.is_mapping()));
                // (or as a text with the param in it: `t{{rest}}`)
                let yes = param || v.as_bool() == Some(true) || v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("true") || s.contains("{{"));
                (private && yes) || walk(v)
            }),
            serde_yaml::Value::Sequence(s) => s.iter().any(walk),
            serde_yaml::Value::Tagged(t) => walk(&t.value),
            _ => false,
        }
    }
    match serde_yaml::from_str::<serde_yaml::Value>(text) {
        Ok(v) => walk(&v),
        Err(_) => text.to_ascii_lowercase().contains("private"),
    }
}

/// Whether a proposal would add a private definition, read from its texts alone: what `describe` and
/// a hint ask of each one that waits, without compiling the space for it (`would_add` does). One that
/// is private because of what it hangs on (an action that takes a private entity) has to name that, so
/// with `scrub`, what the space keeps private today, a text that adds a line naming one counts too.
pub fn waits_private(p: &crate::proposals::Proposal, scrub: Option<&Scrub>) -> bool {
    p.parts().iter().any(|(f, text, before)| {
        let names_one = |s: &Scrub| {
            let had: HashSet<&str> = before.lines().collect();
            text.lines().any(|l| !had.contains(l) && s.generated(l) != l)
        };
        under_private(f) || marks_private(text) || scrub.is_some_and(names_one)
    })
}

/// Whether these files, laid over the space at `root`, would make something private that
/// is not now: a file under `private/`, or a definition marked so. Files that don't load can't be
/// asked, so one that says `private` anywhere counts.
pub fn would_add(root: &std::path::Path, set: &PrivateSet, files: &[(String, String)]) -> bool {
    if files.iter().any(|(f, _)| under_private(f)) {
        return true;
    }
    let ov: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
    match crate::review::overlay(root, &ov) {
        Some((after, _)) => {
            let had: HashSet<&Item> = set.iter().map(|(i, _)| i).collect();
            let then = PrivateSet::of(&after);
            let more = then.iter().any(|(i, _)| !had.contains(i));
            more
        }
        None => files.iter().any(|(_, t)| t.contains("private")),
    }
}

/// The private definitions written in one file of the space (`types/client.yaml`): what
/// `propose_change` refuses for a caller who may not see them. A file under `private/` holds
/// only private ones.
pub fn in_file<'s>(set: &'s PrivateSet, file: &str) -> Vec<&'s Item> {
    let f = norm(file);
    let f = f.trim_start_matches("./");
    set.iter().filter(|(_, e)| norm(&e.file) == f).map(|(i, _)| i).collect()
}

/// The private-set name of the decision with this `id` (`decision_name`): what `set_private`
/// looks up.
pub fn decision_of_id(ont: &Ontology, id: &str) -> Option<String> {
    for (owner, _, list) in decided_lists(ont) {
        if let Some(i) = list.iter().position(|d| d.id.as_deref() == Some(id)) {
            return Some(decision_name(owner.kind, &owner.name, i + 1));
        }
    }
    None
}

/// Whether a definition is in the compiled space (any case for a word or an area).
pub fn present(ont: &Ontology, item: &Item) -> bool {
    let n = item.name.as_str();
    match item.kind {
        Kind::Area => {
            let p = area_path(n);
            let (top, sub) = match p.split_once(AREA_SEP) {
                Some((t, s)) => (t.to_string(), Some(s.to_string())),
                None => (p.clone(), None),
            };
            ont.manifest.domains.iter().any(|d| d.name.eq_ignore_ascii_case(&top) && sub.as_ref().is_none_or(|s| d.areas.iter().any(|x| x.name.eq_ignore_ascii_case(s))))
        }
        Kind::Entity => ont.types.contains_key(n),
        Kind::Field => match n.rsplit_once('.') {
            Some((owner, f)) => ont.types.get(owner).is_some_and(|t| t.properties.contains_key(f)) || ont.field_sets.get(owner).is_some_and(|s| s.properties.contains_key(f)) || ont.relationships.iter().any(|r| r.qualified() == owner && r.properties.contains_key(f)),
            None => false,
        },
        Kind::Link => ont.relationships.iter().any(|r| r.qualified() == n),
        Kind::FieldSet => ont.field_sets.contains_key(n),
        Kind::Guardrail => ont.constraints.contains_key(n),
        Kind::Action => ont.actions.contains_key(n),
        Kind::Metric => ont.metrics.contains_key(n),
        Kind::Function => ont.functions.contains_key(n),
        Kind::Source => ont.sources.contains_key(n),
        Kind::Word => ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(n)),
        Kind::Decision => decided_lists(ont).iter().any(|(o, _, list)| (1..=list.len()).any(|i| decision_name(o.kind, &o.name, i) == n)),
        Kind::Question => ont.questions.contains_key(n),
    }
}

/// The private definitions of `before` that are still in `after` and shown there: what turning
/// private off is (format 5 spec, B7 and M3), which only a person does. A definition that is
/// private because another is, and is shown now because that one is too, is said with it, not
/// again; one shown because it was moved away from it (a guardrail onto another entity) is said.
pub fn made_public(before: &Ontology, after: &Ontology) -> Vec<Item> {
    made_public_as(before, after, &Item::clone).into_iter().map(|(i, _)| i).collect()
}

/// [`made_public`] where some have another name now: each as it is called now, with the name it had.
pub(crate) fn made_public_as(before: &Ontology, after: &Ontology, now_called: &dyn Fn(&Item) -> Item) -> Vec<(Item, String)> {
    let was = PrivateSet::of(before);
    if was.is_empty() {
        return Vec::new();
    }
    let now = PrivateSet::of(after);
    let mut out: Vec<(Item, String)> = Vec::new();
    let hidden_or_gone = |i: &Item| now.is_private(i.kind, &i.name) || !present(after, i);
    for (item, e) in was.iter() {
        let called = now_called(item);
        if hidden_or_gone(&called) {
            continue;
        }
        let said = match &e.why {
            Why::With(from) => hidden_or_gone(&now_called(from)),
            _ => true,
        };
        if said {
            out.push((called, item.name.clone()));
        }
    }
    out
}

/// The private definitions of `before` that `after` no longer has: removing one waits for a
/// person (M3, S4), or private could go off in two clean saves, the definition removed and then
/// added back without the key (as removing an action that names an approver waits). A
/// definition private because another is, removed with it, is said with it, not again.
pub fn removed_private(before: &Ontology, after: &Ontology) -> Vec<Item> {
    let was = PrivateSet::of(before);
    let mut out: Vec<Item> = Vec::new();
    for (item, e) in was.iter() {
        if present(after, item) {
            continue;
        }
        let with_another = match &e.why {
            Why::With(from) => !present(after, from) && was.is_private(from.kind, &from.name),
            _ => false,
        };
        if !with_another {
            out.push(item.clone());
        }
    }
    out
}

/// What an export writes (format 5 spec, B5), with the notes to add to the export's own. Without
/// `include_private`: the space as a caller who may not see private definitions reads it, with
/// every action that takes a private entity left out too, and each text read as that caller reads
/// it (the view's `masked`, which `ossie::export` and `rdf::export` apply to what they write: a
/// private name a shown description mentions reads `(private)`, as on MCP); the notes count what
/// was left out (numbers only) and name those actions. With it: the whole space with every
/// private definition marked `private: true`, so an import makes each private again. `None` when
/// nothing is private: the export writes the space itself.
pub fn for_export(ont: &Ontology, include_private: bool) -> Option<(Ontology, Vec<String>)> {
    let set = PrivateSet::of(ont);
    let counted = counted(&set)?;
    if include_private {
        return Some((marked_view(ont, &set), vec![format!("Written with the private definitions, each marked private so an import keeps it private: {}.", counted)]));
    }
    let mut view = public_view(ont, &set);
    let leaning: Vec<String> = ont.actions.values().filter(|a| !set.is_private(Kind::Action, &a.name) && a.input_entities().iter().any(|(_, e)| entity_private(ont, &set, e))).map(|a| a.name.clone()).collect();
    view.actions.retain(|n, _| !leaning.contains(n));
    let mut notes = vec![format!("Left out, private: {}. Write them with --include-private (each marked private).", counted)];
    if !leaning.is_empty() {
        notes.push(format!("Left out with them, since each takes a private entity: {}.", leaning.iter().map(|a| format!("action {}", a)).collect::<Vec<_>>().join(", ")));
    }
    // a kind that picks its rows by a private field is written without what it picks them by: part of a `where` would
    // pick other rows
    let picked: Vec<&str> = view.types.values().filter(|t| t.where_.is_some() && t.where_written().is_none()).map(|t| t.name.as_str()).collect();
    if !picked.is_empty() {
        notes.push(format!("Written without their `where:`, since each picks its rows by a private field: {}.", picked.join(", ")));
    }
    // a policy entry (preview origin-policy, #76) names what it guards: one that names a private
    // definition leaves with it, counted only (0.4.4 review, security 2)
    let before = view.manifest.policy.len();
    view.manifest.policy.retain(|r| !policy_names_private(ont, &set, r));
    let gone = before - view.manifest.policy.len();
    if gone > 0 {
        notes.push(format!("Left out with them, since each names a private definition: {} policy entr{}.", gone, if gone == 1 { "y" } else { "ies" }));
    }
    Some((view, notes))
}

/// A policy entry names a private definition: its `entity`, one of its `fields`, or its `name`.
fn policy_names_private(ont: &Ontology, set: &PrivateSet, r: &crate::schema::PolicyRule) -> bool {
    let w = &r.when;
    let entity = w.entity.as_deref().map(str::trim).filter(|e| !e.is_empty());
    let entity_name = entity.map(|e| ont.type_(e).map(|t| t.name.clone()).unwrap_or_else(|| e.to_string()));
    // each definition the entry names, found as the policy matches it (any case), then asked
    // whether it is private: `Hourly_Secret` is the private `hourly_secret` (re-check of lane D, 1)
    let as_private = |word: &str| match word {
        "entity" => Kind::Entity,
        "field" => Kind::Field,
        "link" => Kind::Link,
        "metric" => Kind::Metric,
        "word" => Kind::Word,
        "guardrail" => Kind::Guardrail,
        "action" => Kind::Action,
        "function" => Kind::Function,
        _ => Kind::Source,
    };
    let private_def = |kind: Option<&str>, name: &str| crate::policy::named_by(ont, kind, name).iter().any(|(k, n)| set.is_private(as_private(k), n));
    let field_private = |f: &str| match entity_name.as_deref() {
        Some(e) => {
            let full = format!("{}.{}", e, f.trim());
            set.is_private(Kind::Field, &full) || private_def(Some("field"), &full)
        }
        // `fields` with no `entity` matches that field on any entity (W169 says so)
        None => ont.types.values().any(|t| t.properties.keys().any(|k| k.eq_ignore_ascii_case(f.trim()) && set.is_private(Kind::Field, &format!("{}.{}", t.name, k)))),
    };
    entity.is_some_and(|e| entity_private(ont, set, e))
        || w.fields.iter().any(|f| field_private(f))
        || w.name.as_deref().is_some_and(|n| names_private(ont, set, n).is_some() || private_def(w.kind.as_deref(), n))
}

/// The whole space with every private definition marked `private: true` (what an export with
/// `include_private` writes): a definition private by its folder, a base or another definition
/// says so itself, since the export carries no folder and no `uses:` line.
pub fn marked_view(ont: &Ontology, set: &PrivateSet) -> Ontology {
    let p = |k: Kind, n: &str| set.is_private(k, n);
    fn mark_field(spec: &mut PropertySpec) {
        let mut prop = spec.normalize();
        prop.private = true;
        *spec = PropertySpec::Full(prop);
    }
    ont.copy_with(|o| {
        for d in o.manifest.domains.iter_mut() {
            d.private = d.private || p(Kind::Area, &d.name);
            let top = d.name.clone();
            for s in d.areas.iter_mut() {
                s.private = s.private || p(Kind::Area, &format!("{}/{}", top, s.name));
            }
        }
        for t in o.types.values_mut() {
            let name = t.name.clone();
            t.private = t.private || p(Kind::Entity, &name);
            for (f, spec) in t.properties.iter_mut() {
                if !t.inherited.contains_key(f) && !t.from_set.contains_key(f) && p(Kind::Field, &format!("{}.{}", name, f)) {
                    mark_field(spec);
                }
            }
            for (l, r) in t.relationships.iter_mut() {
                r.private = r.private || p(Kind::Link, &format!("{}.{}", name, l));
            }
        }
        for r in o.relationships.iter_mut() {
            let q = r.qualified();
            r.private = r.private || p(Kind::Link, &q);
            for (f, prop) in r.properties.iter_mut() {
                prop.private = prop.private || p(Kind::Field, &format!("{}.{}", q, f));
            }
        }
        for fs in o.field_sets.values_mut() {
            let name = fs.name.clone();
            fs.private = fs.private || p(Kind::FieldSet, &name);
            for (f, spec) in fs.properties.iter_mut() {
                if p(Kind::Field, &format!("{}.{}", name, f)) {
                    mark_field(spec);
                }
            }
        }
        for c in o.constraints.values_mut() {
            c.private = c.private || p(Kind::Guardrail, &c.id);
        }
        for a in o.actions.values_mut() {
            a.private = a.private || p(Kind::Action, &a.name);
        }
        for m in o.metrics.values_mut() {
            m.private = m.private || p(Kind::Metric, &m.name);
        }
        for f in o.functions.values_mut() {
            f.private = f.private || p(Kind::Function, &f.name);
        }
        for s in o.sources.values_mut() {
            s.private = s.private || p(Kind::Source, &s.connection);
        }
        for g in o.glossary.iter_mut() {
            g.private = g.private || p(Kind::Word, &g.term);
        }
    })
}

/// Why a definition is private, in the words its tag says: "private: under private/, stays on
/// this computer", "private", "private: from pack personal", "private, because Patron is".
/// `None` when it is shown to everyone.
pub fn tag_words(set: &PrivateSet, kind: Kind, name: &str) -> Option<String> {
    if !set.is_private(kind, name) {
        return None;
    }
    Some(match set.entry(kind, name).map(|e| &e.why) {
        Some(Why::Folder) => "private: under private/, it stays on this computer".to_string(),
        Some(Why::Base(b)) => format!("private: from {}, which uses: marks private", b),
        Some(Why::With(i)) if i.kind == Kind::FieldSet => format!("private, because the field set {} is", i.name),
        Some(Why::With(i)) => format!("private, because {} is", i.words()),
        Some(Why::Key) => "private".to_string(),
        None => match name.rsplit_once('.') {
            Some((owner, _)) if kind == Kind::Field && set.has(Kind::FieldSet, owner) && !set.has(Kind::Entity, owner) => format!("private, because the field set {} is", owner),
            Some((owner, _)) => format!("private, because {} is", owner),
            None => "private".to_string(),
        },
    })
}

/// `describe`'s answer tagged for a reader who sees private definitions (the page, and an agent
/// that asked with `include_private`): `private` with its words on the definition, and on each
/// field and link an entity's answer lists.
pub fn tag_described(j: &mut serde_json::Value, ont: &Ontology, set: &PrivateSet) {
    use serde_json::json;
    if set.is_empty() {
        return;
    }
    let name = j["name"].as_str().unwrap_or("").to_string();
    let kind = match j["kind"].as_str().unwrap_or("") {
        "type" => Some(Kind::Entity),
        "relationship" => Some(Kind::Link),
        "constraint" | "guardrail" => Some(Kind::Guardrail),
        "action" => Some(Kind::Action),
        "metric" => Some(Kind::Metric),
        "function" => Some(Kind::Function),
        "source" => Some(Kind::Source),
        "field_set" => Some(Kind::FieldSet),
        "term" | "word" => Some(Kind::Word),
        "area" => Some(Kind::Area),
        _ => None,
    };
    let id = j["id"].as_str().map(str::to_string);
    if let Some(k) = kind {
        let n = if k == Kind::Guardrail { id.unwrap_or(name.clone()) } else { name.clone() };
        if let Some(w) = tag_words(set, k, &n) {
            j["private"] = json!(w);
        }
    }
    if kind == Some(Kind::Entity) {
        let entity = ont.type_(&name).map(|t| t.name.clone()).unwrap_or(name);
        if let Some(props) = j.get_mut("properties").and_then(|p| p.as_array_mut()) {
            for p in props.iter_mut() {
                let f = p["name"].as_str().unwrap_or("").to_string();
                if let Some(w) = tag_words(set, Kind::Field, &format!("{}.{}", entity, f)) {
                    p["private"] = json!(w);
                }
            }
        }
        for list in ["relationships", "incoming"] {
            if let Some(links) = j.get_mut(list).and_then(|p| p.as_array_mut()) {
                for l in links.iter_mut() {
                    let from = l["from"].as_str().map(str::to_string).unwrap_or_else(|| entity.clone());
                    let q = format!("{}.{}", from, l["name"].as_str().unwrap_or(""));
                    if let Some(w) = tag_words(set, Kind::Link, &q) {
                        l["private"] = json!(w);
                    }
                }
            }
        }
    }
}

/// The kind a `list` (or the page's list) lists, as the private set names it.
pub fn of_listed(kind: crate::ontology::Listed) -> Option<Kind> {
    use crate::ontology::Listed as L;
    Some(match kind {
        L::Entity => Kind::Entity,
        L::Link => Kind::Link,
        L::Guardrail => Kind::Guardrail,
        L::Action => Kind::Action,
        L::Metric => Kind::Metric,
        L::Function => Kind::Function,
        L::Source => Kind::Source,
        L::Word => Kind::Word,
        L::Area => Kind::Area,
    })
}

/// What the Share screen says about private definitions (format 5 spec, B5): how many of the
/// space's files a push carries, the files that stay on this computer (`private/`), and the
/// `private: true` definitions in files that will be pushed, each with its file (hidden from
/// agents and exports, readable by anyone who can read the repository). A part whose definition
/// is listed is not listed again. `carried` is what git tracks or doesn't ignore under `private/`
/// (#34): those files are not said to stay, and are listed on their own.
pub fn share_json(ont: &Ontology, set: &PrivateSet, carried: &crate::edit::Carried) -> serde_json::Value {
    use serde_json::json;
    let pushed_files = ont.files.iter().filter(|f| !under_private(f)).count();
    // a file under private/ that git tracks or doesn't ignore travels with a push (#34)
    let in_git = |f: &String| {
        let f = norm(f);
        carried.tracked.contains(&f) || carried.untracked.contains(&f)
    };
    let stay: Vec<&String> = ont.files.iter().filter(|f| under_private(f) && !in_git(f)).collect();
    let travel: Vec<serde_json::Value> = leaving_with(ont, set).into_iter().map(|(i, e)| json!({ "words": i.words(), "kind": i.kind.word(), "name": i.name, "file": e.file })).collect();
    json!({ "pushed_files": pushed_files, "stay": stay, "travel": travel, "carried": { "tracked": carried.tracked, "untracked": carried.untracked } })
}

/// The keys an entity's rows carry that hold a private field's values: the field's name, the column
/// its binding reads it from, and for a path inside a JSON column that column and what else is read
/// from around it (`schema::json_around`). `instances` leaves them out for a caller who may not see them.
/// Its rows carry its kinds' fields too, and a kind that picks its parent's rows carries those of the
/// parent and of the parent's other kinds: theirs count, unless it has a shown field of that name. A
/// field of its own that one of its kinds marks private counts all the same: that kind's rows are among its own.
pub fn hidden_columns(ont: &Ontology, set: &PrivateSet, entity: &str) -> Vec<String> {
    OfKinds::new(ont, set).hidden_columns(entity)
}

/// `hidden_columns` for many entities: what the kinds of one keep private is looked up once, however many ask.
struct OfKinds<'a> {
    ont: &'a Ontology,
    set: &'a PrivateSet,
    /// The private links.
    links: Vec<&'a Relationship>,
    kept: HashMap<String, Closed<'a>>,
}

/// What the kinds of one entity keep private: the fields, each once and whether a kind itself marks it; and those of a
/// kind with rows of its own, which bring their own columns.
#[derive(Default)]
struct Closed<'a> {
    fields: Vec<(String, bool)>,
    bound: Vec<(&'a crate::schema::TypeDef, String, bool)>,
}

impl<'a> OfKinds<'a> {
    fn new(ont: &'a Ontology, set: &'a PrivateSet) -> OfKinds<'a> {
        OfKinds { ont, set, links: ont.relationships.iter().filter(|r| set.is_private(Kind::Link, &r.qualified())).collect(), kept: HashMap::new() }
    }

    fn private(&self, t: &crate::schema::TypeDef, f: &str) -> bool {
        self.set.is_private(Kind::Field, &format!("{}.{}", t.name, f))
    }

    fn read(&mut self, name: &str) {
        if self.kept.contains_key(name) {
            return;
        }
        let mut closed = Closed::default();
        for k in self.ont.all_kinds_of(name).iter().filter_map(|k| self.ont.types.get(k)) {
            let has_rows = crate::data::read_by(k).next().is_some();
            for (f, spec) in k.properties.iter().filter(|(f, _)| self.private(k, f)) {
                let one = (f.clone(), spec.normalize().private);
                if has_rows {
                    closed.bound.push((k, one.0.clone(), one.1));
                }
                if !closed.fields.contains(&one) {
                    closed.fields.push(one);
                }
            }
        }
        self.kept.insert(name.to_string(), closed);
    }

    fn hidden_columns(&mut self, entity: &str) -> Vec<String> {
        let ont = self.ont;
        let Some(t) = ont.type_(entity) else { return Vec::new() };
        let parent = t.rows_of.as_ref().and_then(|p| ont.types.get(p));
        self.read(&t.name);
        if let Some(p) = parent {
            self.read(&p.name);
        }
        let bindings: Vec<&crate::schema::TypeSource> = [Some(t), parent].into_iter().flatten().flat_map(crate::data::read_by).collect();
        let column_of = |f: &str| bindings.iter().filter_map(|b| b.columns.get(f)).cloned().collect::<Vec<_>>();
        let around = |b: &crate::schema::TypeSource, f: &str| crate::schema::json_around(&b.columns, t.properties.keys(), f);
        let shown_field = |c: &str| t.properties.keys().any(|f| f.eq_ignore_ascii_case(c) && !self.private(t, f));
        // `more` are left out unless the entity has a shown field of that name
        let (mut out, mut more): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for f in t.properties.keys().filter(|f| self.private(t, f)) {
            out.push(f.clone());
            out.extend(column_of(f));
            out.extend(bindings.iter().flat_map(|b| around(b, f)));
        }
        let of_parent = parent.into_iter().flat_map(|p| p.properties.keys().filter(|f| self.private(p, f)).map(|f| (f, false)));
        let none = Closed::default();
        let its = &self.kept[&t.name];
        let others = parent.map_or(&none, |p| &self.kept[&p.name]);
        for (f, again) in its.fields.iter().map(|(f, own)| (f, *own)).chain(of_parent).chain(others.fields.iter().map(|(f, _)| (f, false))) {
            if shown_field(f) && !again {
                continue;
            }
            let to = if again { &mut out } else { &mut more };
            to.push(f.clone());
            to.extend(column_of(f));
            out.extend(bindings.iter().flat_map(|b| around(b, f)));
        }
        for (k, f, again) in its.bound.iter().map(|(k, f, own)| (k, f, *own)).chain(others.bound.iter().map(|(k, f, _)| (k, f, false))) {
            if !shown_field(f) || again {
                out.extend(crate::data::read_by(k).flat_map(|b| around(b, f)));
            }
        }
        // a private link from it (one to a private entity is private with it, S1): the column its rows
        // name the other end's key in, as the link (`for_payer`), `<link>_id`, or the other end's key
        // field, unless the entity has a shown field of that name
        let from_here = |r: &&&Relationship| ont.type_(&r.from).is_some_and(|f| ont.is_a(&f.name, &t.name) || parent.is_some_and(|p| ont.is_a(&f.name, &p.name)));
        for r in self.links.iter().filter(from_here) {
            more.push(r.name.clone());
            more.push(format!("{}_id", r.name));
            more.extend(column_of(&r.name));
            out.extend(bindings.iter().flat_map(|b| around(b, &r.name)));
            if let Some(other) = ont.type_(&r.to).filter(|o| self.set.is_private(Kind::Entity, &o.name)) {
                more.extend(other.properties.iter().filter(|(_, p)| p.normalize().key).map(|(f, _)| f.clone()));
            }
        }
        out.extend(more.into_iter().filter(|c| !shown_field(c)));
        out.sort();
        out.dedup();
        out
    }
}

/// Rows of `name` (an entity, or a link's own table) as a caller who may not see private
/// definitions reads them: without the columns that hold a private field's values or a private
/// link's other end (`hidden_columns`), and for a link, without its private fields. The CLI and
/// MCP `instances` both strip them this way (E1).
pub fn strip_hidden(rows: &mut [crate::data::Record], ont: &Ontology, set: &PrivateSet, name: &str) {
    strip_keys(rows, &hidden_keys(ont, set, name));
}

/// Rows without these keys, their capitals ignored: how `strip_hidden` takes `hidden_keys` out, and
/// how a task summary takes out the keys the public view hides (`Ontology::hidden_columns`, the
/// same keys for an entity) before it matches or shows a row (#69).
pub fn strip_keys(rows: &mut [crate::data::Record], hidden: &[String]) {
    if hidden.is_empty() {
        return;
    }
    for row in rows.iter_mut() {
        row.retain(|k, _| !hidden.iter().any(|h| h.eq_ignore_ascii_case(k)));
    }
}

/// The keys `strip_hidden` takes out of the rows of `name`.
pub fn hidden_keys(ont: &Ontology, set: &PrivateSet, name: &str) -> Vec<String> {
    let mut hidden = hidden_columns(ont, set, name);
    if ont.type_(name).is_none() {
        for r in ont.relationship(name) {
            hidden.extend(hidden_in_link(set, r));
        }
    }
    hidden
}

/// The keys the rows of a link's own table carry for its private fields: each field, its column, and the JSON around it.
fn hidden_in_link(set: &PrivateSet, r: &Relationship) -> Vec<String> {
    let fields: Vec<&String> = r.properties.keys().filter(|f| set.is_private(Kind::Field, &format!("{}.{}", r.qualified(), f))).collect();
    let columns = r.source.iter().flat_map(|s| fields.iter().filter_map(|f| s.columns.get(*f)));
    let around = r.source.iter().flat_map(|s| fields.iter().flat_map(|f| crate::schema::json_around(&s.columns, r.properties.keys(), f)));
    fields.iter().copied().chain(columns).cloned().chain(around).collect()
}

/// What is private, as numbers only, never a name: "1 private entity (4 fields), 1 private word".
/// `None` when nothing is private. A part of a private entity (its fields, its links, its words
/// and guardrails) is counted with the entity, not again.
pub fn counted(set: &PrivateSet) -> Option<String> {
    if set.is_empty() {
        return None;
    }
    let entities: HashSet<&str> = set.items.keys().filter(|i| i.kind == Kind::Entity).map(|i| i.name.as_str()).collect();
    let on_entity = |i: &Item, e: &Entry| matches!(&e.why, Why::With(w) if w.kind == Kind::Entity) || i.name.split('.').next().is_some_and(|x| entities.contains(x)) && matches!(i.kind, Kind::Field | Kind::Link);
    let fields_of_entities = set.items.keys().filter(|i| i.kind == Kind::Field && i.name.split('.').next().is_some_and(|x| entities.contains(x))).count();
    let mut parts: Vec<String> = Vec::new();
    let n = |k: Kind| set.items.iter().filter(|(i, e)| i.kind == k && (k == Kind::Entity || k == Kind::Area || !on_entity(i, e))).count();
    let plural = |n: usize, one: &str, many: &str| format!("{} private {}", n, if n == 1 { one } else { many });
    for (k, one, many) in [(Kind::Area, "area", "areas"), (Kind::Entity, "entity", "entities"), (Kind::Field, "field", "fields"), (Kind::Link, "link", "links"), (Kind::FieldSet, "field set", "field sets"), (Kind::Guardrail, "guardrail", "guardrails"), (Kind::Action, "action", "actions"), (Kind::Metric, "metric", "metrics"), (Kind::Function, "function", "functions"), (Kind::Source, "source", "sources"), (Kind::Word, "word", "words")] {
        let c = n(k);
        if c == 0 {
            continue;
        }
        let mut p = plural(c, one, many);
        if k == Kind::Entity && fields_of_entities > 0 {
            p.push_str(&format!(" ({} field{})", fields_of_entities, if fields_of_entities == 1 { "" } else { "s" }));
        }
        parts.push(p);
    }
    if parts.is_empty() {
        let d = set.items.keys().filter(|i| i.kind == Kind::Decision).count();
        parts.push(format!("{} private decision{}", d, if d == 1 { "" } else { "s" }));
    }
    Some(parts.join(", "))
}

/// What a task summary's `Left out:` counts for a caller who may not see private definitions
/// (M7): "1 private entity", "1 private word", numbers only. Empty for `None` (the caller sees
/// them) or a space with nothing private.
pub fn left_out(set: Option<&PrivateSet>) -> Vec<String> {
    match set.and_then(counted) {
        Some(c) => c.split(", ").map(|p| p.split(" (").next().unwrap_or(p).to_string()).collect(),
        None => Vec::new(),
    }
}

/// `hold_back_check` on the report itself, for the CLI's text: a private guardrail's line keeps
/// its id and result and holds back its name, rule and words, in the summary and the notes too
/// (B1); an input that takes a private entity reads `(private)` and shows no row, and a row shows
/// no private column; then every private name left in the words reads `(private)`.
pub fn hold_back_report(rep: &mut crate::rules::CheckReport, ont: &Ontology, set: &PrivateSet, scrub: &Scrub, slots: &[String]) {
    let mut held: Vec<(String, Option<String>)> = Vec::new();
    for (id, error) in rep.results.iter().map(|r| (&r.id, r.error.clone())).chain(rep.skipped.iter().map(|k| (&k.id, None))) {
        if set.is_private(Kind::Guardrail, id) && !held.iter().any(|(h, _)| h == id) {
            held.push((id.clone(), error));
        }
    }
    if !held.is_empty() {
        rep.summary = held_back_summary(&rep.summary, &held);
        rep.notes = rep.notes.iter().filter_map(|n| held_back_note(n, &held)).collect();
    }
    for r in rep.results.iter_mut().filter(|r| set.is_private(Kind::Guardrail, &r.id)) {
        r.name = String::new();
        r.message = held_back(r.passed, r.error.is_some()).to_string();
        r.rule = String::new();
        r.rationale = String::new();
        r.because = String::new();
        r.upgrade = None;
        r.note = None;
        if r.error.is_some() {
            r.error = Some("could not be worked out".into());
        }
        if !r.applies_to.is_empty() {
            r.applies_to = PLACEHOLDER.to_string();
        }
    }
    for k in rep.skipped.iter_mut().filter(|k| set.is_private(Kind::Guardrail, &k.id)) {
        k.name = String::new();
    }
    for i in rep.inputs.iter_mut() {
        if entity_private(ont, set, &i.type_name) {
            i.type_name = PLACEHOLDER.to_string();
            i.record = Default::default();
            i.checked_as.clear();
            continue;
        }
        let entity = ont.type_(&i.type_name).map(|t| t.name.clone()).unwrap_or_else(|| i.type_name.clone());
        let hidden = hidden_columns(ont, set, &entity);
        i.record.retain(|f, _| !set.is_private(Kind::Field, &format!("{}.{}", entity, f)) && !hidden.iter().any(|h| h.eq_ignore_ascii_case(f)));
    }
    // then every private name left in the words reads `(private)`, as the JSON answer's do
    // (the caller's own name is said back as it was sent, S5, and each word it sent where the
    // answer repeats it, #36)
    let mut keep: Vec<String> = rep.caller.as_ref().map(|c| caller_slots(&c.name)).unwrap_or_default();
    keep.extend(slots.iter().cloned());
    rep.summary = scrub.generated_keeping(&rep.summary, &keep);
    rep.notes = rep.notes.iter().map(|n| scrub.generated_keeping(&scrub.picked(n, false), &keep)).collect();
    rep.unverified = rep.unverified.iter().map(|n| scrub.generated(n)).collect();
    rep.requires_approval_from = scrub.text(&rep.requires_approval_from);
    // and each shown rule's words, as `--json` and MCP write them (the 0.4.3 review, ont S3): its
    // name, message, rule, reason and notes, a skipped rule's name and why, a suggestion's label
    let say = |s: &str| scrub.generated_keeping(s, &keep);
    for r in rep.results.iter_mut() {
        r.name = say(&r.name);
        r.message = say(&r.message);
        r.rule = say(&r.rule);
        r.rationale = say(&r.rationale);
        r.because = say(&r.because);
        r.applies_to = say(&r.applies_to);
        r.error = r.error.as_deref().map(say);
        r.upgrade = r.upgrade.as_deref().map(say);
        r.note = r.note.as_deref().map(say);
        r.waived = r.waived.as_deref().map(say);
    }
    for k in rep.skipped.iter_mut() {
        k.name = say(&k.name);
        k.reason = say(&k.reason);
    }
    for s in rep.suggestions.iter_mut() {
        s.label = say(&s.label);
    }
}

/// The summary's last lines for a caller who may not see private definitions (B5): what was left
/// out, as numbers, and how to ask.
pub fn not_shown_footer(set: &PrivateSet) -> String {
    match counted(set) {
        Some(c) => format!("\nNot shown: {}.\nAsk with include_private: true on a local connection.\n", c),
        None => String::new(),
    }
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
        Kind::Question => s("question", &item.name),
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
    let report = crate::validate::validate_shared(&shared);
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

/// W161: the private definitions in files Share pushes (`leaving_with`), for a space that has a remote
/// (none without one). Each is hidden from agents and exports, and readable by anyone who can read the
/// repository.
pub fn pushed_private(leaving: &[(&Item, &Entry)], has_remote: bool) -> Vec<Diag> {
    if !has_remote {
        return Vec::new();
    }
    leaving
        .iter()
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

/// W161 for the files under `private/` that git carries (#34), said once for the space: a tracked
/// file a push carries (an ignore line alone doesn't stop it), or one git would add because nothing
/// ignores it. The first three files are named and the rest counted. Its `file` and its first words
/// are a path under `private/`, so a caller who may not see private definitions reads it held back.
pub fn carried_private(c: &crate::edit::Carried) -> Vec<Diag> {
    let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{} files", n) };
    let them = |n: usize| if n == 1 { "it" } else { "them" };
    let names = |list: &[String]| {
        let mut s = list.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        if list.len() > 3 {
            s.push_str(&format!(", and {} more", list.len() - 3));
        }
        s
    };
    let (message, file) = if !c.tracked.is_empty() {
        let n = c.tracked.len();
        let also = if c.untracked.is_empty() { String::new() } else { format!(", and the next commit would add {} more", c.untracked.len()) };
        (
            format!(
                "private/ is meant to stay on this computer, but git tracks {} in it ({}){}, so a push carries {}. In this space's folder: add the line /private/ to .gitignore, run `git rm -r --cached private`, and commit. What was pushed before stays in the remote's history.",
                files(n),
                names(&c.tracked),
                also,
                them(n)
            ),
            c.tracked[0].clone(),
        )
    } else if !c.untracked.is_empty() {
        let n = c.untracked.len();
        (
            format!(
                "private/ is meant to stay on this computer, but git does not ignore {} in it ({}), so the next commit and push carry {}. Add the line /private/ to the .gitignore in this space's folder.",
                files(n),
                names(&c.untracked),
                them(n)
            ),
            c.untracked[0].clone(),
        )
    } else {
        return Vec::new();
    };
    vec![Diag { level: Level::Warning, code: "W161", message, file, subject: None, pair: None }]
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
    fn a_names_capitalised_plural_is_the_one_a_sentence_writes() {
        for (name, plural) in [("Contact", "Contacts"), ("Class", "Classes"), ("Box", "Boxes"), ("Match", "Matches"), ("Wish", "Wishes"), ("Company", "Companies"), ("Day", "Days"), ("patron", "Patrons"), ("PatronVisit", "PatronVisits")] {
            assert_eq!(capitalised_plural(name).as_deref(), Some(plural), "{}", name);
        }
        for name in ["school run", "", "  ", "9lives", "_x"] {
            assert_eq!(capitalised_plural(name), None, "{:?}", name);
        }
    }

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
    fn a_word_for_a_private_field_is_private_with_it() {
        // 0.4.21: `means: Engagement.fee`
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\n  fee: { type: number, description: f, private: true }\n  hours: { type: number, description: h }\n"),
            ("glossary.yaml", "terms:\n  - { term: rate, means: Engagement.fee }\n  - { term: time, means: Engagement.hours }\n"),
        ]);
        let s = PrivateSet::of(&compile(&d));
        assert_eq!(why(&s, Kind::Word, "rate"), Some(with(Kind::Field, "Engagement.fee")));
        assert!(s.visible(Kind::Word, "time", false));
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
        // a base's file stays where the base is; one of that name in the space's folder leaves with it
        let shown = "uses/space-base/types/preference.yaml";
        let out = |has: &dyn Fn(&str) -> bool| leaving(&s, has).iter().any(|(_, e)| e.file == shown);
        assert!(!out(&|_| false) && out(&|f| f == shown));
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
        assert!(under_private("private/types/note.yaml") && !under_private("types/preference.yaml"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_public_view_matches_a_description_as_its_caller_reads_it() {
        // a private name a shown description mentions reads `(private)` on the public view, and
        // search, list's words and a task match it so: Client finds nothing there, nor does Dragon
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/engagement.yaml", "entity: Engagement\ndescription: One piece of paid work. Ask the Client first.\nproperties:\n  engagement_id: { type: string, key: true, description: id }\n"),
            ("private/types/client.yaml", "entity: Client\ndescription: Someone who pays for work.\nproperties:\n  client_id: { type: string, key: true, description: id }\n"),
        ]);
        let ont = compile(&d);
        let public = public_view(&ont, &PrivateSet::of(&ont));
        assert_eq!(public.seen("Ask the Client first."), "Ask the (private) first.");
        assert!(matches!(public.seen("Ask the Dragon first."), std::borrow::Cow::Borrowed(_)), "nothing private in it: no copy");
        assert_eq!(ont.seen("Ask the Client first."), "Ask the Client first.", "the whole space reads it as written");
        let names = |o: &Ontology, q: &str| o.search(q, 10).into_iter().map(|h| h.name).collect::<Vec<_>>();
        assert!(names(&public, "Client").is_empty() && names(&public, "Dragon").is_empty());
        assert_eq!(names(&public, "first"), ["Engagement"]);
        assert!(names(&ont, "Client").contains(&"Engagement".to_string()));
        let words = crate::ontology::Filter { q: Some("Client".into()), ..Default::default() };
        assert!(public.select(crate::ontology::Listed::Entity, &words).unwrap().is_empty());
        assert!(ont.select(crate::ontology::Listed::Entity, &words).unwrap().contains(&"Engagement".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_a_kind_picks_by_leaves_the_sentences_lorefile_writes_where_it_is_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: c\nproperties:\n  client_id: { type: string, key: true, description: id }\n  plan: { type: string, description: p }\n  tier: { type: string, private: true, description: t }\n"),
            ("types/gold.yaml", "entity: Gold\ndescription: g\nextends: Client\nwhere: { plan: pro, tier: gold }\n"),
            ("types/metal.yaml", "entity: Metal\ndescription: m\nextends: Client\nwhere: { tier: [gold, silver] }\n"),
            ("types/quiet.yaml", "entity: Quiet\ndescription: q\nprivate: true\nextends: Client\nwhere: { plan: small }\n"),
            // (an entity whose own `tier` is open, and a kind picked by the same words)
            ("types/seat.yaml", "entity: Seat\ndescription: s\nproperties:\n  seat_id: { type: string, key: true, description: id }\n  tier: { type: string, description: t }\n"),
            ("types/front.yaml", "entity: Front\ndescription: f\nextends: Seat\nwhere: { tier: gold }\n"),
            ("types/party.yaml", "entity: Party\ndescription: p\nrows: kinds\nproperties:\n  party_id: { type: string, key: true, description: id }\n  hue: { type: string, private: true, description: h }\n"),
            ("types/shop.yaml", "entity: Shop\ndescription: s\nextends: Party\ninstances:\n  - { party_id: a, hue: crimson }\n  - { party_id: b, hue: blue }\n"),
            ("types/home.yaml", "entity: Home\ndescription: h\nextends: Party\ninstances:\n  - { party_id: c, hue: crimson }\n"),
            ("types/red.yaml", "entity: Red\ndescription: r\nextends: Party\nwhere: { hue: crimson }\n"),
            ("types/redshop.yaml", "entity: RedShop\ndescription: r\nextends: Shop\nwhere: { hue: crimson }\n"),
        ]);
        let ont = compile(&d);
        let set = PrivateSet::of(&ont);
        let view = public_view(&ont, &set);
        let scrub = view.masked.clone().unwrap();
        for (written, read) in [
            ("checked as a Gold (a kind of Client), because plan is pro and tier is gold", "checked as a Gold (a kind of Client), because plan is pro and a private field has a certain value"),
            // (a kind whose name only begins as one of them does)
            ("checked as a Goldsmith (a kind of Client), because tier is gold", "checked as a Goldsmith (a kind of Client), because tier is gold"),
            ("checked as a Quietest (a kind of Client), because plan is small", "checked as a Quietest (a kind of Client), because plan is small"),
            // the longer one whole, never a part of it; and no part of a longer word
            ("Metal and Gold both pick Client's rows where tier is gold or silver or plan is pro and tier is gold: a row can be both.", "Metal and Gold both pick Client's rows where a private field has a certain value or plan is pro and a private field has a certain value: a row can be both."),
            ("Gold: tier is golden", "Gold: tier is golden"),
            ("checked as a Quiet (a kind of Client), because plan is small", "checked as a (private) (a kind of Client), because (private)"),
            ("checked as a Front (a kind of Seat), because tier is gold", "checked as a Front (a kind of Seat), because tier is gold"),
        ] {
            assert_eq!(scrub.generated(&scrub.picked(written, false)), read);
        }
        // kinds a save brings, which nobody knows yet: told by the entity whose rows they pick
        let two = "Two and One both pick Client's rows where plan is pro and tier is gold: a row can be both.";
        assert_eq!(scrub.picked(two, true), two.replace("tier is gold", PICKED));
        for theirs in ["Gold is the one whose tier is gold", "Golden firms. Their tier is gold.", "Quietly run: plan is small", "Gold clients of a Client whose tier is gold"] {
            assert_eq!((scrub.generated(theirs), scrub.text(theirs)), (theirs.to_string(), theirs.to_string()), "a person's own words stay as written");
        }
        let said = |o: &Ontology, n: &str| o.where_said(&o.types[n]);
        assert_eq!((said(&view, "Gold").as_str(), said(&view, "Metal").as_str(), said(&view, "Front").as_str()), ("plan is pro and a private field has a certain value", PICKED, "tier is gold"));
        assert_eq!(said(&ont, "Gold"), "plan is pro and tier is gold", "the whole space says it");
        // rows written in a file: each kind has the ones it has in the whole space, a parent's over its kinds too
        let ids = |o: &Ontology, n: &str| {
            let mut l: Vec<String> = crate::data::DataLayer::new(o).instances(n).unwrap().iter().map(|r| r["party_id"].as_str().unwrap().to_string()).collect();
            l.sort();
            l
        };
        for (kind, its) in [("Red", vec!["a", "c"]), ("RedShop", vec!["a"]), ("Shop", vec!["a", "b"]), ("Party", vec!["a", "b", "c"])] {
            assert_eq!((ids(&ont, kind), ids(&view, kind)), (its.iter().map(|x| x.to_string()).collect(), its.iter().map(|x| x.to_string()).collect()), "{}", kind);
        }
        let red = crate::data::DataLayer::new(&view);
        assert!(red.find("Red", "c").unwrap().is_some() && red.find("Red", "b").unwrap().is_none());
        assert!(!format!("{:?}", red.instances("Red").unwrap()).contains("crimson"), "the value is in no row of this view");
        // what an export writes: not a part of it, which would pick other rows
        assert!(view.types["Gold"].where_written().is_none() && view.types["Gold"].is_where_kind() && view.types["Front"].where_written().is_some());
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
        // validate says it itself (step 9); the finder is asked with what the first compile gave
        let said = crate::validate::validate(&ont).diags;
        assert_eq!(said.iter().filter(|x| x.code == "E041").count(), 1, "{:?}", said);
        let first: Vec<Diag> = said.into_iter().filter(|x| x.code != "E041").collect();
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
        assert!(pushed_private(&leaving(&s, |_| false), false).is_empty(), "no remote, nothing pushed");
        let w161 = pushed_private(&leaving(&s, |_| false), true);
        let lines: Vec<&str> = w161.iter().map(|x| x.message.as_str()).collect();
        assert!(lines.contains(&"Order.internal_note is private and types/order.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert!(lines.contains(&"Word \"school run\" is private and glossary.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert!(lines.contains(&"Client is private and types/client.yaml is pushed to the remote. Anyone who can read the repository can read it."), "{:?}", lines);
        assert_eq!(lines.len(), 3, "not Note (it stays here), not Client.name (Client is said): {:?}", lines);
        assert!(w161.iter().all(|x| x.code == "W161" && x.level == Level::Warning));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn w161_for_files_git_carries_says_one_line_for_the_space() {
        use crate::edit::Carried;
        let one = |c: Carried| {
            let d = carried_private(&c);
            assert_eq!(d.len(), 1, "{:?}", d);
            assert!(d[0].code == "W161" && d[0].level == Level::Warning && d[0].subject.is_none() && d[0].pair.is_none());
            (d[0].message.clone(), d[0].file.clone())
        };
        assert!(carried_private(&Carried::default()).is_empty(), "nothing carried, nothing said");
        // one tracked file: "1 file", "it"
        let (m, f) = one(Carried { tracked: vec!["private/glossary.yaml".into()], untracked: vec![] });
        assert_eq!(m, "private/ is meant to stay on this computer, but git tracks 1 file in it (private/glossary.yaml), so a push carries it. In this space's folder: add the line /private/ to .gitignore, run `git rm -r --cached private`, and commit. What was pushed before stays in the remote's history.");
        assert_eq!(f, "private/glossary.yaml");
        // several tracked, and some the next commit would add
        let (m, _) = one(Carried { tracked: vec!["private/a.yaml".into(), "private/b.yaml".into()], untracked: vec!["private/c.yaml".into()] });
        assert!(m.starts_with("private/ is meant to stay on this computer, but git tracks 2 files in it (private/a.yaml, private/b.yaml), and the next commit would add 1 more, so a push carries them."), "{}", m);
        // only untracked: the other sentence; three named and the rest counted
        let five: Vec<String> = (1..=5).map(|i| format!("private/n{}.yaml", i)).collect();
        let (m, f) = one(Carried { tracked: vec![], untracked: five });
        assert_eq!(m, "private/ is meant to stay on this computer, but git does not ignore 5 files in it (private/n1.yaml, private/n2.yaml, private/n3.yaml, and 2 more), so the next commit and push carry them. Add the line /private/ to the .gitignore in this space's folder.");
        assert_eq!(f, "private/n1.yaml");
        let (m, _) = one(Carried { tracked: vec![], untracked: vec!["private/x.yaml".into()] });
        assert!(m.contains("does not ignore 1 file in it (private/x.yaml), so the next commit and push carry it."), "{}", m);
        // what the hold-back rules key on: the message and the file are under private/
        assert!(under_private(&m) && under_private(&f));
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

    /// 0.4.35: every field an entity takes from a private field set is private, under a prefix too, and so is a kind's
    /// copy of it; a public field set's private field is private on its entities, its other fields are not.
    #[test]
    fn an_entitys_fields_from_a_private_field_set_are_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("fields/sets.yaml", "field_sets:\n  - field_set: perks\n    description: p\n    private: true\n    properties:\n      gym_pass: { type: boolean, description: g }\n  - field_set: contact\n    description: c\n    properties:\n      phone: { type: string, description: p }\n      home_address: { type: string, description: h, private: true }\n"),
            ("types/perkful.yaml", "entity: Perkful\ndescription: p\nproperties:\n  perkful_id: { type: string, key: true, description: id }\nincludes: [{ set: perks, prefix: staff }, contact]\n"),
            ("types/intern.yaml", "entity: Intern\ndescription: i\nextends: Perkful\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let private = |n: &str| s.is_private(Kind::Field, n);
        assert!(private("Perkful.staff_gym_pass") && private("Intern.staff_gym_pass"));
        assert_eq!(tag_words(&s, Kind::Field, "Perkful.staff_gym_pass").as_deref(), Some("private, because the field set perks is"));
        assert_eq!(tag_words(&s, Kind::Field, "perks.gym_pass").as_deref(), Some("private, because the field set perks is"));
        assert!(private("Perkful.home_address") && private("Intern.home_address"));
        assert_eq!(tag_words(&s, Kind::Field, "Perkful.home_address").as_deref(), Some("private, because contact.home_address is"));
        assert!(!private("Perkful.phone") && !private("Intern.phone") && !private("Perkful.perkful_id"));
        let view = public_view(&ont, &s);
        for e in ["Perkful", "Intern"] {
            let fields: Vec<&str> = view.types[e].properties.keys().map(String::as_str).collect();
            assert!(fields.contains(&"phone") && !fields.contains(&"staff_gym_pass") && !fields.contains(&"home_address"), "{}: {:?}", e, fields);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn b1_a_private_rules_note_and_summary_part_are_held_back() {
        let held = vec![("EN-009".to_string(), Some("found no matching overload for '_<_' applied to '(null_type, int)'".to_string())), ("EN-020".to_string(), None)];
        assert_eq!(held_back_note("`quokkarate` is not in the row passed as `engagement`; read as null (EN-009 reads it)", &held), None);
        assert_eq!(held_back_note("`amount` is not in the row passed as `engagement`; read as null (EN-001, EN-020 read it)", &held).as_deref(), Some("`amount` is not in the row passed as `engagement`; read as null (EN-001 reads it)"));
        assert_eq!(held_back_note("EN-009 is a rule on Engagement rows, and x, so it does not apply here", &held), None);
        assert_eq!(held_back_note("skipped EN-020: a reason", &held), None);
        assert_eq!(held_back_note("`hours` is not in the row; read as null (EN-0091 reads it)", &held).as_deref(), Some("`hours` is not in the row; read as null (EN-0091 reads it)"), "a longer id is another rule");
        let s = "log_hours could not be checked: EN-009 could not be evaluated (found no matching overload for '_<_' applied to '(null_type, int)'); EN-001 could not be evaluated (x). Fetch them.";
        assert_eq!(held_back_summary(s, &held), "log_hours could not be checked: EN-009 could not be worked out; EN-001 could not be evaluated (x). Fetch them.");
    }

    /// The 0.4.21 review: `set_decision_status` on a private decision, a decision's warning on a private field or
    /// link, and a word for a private field written in another case are all refused or held back.
    #[test]
    fn a_private_decision_a_private_fields_entry_and_a_cased_field_word_stay_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/client.yaml", "entity: Client\ndescription: c\nproperties:\n  client_id: { type: string, key: true, description: id }\n  fee: { type: number, description: f, private: true, decided: [{ statement: Keep the FEELEAK fee at forty percent., status: open, by: Sam, at: 2026-12-12 }] }\nrelationships:\n  partner: { to: Client, cardinality: many-to-one, description: p, private: true, decided: [{ statement: Record the LINKLEAK side deal., status: open, by: Sam, at: 2026-12-12 }] }\ndecided:\n  - { id: secret1, statement: SECRETDAY Northwind goes., status: open, by: Sam, at: 2026-12-12, private: true }\n  - { statement: SECRETDAY2 Initech goes., status: open, by: Sam, at: 2026-12-11, private: true }\n  - { id: shown1, statement: Does Globex pay up front?, status: open, by: Sam, at: 2026-12-13 }\nsource: { connection: hush_db, table: clients, key: client_id, decided: [{ statement: Record the BINDLEAK churn flag only for Globex accounts., status: open, by: Sam, at: 2026-12-10 }] }\n"),
            ("sources/hush_db.yaml", "connection: hush_db\nkind: postgres\ndescription: h\nprivate: true\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let op = |v: serde_json::Value| touched_by_op(&ont, &s, &v);
        // B1: by its id or by its day, never its words
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "entity", "name": "Client", "decision": "secret1", "status": "decided" })).as_deref(), Some("decision secret1 on Client"));
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "entity", "name": "client", "decision": "2026-12-11", "status": "decided" })).as_deref(), Some("decision 2026-12-11 on client"));
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "entity", "name": "Client", "decision": "shown1", "status": "decided" })), None);
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "entity", "name": "Client", "decision": "2026-12-13", "status": "decided" })), None);
        // a binding that reads a private source is hidden with its decisions (the re-check of the review)
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "entity", "name": "Client", "binding": true, "decision": "2026-12-10", "status": "decided" })).as_deref(), Some("Client's binding"));
        assert_eq!(op(serde_json::json!({ "op": "set_decision_status", "kind": "BINDING", "name": "client", "decision": "2026-12-10", "status": "decided" })).as_deref(), Some("client's binding"));
        assert!(op(serde_json::json!({ "op": "add_decision", "kind": "binding", "name": "Client", "decided": { "statement": "x", "by": "Sam", "at": "2026-12-16" } })).is_some());
        for odd in [serde_json::Value::Null, serde_json::json!("no"), serde_json::json!(1), serde_json::json!("yes")] {
            assert!(op(serde_json::json!({ "op": "set_decision_status", "kind": "binding", "name": "Client", "binding": odd.clone(), "decision": "2026-12-10", "status": "decided" })).is_some(), "binding: {}", odd);
        }
        // S2: a word for a private field, in any case, names the field
        assert!(op(serde_json::json!({ "op": "add_term", "term": "cut", "means": "client.FEE" })).is_some());
        assert_eq!(op(serde_json::json!({ "op": "add_term", "term": "id", "means": "client.CLIENT_ID" })), None);
        // B2: W184 on the private field and the private link is held back whole
        let mut j = serde_json::json!({ "still_open": crate::validate::validate(&ont).diags.iter().filter(|x| x.code == "W184").map(|x| serde_json::to_value(x).unwrap()).collect::<Vec<_>>() });
        assert_eq!(j["still_open"].as_array().map(|a| a.len()), Some(3), "{}", j);
        hold_back_diags(&mut j, &s, &Scrub::new(&ont, &s));
        let text = j.to_string();
        assert!(!text.contains("FEELEAK") && !text.contains("LINKLEAK") && !text.contains("BINDLEAK"), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A kind that picks its parent's rows has its private field in the parent's rows and in those of the other kinds;
    /// a link's private field goes by its column too. A field of that name which is shown stays.
    #[test]
    fn a_kinds_and_a_links_private_fields_are_left_out_of_the_rows_that_carry_them() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: d\n"),
            ("types/client.yaml", "entity: Client\ndescription: c\nproperties:\n  client_id: { type: string, key: true, description: id }\n  plan: { type: string, description: p }\nsource: { connection: files, table: clients, key: client_id }\n"),
            ("types/pro.yaml", "entity: Pro\ndescription: p\nextends: Client\nwhere: { plan: pro }\nproperties:\n  rebate: { type: number, private: true, description: r }\n"),
            ("types/basic.yaml", "entity: Basic\ndescription: b\nextends: Client\nwhere: { plan: basic }\nproperties:\n  trial: { type: string, description: t }\n"),
            ("types/odd.yaml", "entity: Odd\ndescription: o\nextends: Client\nwhere: { plan: odd }\nproperties:\n  rebate: { type: number, description: shown here }\n"),
            ("relationships/knows.yaml", "relationship: knows\nfrom: Client\nto: Client\ncardinality: many-to-many\ndescription: k\nproperties:\n  note: { type: string, private: true, description: n }\n  since: { type: string, description: s }\nsource: { connection: files, table: knows, from_key: a, to_key: b, columns: { note: NOTE, since: SINCE } }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        for (entity, hidden) in [("Client", vec!["rebate"]), ("Pro", vec!["rebate"]), ("Basic", vec!["rebate"]), ("Odd", vec![])] {
            assert_eq!(hidden_columns(&ont, &s, entity), hidden, "{}", entity);
        }
        for name in ["knows", "Client.knows"] {
            assert_eq!(hidden_keys(&ont, &s, name), ["note", "NOTE"], "{}", name);
        }
        let view = public_view(&ont, &s);
        assert_eq!(view.hidden_columns.get("Client.knows"), Some(&vec!["note".to_string(), "NOTE".to_string()]));
        let link = view.relationship("Client.knows")[0];
        assert_eq!(link.source.as_ref().unwrap().columns.keys().collect::<Vec<_>>(), ["since"], "its binding doesn't name it either");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 0.4.24 review, B1: W194 on a private field of a shown link names the field only to a caller who may see it.
    #[test]
    fn a_long_description_on_a_private_field_of_a_shown_link_is_held_back_whole() {
        let long = "x".repeat(2_100);
        let order = format!("entity: Order\ndescription: o\nproperties:\n  order_id: {{ type: string, key: true, description: id }}\n  quokka_margin: {{ type: number, private: true, description: {} }}\nrelationships:\n  refunds:\n    to: Order\n    cardinality: one-to-many\n    description: r\n    properties:\n      wombat_reason: {{ type: string, private: true, description: {} }}\n      shown_note: {{ type: string, description: {} }}\n", long, long, long);
        let d = space(&[("ontology.yaml", MANIFEST), ("types/order.yaml", order.as_str())]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let mut j = serde_json::json!({ "diagnostics": crate::validate::validate(&ont).diags.iter().filter(|x| x.code == "W194").map(|x| serde_json::to_value(x).unwrap()).collect::<Vec<_>>() });
        assert_eq!(j["diagnostics"].as_array().map(|a| a.len()), Some(3), "{}", j);
        assert!(j.to_string().contains("wombat_reason") && j.to_string().contains("quokka_margin"), "the owner reads both: {}", j);
        hold_back_diags(&mut j, &s, &Scrub::new(&ont, &s));
        let text = j.to_string();
        assert!(!text.contains("wombat_reason") && !text.contains("quokka_margin"), "{}", text);
        assert!(text.contains("link `Order.refunds`'s field shown_note's description"), "a shown field of a shown link is still said: {}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn b2_a_diagnostics_list_keeps_only_what_is_shown() {
        assert_eq!(shown_only("rule X references `e.f`, which is not a field of `E` (fields: amount, (private), hours)"), "rule X references `e.f`, which is not a field of `E` (fields: amount, hours)");
        assert_eq!(shown_only("rule X references `e.f`, which is not a field of `E` (did you mean `e.(private)`?)"), "rule X references `e.f`, which is not a field of `E`");
        assert_eq!(shown_only("no private here"), "no private here");
    }

    #[test]
    fn b3_s3_s5_reads_names_and_data_for_a_caller_who_may_not_see_private() {
        let d = space(&[
            ("ontology.yaml", MANIFEST),
            ("types/engagement.yaml", "entity: Engagement\ndescription: e\nproperties:\n  engagement_id: { type: string, key: true, description: id }\n  hours: { type: number, description: h }\n  quokkarate: { type: number, description: q, private: true }\nrelationships:\n  for_payer: { to: Patron, cardinality: many-to-one, description: p }\n"),
            ("types/patron.yaml", "entity: Patron\ndescription: p\nprivate: true\nproperties:\n  patron_id: { type: string, key: true, description: id }\n  vetted: { type: boolean, description: v }\n"),
            ("glossary.yaml", "terms:\n  - { term: whale, means: Patron, description: w }\n"),
        ]);
        let ont = compile(&d);
        let s = PrivateSet::of(&ont);
        let op = |v: serde_json::Value| touched_by_op(&ont, &s, &v);
        assert_eq!(op(serde_json::json!({ "op": "add_constraint", "applies_to": "Engagement", "rule": "engagement.quokkarate == 600" })).as_deref(), Some("engagement.quokkarate"));
        assert_eq!(op(serde_json::json!({ "op": "add_constraint", "applies_to": "Engagement", "rule": "quokkarate == 600" })).as_deref(), Some("quokkarate"));
        assert_eq!(op(serde_json::json!({ "op": "add_constraint", "applies_to": "Engagement", "rule": "patron.vetted" })).as_deref(), Some("patron.vetted"));
        assert_eq!(op(serde_json::json!({ "op": "add_action", "inputs": { "e": "Engagement" }, "approvals": [{ "when": "e.quokkarate > 1", "by": "A" }] })).as_deref(), Some("e.quokkarate"));
        assert_eq!(op(serde_json::json!({ "op": "add_constraint", "applies_to": "Engagement", "rule": "engagement.hours > 0 && self.hours < 9" })), None);
        // S3: a word that means a private entity is said back as the word
        assert_eq!(names_private(&ont, &s, "whale").as_deref(), Some("whale"));
        assert_eq!(op(serde_json::json!({ "op": "add_property", "type": "Whale", "property": "x" })).as_deref(), Some("Whale.x"));
        // S1: the link's column, and the other end's key, are hidden columns of the shown entity
        assert_eq!(hidden_columns(&ont, &s, "Engagement"), vec!["for_payer".to_string(), "for_payer_id".to_string(), "patron_id".to_string(), "quokkarate".to_string()]);
        // S5 and B1: a private field's own name is a name in words, never in a row's values
        let scrub = Scrub::new(&ont, &s);
        assert_eq!(scrub.generated("No such key: vetted"), "No such key: (private)");
        // R2: a private field's own name is an everyday word in a person's prose
        assert_eq!(scrub.text("vetted by a person"), "vetted by a person");
        let j = scrub.json(serde_json::json!({ "message": "whale and quokkarate", "rows": [["the whale song"]], "record": { "engagement_id": "whale" }, "caller": { "name": "whale" } }));
        assert_eq!(j, serde_json::json!({ "message": "(private) and (private)", "rows": [["the whale song"]], "record": { "engagement_id": "whale" }, "caller": { "name": "whale" } }));
        assert_eq!(scrub.text_keeping("for: \"what is a whale\" and whale", &["what is a whale".to_string()]), "for: \"what is a whale\" and (private)");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_param_after_private_reads_as_private() {
        assert!(marks_private("action: a\nprivate: {{hide}}\n"));
        assert!(marks_private("action: a\nprivate: t{{rest}}\n"));
        // a field that is called `private` marks nothing
        assert!(!marks_private("entity: A\nproperties:\n  private: { type: boolean, description: Is it. }\n"));
    }
}
