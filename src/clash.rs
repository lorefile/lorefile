//! What a save might contradict (0.4.35), said in its answer beside what it stops (`stops_more`):
//!
//! - `parent_says` (Check A): a save that changes a kind (`extends`) quotes what the kind's parents say, nearest first,
//!   each once however many of its kinds changed. A parent the save writes itself is not quoted: who reads a shared
//!   shape is said already (0.4.33, `Ontology::shared_words`: `propose_patch`'s "is shared" line, `describe`'s `shared`).
//! - `see_also` (Check B): a save that writes a field's description, or a decision on a field, lists up to three rules
//!   elsewhere that name that field as a whole word: in the rest of the space and the spaces it builds on, and in the
//!   other spaces of the workspace its caller may open that are loaded already.
//!
//! Neither is a warning: Lorefile can't tell whether two sentences agree, only put them side by side. Both read only
//! what the caller may read: never a private definition (`held`, the caller's private set joined to the space's after
//! the save, as `stops_more` reads it), never a space it can't open or an archived one (the hub's `Around`). Both are
//! bounded on every save: Check A reads the kinds in the files the save writes; Check B reads the space after the save
//! once and each other loaded space once, `MAX_SPACES` at most, with the field names it looks for indexed once per
//! call, and keeps the best three only.

use crate::ontology::{Ontology, Relationship};
use crate::private::{decision_name, Kind as P, PrivateSet, Scrub};
use crate::schema::{Decision, PropertySpec, TypeDef};
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How many parents `parent_says` quotes, nearest first.
pub const MAX_PARENTS: usize = 2;
/// How long a parent's description is as quoted, cut at a sentence's end.
pub const SAYS_MAX: usize = 400;
/// How many of a parent's decisions are quoted after it: the newest.
pub const DECIDED_MAX: usize = 3;
/// How many rules `see_also` lists.
pub const MAX_SEE_ALSO: usize = 3;
/// How long a sentence `see_also` quotes is.
pub const SENTENCE_MAX: usize = 200;
/// How many other spaces Check B reads on one save.
pub const MAX_SPACES: usize = 50;

/// What an answer with `parent_says` says once, in its `note` (or its `say`).
pub const PARENT_LINE: &str = "What your change builds on says this (`parent_says`). Does your change agree with it? If not, fix one of them, or record a `conflict` decision that names both.";

/// What an answer with `see_also` says once; `more`: the other spaces stopped at `MAX_SPACES`.
pub fn see_also_line(more: bool) -> String {
    let stop = if more { format!("; {} spaces looked at, more not", MAX_SPACES) } else { String::new() };
    format!("Other rules name the same field (`see_also`{}). Check they agree. If one is out of date, fix it in its own space, or record a `conflict` decision naming both.", stop)
}

/// The other spaces of the workspace a save's caller may open (Check B), as the hub found them before the save.
#[derive(Default, Clone)]
pub struct Around {
    /// The space the save is in, by id.
    pub id: String,
    /// The other spaces it may open, already loaded, by id, in the workspace's order: `MAX_SPACES` at most.
    pub spaces: Vec<(String, Arc<crate::spaces::Loaded>)>,
    /// There were more such spaces than `MAX_SPACES`: the rest are not read.
    pub more: bool,
    /// The spaces some loaded space builds on, by id: every entity of one is a shared shape.
    pub bases: HashSet<String>,
    /// The caller asked for private definitions and may read them: another space's are quoted too.
    pub sees_private: bool,
}

/// The space a definition of the space at `ont` lives in when nobody said: its folder's name.
pub fn space_id(ont: &Ontology) -> String {
    ont.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| ont.manifest.name.clone())
}

/// The files a save writes, as the space names them.
fn own_files(files: &[(String, String)]) -> HashSet<String> {
    files.iter().map(|(f, _)| f.trim().trim_start_matches("./").replace('\\', "/")).collect()
}

/// Whether the save changes this entity (or adds it): its definition after differs from before.
fn entity_changed(before: &Ontology, t: &TypeDef) -> bool {
    before.types.get(&t.name).is_none_or(|b| serde_json::to_value(b).ok() != serde_json::to_value(t).ok())
}

/// The space a definition of this file lives in: a base's (`uses/space-acme-base/…`), else `here`.
fn home(ont: &Ontology, file: &str, here: &str) -> String {
    match ont.layer_of(file) {
        Some(l) => l.strip_prefix("space ").map(str::to_string).unwrap_or(l),
        None => here.to_string(),
    }
}

/// A text on one line.
fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A statement on one line, ending as a sentence does.
fn closed(s: &str) -> String {
    let s = flat(s);
    if s.ends_with(['.', '!', '?', '…']) { s } else { format!("{}.", s) }
}

/// `text` on one line, at most `max` characters: cut after the last whole sentence that fits, else at a word, with "…".
fn cut(text: &str, max: usize) -> String {
    let t = flat(text);
    if t.chars().count() <= max {
        return t;
    }
    let head: String = t.chars().take(max).collect();
    let end = head.char_indices().rev().find(|(i, c)| matches!(c, '.' | '!' | '?') && t[i + c.len_utf8()..].starts_with(' ')).map(|(i, c)| i + c.len_utf8());
    match end {
        Some(e) => t[..e].to_string(),
        None => {
            let short: String = t.chars().take(max.saturating_sub(1)).collect();
            let at = short.rfind(' ').filter(|&i| i > 0).unwrap_or(short.len());
            format!("{}…", short[..at].trim_end())
        }
    }
}

/// A definition's decisions still in force, each with its place in the list (from 1, as `decision_name` counts):
/// decided (not an open question, not a conflict), with words, and not superseded by another.
fn standing(list: &[Decision]) -> Vec<(usize, &Decision)> {
    let gone: HashSet<&str> = list.iter().filter_map(|d| d.supersedes.as_deref()).map(str::trim).filter(|s| !s.is_empty()).collect();
    list.iter()
        .enumerate()
        .filter(|(_, d)| d.status_word() == "decided" && !d.statement.trim().is_empty())
        .filter(|(_, d)| !d.id.as_deref().is_some_and(|i| gone.contains(i.trim())) && !gone.contains(d.at.trim()))
        .map(|(i, d)| (i + 1, d))
        .collect()
}

/// What a parent says, as `parent_says` quotes it: its description cut at a sentence's end, then its newest decisions.
fn parent_words(t: &TypeDef, held: Option<&PrivateSet>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let d = cut(&t.description, SAYS_MAX);
    if !d.is_empty() {
        parts.push(d);
    }
    let hidden = |n: usize| held.is_some_and(|s| s.is_private(P::Decision, &decision_name(P::Entity, &t.name, n)));
    let decided: Vec<String> = standing(&t.decided).into_iter().filter(|(n, _)| !hidden(*n)).map(|(_, d)| closed(&cut(&d.statement, SENTENCE_MAX))).collect();
    let newest = &decided[decided.len().saturating_sub(DECIDED_MAX)..];
    if !newest.is_empty() {
        parts.push(format!("Decided: {}", newest.join(" ")));
    }
    parts.join(" ")
}

/// Check A: what the parents of the kinds a save changes say, nearest first, `MAX_PARENTS` at most, each once with how
/// many of its kinds the save changes (`{ entity, space, kinds, says }`). `files`: what the save writes; `held`: what
/// its caller may not read (a private parent is never named, a private kind never either); `here`: the space's id.
pub fn parent_says(before: &Ontology, after: &Ontology, files: &[(String, String)], held: Option<&PrivateSet>, here: &str) -> Vec<Json> {
    let own = own_files(files);
    if own.is_empty() {
        return Vec::new();
    }
    let hidden = |n: &str| held.is_some_and(|s| s.is_private(P::Entity, n));
    // each parent, how near it is to the nearest kind the save changes, and the kinds it changes under it
    let mut parents: IndexMap<String, (usize, Vec<&str>)> = IndexMap::new();
    for t in after.types.values().filter(|t| t.parent.is_some() && own.contains(t.file.as_str()) && entity_changed(before, t)) {
        for (depth, p) in after.ancestors(&t.name).into_iter().enumerate() {
            let e = parents.entry(p).or_insert((depth, Vec::new()));
            e.0 = e.0.min(depth);
            e.1.push(t.name.as_str());
        }
    }
    let mut list: Vec<(String, usize, Vec<&str>)> = parents.into_iter().map(|(p, (d, ks))| (p, d, ks)).collect();
    list.sort_by_key(|(_, d, _)| *d);
    let mut out = Vec::new();
    for (p, _, kinds) in list {
        if out.len() >= MAX_PARENTS {
            break;
        }
        let Some(pt) = after.types.get(&p) else { continue };
        // a parent the save writes itself: who reads it is said already (`Ontology::shared_words`)
        if own.contains(pt.file.as_str()) && entity_changed(before, pt) {
            continue;
        }
        if hidden(&p) {
            continue;
        }
        let says = parent_words(pt, held);
        if says.is_empty() {
            continue;
        }
        let space = home(after, &pt.file, here);
        let lead = match kinds.as_slice() {
            [one] if !hidden(one) => format!("{} builds on {} · {}, which says:", one, space, p),
            [_] => format!("A kind you changed builds on {} · {}, which says:", space, p),
            _ => format!("These {} build on {} · {}, which says:", kinds.len(), space, p),
        };
        out.push(json!({ "entity": p, "space": space, "kinds": lead, "says": says }));
    }
    out
}

/// The fields a save writes about, by entity and name: one whose description it gives or changes, or on which it adds a
/// decision. Entity-level edits are left out: there is no exact word to look for.
fn written_fields(before: &Ontology, after: &Ontology, own: &HashSet<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in after.types.values().filter(|t| own.contains(t.file.as_str())) {
        let was = before.types.get(&t.name);
        for (f, spec) in t.own_properties() {
            let PropertySpec::Full(p) = spec else { continue };
            let old = match was.and_then(|b| b.properties.get(f)) {
                Some(PropertySpec::Full(q)) => Some(q),
                _ => None,
            };
            let described = !p.description.trim().is_empty() && old.is_none_or(|q| flat(&q.description) != flat(&p.description));
            let decided = p.decided.iter().any(|d| !d.statement.trim().is_empty() && old.is_none_or(|q| !q.decided.iter().any(|w| w.statement.trim() == d.statement.trim())));
            if described || decided {
                out.push((t.name.clone(), f.clone()));
            }
        }
    }
    out
}

/// A name's words as Check B reads them: whole words of letters and digits, any case, `_` read as a space
/// (`region_code` is "region code").
fn words_of(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// The field names a save writes about, each as its words, indexed by its first word once per call: each text is then
/// read once, word by word, however many fields the save writes.
struct Words {
    names: Vec<Vec<String>>,
    first: HashMap<String, Vec<usize>>,
}

impl Words {
    fn new(fields: &[&str]) -> Words {
        let mut w = Words { names: Vec::new(), first: HashMap::new() };
        for f in fields {
            let name = words_of(f);
            if name.is_empty() || w.names.contains(&name) {
                continue;
            }
            w.first.entry(name[0].clone()).or_default().push(w.names.len());
            w.names.push(name);
        }
        w
    }

    /// The first name these words hold, whole and in order (`only` that one, when given): its number.
    fn find(&self, words: &[&str], only: Option<usize>) -> Option<usize> {
        for (i, w) in words.iter().enumerate() {
            for &n in self.first.get(*w).into_iter().flatten().filter(|n| only.is_none_or(|o| o == **n)) {
                let name = &self.names[n];
                if words.len() - i >= name.len() && name.iter().zip(&words[i..]).all(|(a, b)| a == b) {
                    return Some(n);
                }
            }
        }
        None
    }

    /// The first sentence of `text` that names one of the fields (`only` that one, when given), on one line and at most
    /// `SENTENCE_MAX` characters, and the field's number.
    fn hit(&self, text: &str, only: Option<usize>) -> Option<(usize, String)> {
        for s in sentences(text) {
            let low = s.to_lowercase();
            let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
            if let Some(n) = self.find(&words, only) {
                return Some((n, crate::ontology::truncate(&flat(s), SENTENCE_MAX)));
            }
        }
        None
    }

    /// The number of the field so called, by its words: a field of the same name as one the save writes about.
    fn index_of(&self, field: &str) -> Option<usize> {
        let w = words_of(field);
        self.first.get(w.first()?)?.iter().copied().find(|&n| self.names[n] == w)
    }
}

/// A text's sentences, in order: each ends at `.`, `!` or `?` before a space, or at a line's end.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let end = match c {
            '\n' => Some(i),
            '.' | '!' | '?' if i + 1 >= text.len() || b[i + 1].is_ascii_whitespace() => Some(i + 1),
            _ => None,
        };
        if let Some(e) = end {
            let s = text[start..e].trim();
            if !s.is_empty() {
                out.push(s);
            }
            start = e;
        }
    }
    let s = text[start..].trim();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// What a text of a definition is said by.
#[derive(Clone, Copy)]
enum Of<'o> {
    Entity(&'o str),
    /// A field of an entity (or of a field set): the owner, the field.
    Field(&'o str, &'o str),
    FieldSet(&'o str, &'o str),
    Link(&'o Relationship),
    Guardrail(&'o str),
    Action(&'o str),
    Metric(&'o str),
    Function(&'o str),
    Source(&'o str),
    Word(&'o str),
}

impl Of<'_> {
    /// As `see_also` names it: `DailyOrders`, `Mapping.region`, `guardrail SUP-002`.
    fn label(&self) -> String {
        match self {
            Of::Entity(n) => n.to_string(),
            Of::Field(e, f) | Of::FieldSet(e, f) => format!("{}.{}", e, f),
            Of::Link(r) => format!("link {}", r.qualified()),
            Of::Guardrail(n) => format!("guardrail {}", n),
            Of::Action(n) => format!("action {}", n),
            Of::Metric(n) => format!("metric {}", n),
            Of::Function(n) => format!("function {}", n),
            Of::Source(n) => format!("source {}", n),
            Of::Word(n) => format!("word {}", n),
        }
    }

    /// What it is, as the private set names it.
    fn item(&self) -> (P, String) {
        match self {
            Of::Entity(n) => (P::Entity, n.to_string()),
            Of::Field(e, f) | Of::FieldSet(e, f) => (P::Field, format!("{}.{}", e, f)),
            Of::Link(r) => (P::Link, r.qualified()),
            Of::Guardrail(n) => (P::Guardrail, n.to_string()),
            Of::Action(n) => (P::Action, n.to_string()),
            Of::Metric(n) => (P::Metric, n.to_string()),
            Of::Function(n) => (P::Function, n.to_string()),
            Of::Source(n) => (P::Source, n.to_string()),
            Of::Word(n) => (P::Word, n.to_string()),
        }
    }

    /// Whether this caller may not read it (or, with `decision`, that decision of it).
    fn hidden(&self, set: &PrivateSet, decision: Option<usize>) -> bool {
        let (kind, name) = self.item();
        if set.is_private(kind, &name) {
            return true;
        }
        if let Of::FieldSet(s, _) = self {
            if set.is_private(P::FieldSet, s) {
                return true;
            }
        }
        decision.is_some_and(|n| set.is_private(P::Decision, &decision_name(kind, &name, n)))
    }
}

/// One text of a definition, as Check B reads it.
struct Text<'o> {
    of: Of<'o>,
    file: &'o str,
    text: &'o str,
    /// Its place in the order rules are listed in: 2 a decision or a guardrail's words, 3 a shared shape's
    /// description, 4 any other description. A field of the same name as one the save writes about is 1.
    rank: u8,
    /// The field's own name, for a field's texts.
    field: Option<&'o str>,
    /// Which of its decisions it is (from 1), for a decision.
    decision: Option<usize>,
}

/// Every description and decision of a space, in order, until `f` says to stop. `shared`: whether an entity is a shared
/// shape. Retired definitions are left out, and so are a kind's copies of its parent's fields.
fn each_text<'o>(o: &'o Ontology, shared: &dyn Fn(&TypeDef) -> bool, f: &mut dyn FnMut(Text<'o>) -> bool) {
    macro_rules! emit {
        ($of:expr, $file:expr, $text:expr, $rank:expr, $field:expr, $decision:expr) => {
            if !f(Text { of: $of, file: $file, text: $text, rank: $rank, field: $field, decision: $decision }) {
                return;
            }
        };
    }
    macro_rules! decided {
        ($of:expr, $file:expr, $list:expr, $field:expr) => {
            for (n, d) in standing($list) {
                emit!($of, $file, d.statement.as_str(), 2, $field, Some(n));
            }
        };
    }
    for t in o.types.values().filter(|t| t.retired.is_none()) {
        let of = Of::Entity(&t.name);
        emit!(of, &t.file, &t.description, if shared(t) { 3 } else { 4 }, None, None);
        decided!(of, &t.file, &t.decided, None);
        for (name, spec) in t.own_properties() {
            let PropertySpec::Full(p) = spec else { continue };
            if p.retired.is_some() {
                continue;
            }
            let file = t.added.get(name).map(String::as_str).unwrap_or(&t.file);
            let of = Of::Field(&t.name, name);
            emit!(of, file, &p.description, 4, Some(name.as_str()), None);
            decided!(of, file, &p.decided, Some(name.as_str()));
        }
    }
    for s in o.field_sets.values() {
        for (name, spec) in &s.properties {
            let PropertySpec::Full(p) = spec else { continue };
            let of = Of::FieldSet(&s.name, name);
            emit!(of, &s.file, &p.description, 4, Some(name.as_str()), None);
            decided!(of, &s.file, &p.decided, Some(name.as_str()));
        }
    }
    for r in o.relationships.iter().filter(|r| r.retired.is_none()) {
        emit!(Of::Link(r), &r.file, &r.description, 4, None, None);
        decided!(Of::Link(r), &r.file, &r.decided, None);
    }
    for c in o.constraints.values() {
        let of = Of::Guardrail(&c.id);
        emit!(of, &c.file, &c.description, 2, None, None);
        emit!(of, &c.file, &c.rationale, 2, None, None);
        decided!(of, &c.file, &c.decided, None);
    }
    for a in o.actions.values().filter(|a| a.retired.is_none()) {
        emit!(Of::Action(&a.name), &a.file, &a.description, 4, None, None);
        decided!(Of::Action(&a.name), &a.file, &a.decided, None);
    }
    for m in o.metrics.values().filter(|m| m.retired.is_none()) {
        emit!(Of::Metric(&m.name), &m.file, &m.description, 4, None, None);
        decided!(Of::Metric(&m.name), &m.file, &m.decided, None);
    }
    for x in o.functions.values().filter(|x| x.retired.is_none()) {
        emit!(Of::Function(&x.name), &x.file, &x.description, 4, None, None);
        decided!(Of::Function(&x.name), &x.file, &x.decided, None);
    }
    for s in o.sources.values().filter(|s| s.retired.is_none()) {
        emit!(Of::Source(&s.connection), &s.file, &s.description, 4, None, None);
        decided!(Of::Source(&s.connection), &s.file, &s.decided, None);
    }
    for g in o.glossary.iter().filter(|g| g.retired.is_none()) {
        emit!(Of::Word(&g.term), g.file_or_default(), &g.description, 4, None, None);
        decided!(Of::Word(&g.term), g.file_or_default(), &g.decided, None);
    }
}

/// One space as Check B reads it.
struct Place<'p> {
    ont: &'p Ontology,
    /// Its id: where a definition in its own files lives.
    id: &'p str,
    /// The space the save is in: the files of the spaces it builds on are read as theirs. Any other space's are left
    /// out: each is read on its own, when its caller may open it.
    saved: bool,
    /// What its caller may not read here.
    hide: Option<&'p PrivateSet>,
    /// The last guard on what is quoted from another space, for a caller who may not read its private definitions.
    scrub: Option<&'p Scrub>,
    /// Other spaces build on it: each of its entities is a shared shape.
    base: bool,
    /// The files the save writes, and the texts they held before: a text the save wrote is never quoted back.
    own: Option<(&'p HashSet<String>, &'p HashSet<String>)>,
    /// What is never quoted, by space and item: the fields the save writes about, and what `parent_says` quotes.
    skip: &'p HashSet<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Hit {
    rank: u8,
    space: String,
    item: String,
    says: String,
}

/// The best rules found so far, `MAX_SEE_ALSO` at most, by rank and then in the order they were found.
struct Found<'w> {
    words: &'w Words,
    best: Vec<Hit>,
}

impl Found<'_> {
    /// Nothing can come in any more: the best are all of the first rank.
    fn done(&self) -> bool {
        self.best.len() >= MAX_SEE_ALSO && self.best.iter().all(|h| h.rank == 1)
    }

    /// A rule of this rank can't come in: the best are full of ones as good.
    fn full_for(&self, rank: u8) -> bool {
        self.best.len() >= MAX_SEE_ALSO && self.best.last().is_some_and(|w| w.rank <= rank)
    }

    fn read(&mut self, p: &Place<'_>) {
        let kinds: HashSet<&str> = p.ont.types.values().filter_map(|t| t.parent.as_deref()).collect();
        let shared = |t: &TypeDef| p.base || t.file.starts_with("uses/") || kinds.contains(t.name.as_str());
        each_text(p.ont, &shared, &mut |x| {
            if self.done() {
                return false;
            }
            if x.text.trim().is_empty() || (x.file.starts_with("uses/") && !p.saved) {
                return true;
            }
            if self.full_for(if x.field.is_some() { 1 } else { x.rank }) {
                return true;
            }
            if p.hide.is_some_and(|s| x.of.hidden(s, x.decision)) {
                return true;
            }
            // a field of the same name: its own name first, the first rank
            let same = x.field.and_then(|f| self.words.index_of(f)).and_then(|n| self.words.hit(x.text, Some(n)));
            let Some((rank, says)) = same.map(|(_, s)| (1, s)).or_else(|| self.words.hit(x.text, None).map(|(_, s)| (x.rank, s))) else { return true };
            if self.full_for(rank) {
                return true;
            }
            let space = if x.file.starts_with("uses/") { home(p.ont, x.file, p.id) } else { p.id.to_string() };
            let item = x.of.label();
            let key = (space, item);
            if p.skip.contains(&key) {
                return true;
            }
            // what the save wrote itself is its own: never said back to it
            if let Some((files, was)) = p.own {
                if files.contains(x.file) && !was.contains(&flat(x.text)) {
                    return true;
                }
            }
            let (space, item) = key;
            let says = match p.scrub {
                Some(s) => s.text(&says),
                None => says,
            };
            if self.best.iter().any(|h| h.space == space && h.item == item && h.says == says) {
                return true;
            }
            let at = self.best.iter().position(|h| h.rank > rank).unwrap_or(self.best.len());
            self.best.insert(at, Hit { rank, space, item, says });
            self.best.truncate(MAX_SEE_ALSO);
            true
        });
    }
}

/// Check B: the rules elsewhere that name a field the save writes about, `MAX_SEE_ALSO` at most (`{ space, item, says
/// }`), ranked: a field of the same name on another entity, then decisions and guardrails, then a shared shape's
/// description, then any other description. Read in the space after the save (and the spaces it builds on), then in
/// each other space of `around`, as its caller may read them. Never the field itself, a text the save wrote, or a
/// parent `parent_says` quotes (`parents`).
pub fn see_also(before: &Ontology, after: &Ontology, files: &[(String, String)], held: Option<&PrivateSet>, parents: &[Json], here: &str, around: Option<&Around>) -> Vec<Json> {
    let own = own_files(files);
    let fields = written_fields(before, after, &own);
    if fields.is_empty() {
        return Vec::new();
    }
    let names: Vec<&str> = fields.iter().map(|(_, f)| f.as_str()).collect();
    let words = Words::new(&names);
    if words.names.is_empty() {
        return Vec::new();
    }
    let mut skip: HashSet<(String, String)> = fields.iter().map(|(e, f)| (here.to_string(), format!("{}.{}", e, f))).collect();
    for p in parents {
        if let (Some(s), Some(e)) = (p["space"].as_str(), p["entity"].as_str()) {
            skip.insert((s.to_string(), e.to_string()));
        }
    }
    // the texts the save's files held before: one it didn't change is not its own
    let mut was: HashSet<String> = HashSet::new();
    each_text(before, &|_| false, &mut |x| {
        if own.contains(x.file) {
            was.insert(flat(x.text));
        }
        true
    });
    let built = match around {
        Some(a) => a.bases.contains(here),
        None => !crate::compose::built_on(&after.root).is_empty(),
    };
    let mut found = Found { words: &words, best: Vec::new() };
    found.read(&Place { ont: after, id: here, saved: true, hide: held, scrub: None, base: built, own: Some((&own, &was)), skip: &skip });
    if let Some(a) = around {
        // the spaces this one builds on are read in it, as above
        let bases: HashSet<&str> = after.used.iter().filter_map(|l| l.strip_prefix("space ")).collect();
        for (id, l) in &a.spaces {
            if found.done() {
                break;
            }
            if *id == a.id || *id == here || bases.contains(id.as_str()) {
                continue;
            }
            let set = l.private_set();
            let hidden = !a.sees_private && !set.is_empty();
            let scrub = if hidden { Some(l.scrub()) } else { None };
            found.read(&Place { ont: &l.ont, id, saved: false, hide: if hidden { Some(set) } else { None }, scrub, base: a.bases.contains(id), own: None, skip: &skip });
        }
    }
    found.best.into_iter().map(|h| json!({ "space": h.space, "item": h.item, "says": h.says })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_name_is_matched_as_whole_words_with_underscores_read_as_spaces() {
        let w = Words::new(&["region_code"]);
        assert_eq!(w.hit("Each table has a region code. Nothing else.", None), Some((0, "Each table has a region code.".to_string())));
        assert_eq!(w.hit("We keep region_code as sent.", None).map(|h| h.1), Some("We keep region_code as sent.".to_string()));
        assert_eq!(w.hit("REGION-CODE is upper case here", None).map(|h| h.0), Some(0));
        assert_eq!(w.hit("A region, then a code.", None), None, "the words in order, side by side");
        let w = Words::new(&["region"]);
        assert_eq!(w.hit("The regional and national tables are kept apart.", None), None, "whole words only");
        assert_eq!(w.hit("Orders per day. Do not combine channels that share a region tag! The rest stays.", None).map(|h| h.1), Some("Do not combine channels that share a region tag!".to_string()));
        assert_eq!(w.hit("Version 1.5 of the region list", None), Some((0, "Version 1.5 of the region list".to_string())), "a number's point ends no sentence");
        assert!(w.index_of("Region") == Some(0) && w.index_of("region_code").is_none());
        // two fields at once: a field's own name is looked for first in its own words
        let w = Words::new(&["channel", "region"]);
        assert_eq!(w.hit("One channel per region.", None).map(|h| h.0), Some(0));
        assert_eq!(w.index_of("region").and_then(|n| w.hit("One channel per region.", Some(n))).map(|h| h.0), Some(1));
    }

    #[test]
    fn a_description_is_cut_at_a_sentence_and_a_decision_ends_as_one() {
        let long = format!("{} Then a second sentence that is much too long to fit {}.", "First sentence here.", "x ".repeat(300));
        assert_eq!(cut(&long, 400), "First sentence here.");
        assert_eq!(cut("Short\n and   plain.", 400), "Short and plain.");
        let words = "word ".repeat(100);
        let c = cut(&words, 50);
        assert!(c.ends_with('…') && c.chars().count() <= 50, "{}", c);
        assert_eq!(closed("one row per day"), "one row per day.");
        assert_eq!(closed("Is it?"), "Is it?");
        assert_eq!(sentences("One. Two!\nThree"), vec!["One.", "Two!", "Three"]);
    }

    #[test]
    fn only_decisions_in_force_are_quoted() {
        let d = |id: Option<&str>, at: &str, statement: &str, status: Option<&str>, supersedes: Option<&str>| Decision { id: id.map(str::to_string), by: "Dana".into(), at: at.into(), statement: statement.into(), status: status.map(str::to_string), supersedes: supersedes.map(str::to_string), ..Default::default() };
        let list = vec![
            d(Some("D-1"), "2026-12-01", "One row a day", None, None),
            d(None, "2026-12-02", "Which region tag?", Some("open"), None),
            d(Some("D-3"), "2026-12-03", "One row a day and market", None, Some("D-1")),
            d(None, "2026-12-04", "", None, None),
        ];
        let kept: Vec<&str> = standing(&list).into_iter().map(|(_, d)| d.statement.as_str()).collect();
        assert_eq!(kept, vec!["One row a day and market"]);
        assert_eq!(standing(&list)[0].0, 3, "its place in the list, as the private set counts it");
    }
}
