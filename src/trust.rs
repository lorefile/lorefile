//! Evidence grades: who stands behind each definition. One file per space,
//! `trust.yaml`, written by Lorefile only, one line per graded thing:
//!
//! ```yaml
//! trust:
//!   metrics:
//!     success: { grade: checked, by: "Priya via page", at: 2026-11-28, of: 3f9a1c2e70b4, against: shop_bigquery, note: "…" }
//! ```
//!
//! Three grades, lowest first: proposed (an agent wrote it, no person has
//! looked), accepted (a person stands behind the words), checked (a person ran
//! it against real rows). No entry is ungraded. Every entry carries `of`, a
//! fingerprint of the thing as compiled, so a change made behind the grade's
//! back (a hand edit, a merge, another tool) makes the grade stop counting.
//!
//! A grade moves up only by a person's click and down by itself when the
//! definition changes. This module holds the rules; `edit` writes the file in
//! the same commit as the facts, and `mcp`, the CLI and the page read the
//! sentences from here so they all say the same thing.

use crate::ontology::Ontology;
use crate::schema::{Grade, TrustBook, TrustRecord};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;

/// The file's name, at the root of the space.
pub const FILE: &str = "trust.yaml";
/// Where the grades of private definitions live (format 5 spec, B2): never in `trust.yaml`, which
/// Share pushes, so no private name travels through it. It stays on this computer with the rest
/// of `private/`.
pub const PRIVATE_FILE: &str = "private/trust.yaml";

/// `other`'s grades laid into `book`: for a name both hold, `other`'s wins when `other_wins` (it is
/// private/trust.yaml), else `book`'s stays. `distinct:` pairs are joined, each once.
pub fn merge(book: &mut TrustBook, other: TrustBook, other_wins: bool) {
    for k in Kind::ALL {
        let into = entries_mut(book, k);
        for (n, r) in entries(&other, k) {
            if other_wins || !into.contains_key(n) {
                into.insert(n.clone(), r.clone());
            }
        }
    }
    for d in other.distinct {
        if !book.distinct.contains(&d) {
            book.distinct.push(d);
        }
    }
}

/// The grades in `private/trust.yaml`, laid into `book` (they win for a name both hold): what a
/// grade change reads before it writes. Nothing when the file is not there.
pub fn merge_private(root: &std::path::Path, book: &mut TrustBook) -> Result<(), String> {
    let text = crate::store::read(root, PRIVATE_FILE).unwrap_or_default();
    let p = parse(&text).map_err(|e| e.replace("trust.yaml", PRIVATE_FILE))?;
    merge(book, p, true);
    Ok(())
}

/// `book` split for writing: the grades of what is private in `ont` (for `private/trust.yaml`),
/// and the rest (for `trust.yaml`). A `distinct:` pair that names a private definition goes with
/// them.
pub fn split_private(ont: &Ontology, book: &TrustBook) -> (TrustBook, TrustBook) {
    let set = crate::private::PrivateSet::of(ont);
    if set.is_empty() {
        return (book.clone(), TrustBook::default());
    }
    let mut shared = TrustBook::default();
    let mut private = TrustBook::default();
    for k in Kind::ALL {
        for (n, r) in entries(book, k) {
            let to = if crate::private::trust_private(&set, k, n) { &mut private } else { &mut shared };
            entries_mut(to, k).insert(n.clone(), r.clone());
        }
    }
    for d in &book.distinct {
        let hid = [&d.a, &d.b].iter().any(|x| crate::private::distinct_private(&set, x));
        if hid { private.distinct.push(d.clone()) } else { shared.distinct.push(d.clone()) }
    }
    (shared, private)
}

/// What an agent or the page's raw editor is told when it tries to write the file.
pub const REFUSED: &str = "trust.yaml is written by Lorefile when a person accepts or checks something";

/// The kinds that carry a grade: four since the first version, and five more in format 5 (an
/// entity, its fields with it; a link; an action; a function; a source, a website's pages and
/// notes with it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Metric,
    Binding,
    Term,
    Guardrail,
    Entity,
    Link,
    Action,
    Function,
    Source,
    /// A known question (preview `known-questions@1`, 0.4.22): graded as a metric is, and its check
    /// lapses when anything it uses changes.
    Question,
}

impl Kind {
    /// Every kind `trust.yaml` holds, in the file's order: what is read, kept, written back,
    /// stamped by a save and checked for W113 and W114.
    pub const ALL: [Kind; 10] = [Kind::Metric, Kind::Binding, Kind::Term, Kind::Guardrail, Kind::Entity, Kind::Link, Kind::Action, Kind::Function, Kind::Source, Kind::Question];

    /// The four kinds graded since the first version: what the summary's Trust line, an area's
    /// review (Accept this area, the board, In use not reviewed) and Vouch for all count. The five
    /// format 5 added are graded one at a time (Looks right, Mark as checked) until those take them.
    pub const FIRST: [Kind; 4] = [Kind::Metric, Kind::Binding, Kind::Term, Kind::Guardrail];

    /// One of the four first kinds.
    pub fn is_first(&self) -> bool {
        Kind::FIRST.contains(self)
    }

    /// The kind as JSON says it (`"metric"`, `"binding"`, `"action"`), which `parse` reads back.
    pub fn id(&self) -> &'static str {
        match self {
            Kind::Metric => "metric",
            Kind::Binding => "binding",
            Kind::Term => "term",
            Kind::Guardrail => "guardrail",
            Kind::Entity => "entity",
            Kind::Link => "link",
            Kind::Action => "action",
            Kind::Function => "function",
            Kind::Source => "source",
            Kind::Question => "question",
        }
    }

    /// The mapping's key in `trust.yaml`.
    pub fn key(&self) -> &'static str {
        match self {
            Kind::Metric => "metrics",
            Kind::Binding => "bindings",
            Kind::Term => "terms",
            Kind::Guardrail => "guardrails",
            Kind::Entity => "entities",
            Kind::Link => "links",
            Kind::Action => "actions",
            Kind::Function => "functions",
            Kind::Source => "sources",
            Kind::Question => "questions",
        }
    }

    /// The word a person reads: "metric success", "word basket".
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Metric => "metric",
            Kind::Binding => "data binding",
            Kind::Term => "word",
            Kind::Guardrail => "guardrail",
            Kind::Entity => "entity",
            Kind::Link => "link",
            Kind::Action => "action",
            Kind::Function => "function",
            Kind::Source => "source",
            Kind::Question => "known question",
        }
    }

    /// What the thing is, in a sentence: "this definition", "this choice of source".
    fn noun(&self) -> &'static str {
        match self {
            Kind::Metric => "definition",
            Kind::Binding => "choice of source",
            Kind::Term => "also-called word",
            Kind::Guardrail => "guardrail",
            Kind::Entity => "entity",
            Kind::Link => "link",
            Kind::Action => "action",
            Kind::Function => "function",
            Kind::Source => "source",
            Kind::Question => "recipe",
        }
    }

    /// The kind and the name in the page's words: "metric promo_sale_revenue", "source of
    /// PromoSale", "also-called word \"promo line\"", "guardrail RET-001", "entity Supplier",
    /// "link Supplier.supplies", "action refund_order", "function email_supplier", "source shop".
    pub fn name_words(&self, name: &str) -> String {
        match self {
            Kind::Metric => format!("metric {}", name),
            Kind::Binding => format!("source of {}", name),
            Kind::Term => format!("also-called word \"{}\"", name),
            Kind::Guardrail => format!("guardrail {}", name),
            Kind::Entity | Kind::Link | Kind::Action | Kind::Function | Kind::Source | Kind::Question => format!("{} {}", self.word(), name),
        }
    }

    /// A kind from what a person or the page typed. `source` is the source itself (format 5);
    /// an entity's binding is `binding` (or `bindings`, `data binding`).
    pub fn parse(s: &str) -> Option<Kind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "metric" | "metrics" => Some(Kind::Metric),
            "binding" | "bindings" | "data binding" | "data bindings" => Some(Kind::Binding),
            "term" | "terms" | "word" | "words" | "glossary" => Some(Kind::Term),
            "guardrail" | "guardrails" | "rule" | "rules" | "constraint" | "constraints" => Some(Kind::Guardrail),
            "entity" | "entities" => Some(Kind::Entity),
            "link" | "links" | "relationship" | "relationships" => Some(Kind::Link),
            "action" | "actions" => Some(Kind::Action),
            "function" | "functions" => Some(Kind::Function),
            "source" | "sources" => Some(Kind::Source),
            "question" | "questions" | "known question" | "known questions" | "known_question" => Some(Kind::Question),
            _ => None,
        }
    }

    /// A word has no rows to be checked against.
    pub fn can_be_checked(&self) -> bool {
        *self != Kind::Term
    }

    /// What a line of `trust.yaml` is about, as a diagnostic names it: a binding's subject is its
    /// entity, and a link's (`From.name`) the entity it starts at, as every other link line says.
    pub fn subject<'a>(&self, name: &'a str) -> (&'static str, &'a str) {
        match self {
            Kind::Metric => ("metric", name),
            Kind::Binding | Kind::Entity => ("entity", name),
            Kind::Term => ("term", name),
            Kind::Guardrail => ("guardrail", name),
            Kind::Link => ("entity", name.split_once('.').map(|(from, _)| from).unwrap_or(name)),
            Kind::Action => ("action", name),
            Kind::Function => ("function", name),
            Kind::Source => ("source", name),
            Kind::Question => ("question", name),
        }
    }
}

pub fn entries(book: &TrustBook, k: Kind) -> &IndexMap<String, TrustRecord> {
    match k {
        Kind::Metric => &book.metrics,
        Kind::Binding => &book.bindings,
        Kind::Term => &book.terms,
        Kind::Guardrail => &book.guardrails,
        Kind::Entity => &book.entities,
        Kind::Link => &book.links,
        Kind::Action => &book.actions,
        Kind::Function => &book.functions,
        Kind::Source => &book.sources,
        Kind::Question => &book.questions,
    }
}

pub fn entries_mut(book: &mut TrustBook, k: Kind) -> &mut IndexMap<String, TrustRecord> {
    match k {
        Kind::Metric => &mut book.metrics,
        Kind::Binding => &mut book.bindings,
        Kind::Term => &mut book.terms,
        Kind::Guardrail => &mut book.guardrails,
        Kind::Entity => &mut book.entities,
        Kind::Link => &mut book.links,
        Kind::Action => &mut book.actions,
        Kind::Function => &mut book.functions,
        Kind::Source => &mut book.sources,
        Kind::Question => &mut book.questions,
    }
}

// ---------------------------------------------------------------------------
// The fingerprint
// ---------------------------------------------------------------------------

/// FNV-1a, 64 bits: written here so the value never changes between Rust
/// versions (the standard library's hasher may).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// JSON with the keys of every object sorted, so key order never matters.
fn canonical(v: &Json, out: &mut String) {
    match v {
        Json::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                canonical(&m[*k], out);
            }
            out.push('}');
        }
        Json::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

/// The first 12 hex characters of the hash of the value's canonical JSON.
pub fn fingerprint(v: &Json) -> String {
    let mut s = String::new();
    canonical(v, &mut s);
    format!("{:016x}", fnv1a(s.as_bytes()))[..12].to_string()
}

/// The key under which a metric's or binding's fingerprint carries the
/// definitions of the sources it reads (never written to a file).
const READS: &str = "reads";

/// What a person typed as a check's note, made safe to keep: control
/// characters become spaces (YAML refuses them) and it is kept to a few lines.
pub fn clean_note(s: &str) -> String {
    let flat: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > NOTE_MAX {
        let cut: String = flat.chars().take(NOTE_MAX).collect();
        format!("{}…", cut.trim_end())
    } else {
        flat
    }
}

/// The longest note a check keeps.
pub const NOTE_MAX: usize = 500;

fn without(mut v: Json, keys: &[&str]) -> Json {
    if let Some(m) = v.as_object_mut() {
        for k in keys {
            m.remove(*k);
        }
    }
    v
}

/// A format 4 space read in memory has each source setting named like a format 5 key (`private`,
/// `retired`, `iri`, `extra`) renamed `x_<name>` (`migrate::SOURCE_KEYS`). Its fingerprints are
/// compared with the definitions as format 4 named them (spec E3), so the setting is given its old
/// name back here, and a grade 0.3.x gave what reads the source still matches (0.4.0 review, E5).
/// A space that is format 5 on disk is left as it is.
fn as_format_4_named(ont: &Ontology, connection: &str, v: &mut Json) {
    if ont.older_format.is_none() {
        return;
    }
    let Some(m) = v.as_object_mut() else { return };
    for c in ont.migrated.iter().filter(|c| c.row == crate::migrate::Row::SourceSetting && c.at == connection) {
        if let Some(x) = m.remove(&c.to) {
            m.insert(c.from.clone(), x);
        }
    }
}

/// A guardrail as it is graded: everything but its file.
fn guardrail_value(c: &crate::schema::Constraint) -> Json {
    without(serde_json::to_value(c).unwrap_or(Json::Null), &["file"])
}

/// Everything that can carry a grade of one kind, as compiled: name → value.
/// Loader-set fields (`file`) are left out, so moving a thing to another
/// file is not a change.
pub fn things(ont: &Ontology, k: Kind) -> IndexMap<String, Json> {
    let mut out = IndexMap::new();
    // The sources a metric or binding reads are part of what was graded: the
    // same recipe over another project, dataset or MCP server is another
    // number. Each connection's definition rides along (its words left out, and
    // who owns it, its authority, sensitivity and retention: saying those
    // changes no row), so re-pointing a source stops the grades of everything
    // that reads it.
    let reads = |conns: Vec<&str>| -> Json {
        let mut m = Map::new();
        for c in conns {
            if let Some(s) = ont.sources.get(c) {
                let mut v = without(serde_json::to_value(s).unwrap_or(Json::Null), &["file", "description", "owner", "authority", "sensitivity", "retention"]);
                as_format_4_named(ont, c, &mut v);
                m.insert(c.to_string(), v);
            }
        }
        Json::Object(m)
    };
    match k {
        Kind::Metric => {
            for m in ont.metrics.values() {
                let mut v = without(serde_json::to_value(m).unwrap_or(Json::Null), &["file"]);
                let conns: Vec<&str> = m.source.iter().map(|s| s.connection.as_str()).chain(m.variants.iter().map(|x| x.source.connection.as_str())).collect();
                if !conns.is_empty() {
                    v[READS] = reads(conns);
                }
                out.insert(m.name.clone(), v);
            }
        }
        Kind::Binding => {
            // the entity's name, its key field and its `source:` block: a field
            // description added to the entity does not disturb the binding's grade
            for t in ont.types.values() {
                if let Some(s) = &t.source {
                    // a decision on the binding is words: it is no part of what was graded
                    let src = without(serde_json::to_value(s).unwrap_or(Json::Null), &["decided"]);
                    out.insert(t.name.clone(), json!({ "entity": t.name, "key": t.key_property(), "source": src, READS: reads(vec![s.connection.as_str()]) }));
                } else if t.is_where_kind() {
                    // a kind that picks its parent's rows: graded on its own, and re-pointing the
                    // parent's source changes what was graded, so it reads "changed since" too
                    let base = t.rows_of.as_ref().and_then(|b| ont.types.get(b));
                    let src = base.and_then(|b| b.source.clone());
                    let conns: Vec<&str> = src.as_ref().map(|s| vec![s.connection.as_str()]).unwrap_or_default();
                    out.insert(t.name.clone(), json!({ "entity": t.name, "key": t.key_property(), "extends": t.parent, "where": t.where_all, "rows_of": t.rows_of, "source": src, READS: reads(conns) }));
                }
            }
        }
        Kind::Term => {
            // a word written twice (two meanings, two files) is graded as one
            // thing: every entry counts, so adding a second meaning is a change
            for g in &ont.glossary {
                let v = serde_json::to_value(g).unwrap_or(Json::Null);
                match out.get_mut(&g.term) {
                    None => {
                        out.insert(g.term.clone(), v);
                    }
                    Some(Json::Array(a)) => a.push(v),
                    Some(first) => {
                        let one = first.take();
                        *first = json!([one, v]);
                    }
                }
            }
        }
        Kind::Guardrail => {
            for c in ont.constraints.values() {
                out.insert(c.id.clone(), guardrail_value(c));
            }
        }
        // The five kinds format 5 grades. Each is the definition as compiled, with `file` and
        // `extra:` left out: `extra:` is read by no check (a copy that ignores it answers every
        // check the same), so changing an icon is no change to what a person stood behind. A
        // format 5 key that is absent (`private`, `retired`, `iri`) is absent from the value too.
        Kind::Entity => {
            // its name, words, fields (its own and those its field sets bring; a parent's are
            // graded with the parent), `extends`/`where`, inline rows, waivers and the rest. Left
            // out: its binding (`source:`, graded as the binding), its links (graded each on
            // their own) and its area (where it is filed, like its file)
            for t in ont.types.values() {
                let mut v = without(serde_json::to_value(t).unwrap_or(Json::Null), &["file", "extra", "source", "relationships", "area"]);
                let fields: Map<String, Json> = t.local_properties().map(|(n, p)| (n.clone(), without(serde_json::to_value(p.normalize()).unwrap_or(Json::Null), &["extra"]))).collect();
                v["properties"] = Json::Object(fields);
                // a used entity this space extends (#71): the rows the extension adds are data, so a
                // grade given to the entity holds while only they change
                if !t.row_from.is_empty() {
                    let base_rows: Vec<Json> = t.instances.iter().zip(&t.row_from).filter(|(_, f)| f.starts_with("uses/")).map(|(r, _)| serde_json::to_value(r).unwrap_or(Json::Null)).collect();
                    v["instances"] = Json::Array(base_rows);
                }
                out.insert(t.name.clone(), v);
            }
        }
        Kind::Link => {
            // a link is named `From.name`; one with its own rows (`source:`) reads its source, as
            // a binding does
            for r in &ont.relationships {
                let mut v = without(serde_json::to_value(r).unwrap_or(Json::Null), &["file", "extra"]);
                if let Some(s) = &r.source {
                    v[READS] = reads(vec![s.connection.as_str()]);
                }
                out.insert(r.qualified(), v);
            }
        }
        Kind::Action => {
            for a in ont.actions.values() {
                out.insert(a.name.clone(), without(serde_json::to_value(a).unwrap_or(Json::Null), &["file", "extra"]));
            }
        }
        Kind::Function => {
            for f in ont.functions.values() {
                out.insert(f.name.clone(), without(serde_json::to_value(f).unwrap_or(Json::Null), &["file", "extra"]));
            }
        }
        Kind::Source => {
            // every setting, a website's pages and notes with them
            for (name, s) in &ont.sources {
                out.insert(name.clone(), without(serde_json::to_value(s).unwrap_or(Json::Null), &["file", "extra"]));
            }
        }
        // a known question: its recipe, and the fingerprint of each definition it uses (`reads`)
        Kind::Question => out = crate::questions::graded_values(ont),
    }
    // a review date is left out of every kind's value, as `file` and `extra:` are
    for v in out.values_mut() {
        drop_review(v);
    }
    out
}

/// `review_by` taken out of a definition's value (preview `review-by@1`, #77): its own, and its
/// fields', links', variants' and every decision's. Only the keys inside each field are looked at,
/// so a field that happens to be called `review_by` (a key of `properties`) stays. A review date
/// is about attention, not about what a person stood behind: setting one never resets a grade.
fn drop_review(v: &mut Json) {
    match v {
        Json::Array(a) => a.iter_mut().for_each(drop_review),
        Json::Object(m) => {
            m.remove("review_by");
            for k in ["decided", "variants"] {
                if let Some(Json::Array(a)) = m.get_mut(k) {
                    a.iter_mut().for_each(drop_review);
                }
            }
            for k in ["properties", "relationships"] {
                if let Some(Json::Object(items)) = m.get_mut(k) {
                    items.values_mut().for_each(drop_review);
                }
            }
        }
        _ => {}
    }
}

/// The words of a definition: what a person may change and keep a check (`recipe`).
const WORDS: [&str; 6] = ["description", "rationale", "caveats", "owner", "tags", "decided"];

/// The part of a thing a check depends on: its words (description,
/// rationale, caveats, owner, tags, decided) left out. A person changing only these
/// keeps a checked grade; changing the rest makes it accepted. The four first kinds' recipes are
/// as they were before format 5.
pub(crate) fn recipe(k: Kind, v: &Json) -> Json {
    match k {
        // who decided it, when and where (`decided:`) are words too: recording a decision changes no number
        Kind::Metric => {
            let mut r = without(v.clone(), &["description", "caveats", "owner", "tags", "decided"]);
            if let Some(vs) = r.get_mut("variants").and_then(|x| x.as_array_mut()) {
                for x in vs.iter_mut() {
                    if let Some(m) = x.as_object_mut() {
                        m.remove("description");
                        m.remove("decided");
                    }
                }
            }
            r
        }
        Kind::Guardrail => without(v.clone(), &["name", "description", "rationale", "owner", "tags", "decided"]),
        Kind::Term => without(v.clone(), &["description", "decided"]),
        Kind::Binding => v.clone(),
        // an entity's words, and each field's
        Kind::Entity => {
            let mut r = without(v.clone(), &WORDS);
            if let Some(fs) = r.get_mut("properties").and_then(|x| x.as_object_mut()) {
                for f in fs.values_mut() {
                    if let Some(m) = f.as_object_mut() {
                        m.remove("description");
                        m.remove("decided");
                    }
                }
            }
            r
        }
        Kind::Link | Kind::Function => without(v.clone(), &WORDS),
        // what it does to the world, said in words, is words too
        Kind::Action => {
            let mut r = without(v.clone(), &WORDS);
            if let Some(m) = r.as_object_mut() {
                m.remove("side_effects");
            }
            r
        }
        // what a metric or binding reading the source is graded on (`reads`): who answers for it,
        // how far its rows are the truth, who may see them and how long they are kept change no row
        Kind::Source => {
            let mut r = without(v.clone(), &WORDS);
            if let Some(m) = r.as_object_mut() {
                for k in ["authority", "sensitivity", "retention"] {
                    m.remove(k);
                }
            }
            r
        }
        // how people ask it, its caveats, owner and tags are words: the recipe is the rest
        Kind::Question => without(v.clone(), &crate::questions::WORDS),
    }
}

// ---------------------------------------------------------------------------
// Resolved grades
// ---------------------------------------------------------------------------

/// What a thing's grade is right now.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The grade that counts; `None` is ungraded (no entry, or changed since).
    pub grade: Option<Grade>,
    /// The entry in `trust.yaml`, if any.
    pub record: Option<TrustRecord>,
    /// There is an entry, but the thing no longer matches its fingerprint.
    pub changed: bool,
}

impl Status {
    /// A known question whose check lapsed (0.4.22 review): a person had accepted or checked it, then something it
    /// uses changed. A person who runs it again may check it again in one step, as a re-check is.
    pub fn lapsed_question(&self, kind: Kind) -> bool {
        kind == Kind::Question && self.grade.is_none() && self.changed && self.record.as_ref().is_some_and(|r| matches!(r.grade, Grade::Checked | Grade::Accepted))
    }
}

/// "24 Nov" from "2026-11-24"; anything else as it is.
pub fn short_date(at: &str) -> String {
    chrono::NaiveDate::parse_from_str(at.trim(), "%Y-%m-%d").map(|d| d.format("%-d %b").to_string()).unwrap_or_else(|_| at.to_string())
}

/// "Priya" from "Priya via page"; "a person" from "person via page"; "an agent" from "agent via MCP".
pub fn who_said(by: &str) -> String {
    let by = by.trim();
    let name = by.split(" via ").next().unwrap_or(by).trim();
    match name.to_ascii_lowercase().as_str() {
        "" | "person" => "a person".into(),
        "agent" => "an agent".into(),
        _ => name.to_string(),
    }
}

/// A definition graded proposed by an import from the command line (`lorefile import … --by
/// Priya`, "person via CLI", or "assets drafting agent via CLI" when an agent ran it and named
/// itself), or by a person: worded as that import, by the name it was given. The grade is the
/// same, as nobody has reviewed it; only the words say who wrote it.
pub fn imported_by_person(r: &TrustRecord) -> bool {
    r.grade == Grade::Proposed && !r.by.trim().is_empty() && (Who::of(&r.by) == Who::Person || r.by.trim_end().ends_with(" via CLI"))
}

/// Who wrote some definitions graded proposed: how many an agent proposed, how many a person
/// imported, and who imported them.
#[derive(Debug, Clone, Default)]
pub struct Authors {
    pub agent: usize,
    pub imported: usize,
    pub importers: Vec<String>,
}

impl Authors {
    pub fn add(&mut self, r: &TrustRecord) {
        if r.grade != Grade::Proposed {
            return;
        }
        if imported_by_person(r) {
            self.imported += 1;
            let who = who_said(&r.by);
            if !self.importers.contains(&who) {
                self.importers.push(who);
            }
        } else {
            self.agent += 1;
        }
    }

    /// "Priya", "Priya and Sam", "3 people".
    pub fn importers_words(&self) -> String {
        match self.importers.as_slice() {
            [] => "a person".into(),
            [a] => a.clone(),
            [a, b] => format!("{} and {}", a, b),
            many => format!("{} people", many.len()),
        }
    }

    /// What comes before "them": "an agent proposed", "Priya imported", "an agent proposed or
    /// Priya imported".
    pub fn wrote(&self) -> String {
        match (self.agent, self.imported) {
            (_, 0) => "an agent proposed".into(),
            (0, _) => format!("{} imported", self.importers_words()),
            _ => format!("an agent proposed or {} imported", self.importers_words()),
        }
    }
}

impl Status {
    pub fn word(&self) -> &'static str {
        self.grade.map(|g| g.word()).unwrap_or("ungraded")
    }

    /// The sentence an agent can use as it is. `None` for an ungraded thing nobody ever graded.
    pub fn say(&self, k: Kind) -> Option<String> {
        let r = self.record.as_ref()?;
        let when = short_date(&r.at);
        let who = who_said(&r.by);
        if self.changed {
            return Some(format!(
                "Changed since it was {} on {} ({}); no person has reviewed the new version, so treat it as unverified.",
                r.grade.word(), when, who
            ));
        }
        Some(match r.grade {
            Grade::Proposed if imported_by_person(r) => format!("Unverified: {} imported this {} on {} and nobody has reviewed it yet.", who, k.noun(), when),
            Grade::Proposed => format!("Unverified: an agent proposed this {} on {} and no person has reviewed it.", k.noun(), when),
            Grade::Accepted if k.can_be_checked() => format!("Accepted by {} on {}: a person stands behind this {}; nobody has recorded checking it against data.", who, when, k.noun()),
            Grade::Accepted => format!("Accepted by {} on {}: a person stands behind this {}.", who, when, k.noun()),
            Grade::Checked => format!("Checked against {} by {} on {}.", r.against.as_deref().unwrap_or("a source"), who, when),
        })
    }

    /// The `trust` object `describe` returns.
    pub fn to_json(&self, k: Kind) -> Json {
        let mut j = json!({ "grade": self.word() });
        if let Some(r) = &self.record {
            if self.changed {
                j["changed_since"] = json!(format!("{} {}", r.grade.word(), r.at));
                j["was_by"] = json!(r.by);
            } else {
                j["by"] = json!(r.by);
                j["at"] = json!(r.at);
                if let Some(a) = &r.against {
                    j["against"] = json!(a);
                }
                if let Some(n) = &r.note {
                    j["note"] = json!(n);
                }
                // who first accepted it, kept when a check replaced the record (format 5)
                if let Some(a) = &r.accepted_by {
                    j["accepted_by"] = json!(a);
                }
                if let Some(a) = &r.accepted_at {
                    j["accepted_at"] = json!(a);
                }
            }
        }
        if let Some(s) = self.say(k) {
            j["say"] = json!(s);
        }
        j
    }

    /// The short mark `summary` puts on a line: only proposed and checked things get one.
    pub fn mark(&self) -> Option<String> {
        let r = self.record.as_ref()?;
        match self.grade? {
            Grade::Proposed if imported_by_person(r) => Some(format!("UNVERIFIED: imported by {}, nobody has reviewed it", who_said(&r.by))),
            Grade::Proposed => Some("UNVERIFIED: an agent proposed it, nobody has reviewed it".into()),
            Grade::Checked => Some(format!("checked {}{}", r.at, r.against.as_ref().map(|a| format!(" against {}", a)).unwrap_or_default())),
            Grade::Accepted => None,
        }
    }
}

/// Every graded thing's status, worked out once when the space loads.
#[derive(Debug, Clone, Default)]
pub struct Graded {
    /// The space has a `trust.yaml`.
    pub has_file: bool,
    map: HashMap<(Kind, String), Status>,
    /// Every thing of the four first kinds (`Kind::FIRST`) that can carry a grade, in order, so
    /// counts and lists cover the ungraded too: what the summary's Trust line, an area's review
    /// and Vouch for all count.
    pub all: Vec<(Kind, String)>,
    /// Every thing of the five kinds format 5 grades too (an entity, a link, an action, a function,
    /// a source), in order. `every()` is both lists.
    pub more: Vec<(Kind, String)>,
    /// Entries naming something that does not exist (W114), of every kind.
    pub orphans: Vec<(Kind, String, TrustRecord)>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Counts {
    pub checked: usize,
    pub accepted: usize,
    pub proposed: usize,
    pub ungraded: usize,
    /// Of the ungraded, how many were graded once and changed since.
    pub changed: usize,
    /// Of the proposed, how many a person imported (`lorefile import … --by`) rather than an
    /// agent wrote; left out when none.
    #[serde(skip_serializing_if = "is_zero")]
    pub imported: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Graded {
    pub fn get(&self, k: Kind, name: &str) -> Status {
        self.map.get(&(k, name.to_string())).cloned().unwrap_or_default()
    }

    /// Only the grades `keep` lets through: what a caller who may not see private definitions
    /// reads (format 5 spec, B5). The grades kept are the ones worked out on the whole space.
    pub fn retain(&mut self, keep: impl Fn(Kind, &str) -> bool) {
        self.map.retain(|(k, n), _| keep(*k, n));
        self.all.retain(|(k, n)| keep(*k, n));
        self.more.retain(|(k, n)| keep(*k, n));
        self.orphans.retain(|(k, n, _)| keep(*k, n));
    }

    /// Every thing that can carry a grade, of every kind: the four first kinds, then the five.
    pub fn every(&self) -> impl Iterator<Item = &(Kind, String)> {
        self.all.iter().chain(self.more.iter())
    }

    /// The counts over the four first kinds, as the summary's Trust line says them.
    pub fn counts(&self) -> Counts {
        self.counts_of(self.all.iter())
    }

    /// The counts of each kind, every kind with something to grade: `{ "metric": {…}, "action": {…} }`.
    pub fn counts_by_kind(&self) -> Map<String, Json> {
        let mut m = Map::new();
        for k in Kind::ALL {
            let of: Vec<&(Kind, String)> = self.every().filter(|(x, _)| *x == k).collect();
            if !of.is_empty() {
                m.insert(k.id().to_string(), json!(self.counts_of(of.into_iter())));
            }
        }
        m
    }

    fn counts_of<'a>(&self, items: impl Iterator<Item = &'a (Kind, String)>) -> Counts {
        let mut c = Counts::default();
        for (k, n) in items {
            let s = self.get(*k, n);
            match s.grade {
                Some(Grade::Checked) => c.checked += 1,
                Some(Grade::Accepted) => c.accepted += 1,
                Some(Grade::Proposed) => {
                    c.proposed += 1;
                    if s.record.as_ref().map(imported_by_person).unwrap_or(false) {
                        c.imported += 1;
                    }
                }
                None => {
                    c.ungraded += 1;
                    if s.changed {
                        c.changed += 1;
                    }
                }
            }
        }
        c
    }

    /// One row per thing of the four first kinds, for the page's lists by area (In use, not
    /// reviewed), which count what Accept this area takes.
    pub fn list(&self) -> Vec<Json> {
        self.all.iter().map(|(k, n)| self.row(*k, n)).collect()
    }

    /// One row per thing that can carry a grade, of every kind: `GET /api/trust` and `lorefile trust`.
    pub fn list_every(&self) -> Vec<Json> {
        self.every().map(|(k, n)| self.row(*k, n)).collect()
    }

    fn row(&self, k: Kind, n: &str) -> Json {
        let mut j = self.get(k, n).to_json(k);
        j["kind"] = json!(k);
        j["name"] = json!(n);
        j
    }

    /// Who wrote the definitions graded proposed among these.
    pub fn authors<'a>(&self, items: impl IntoIterator<Item = (Kind, &'a str)>) -> Authors {
        let mut a = Authors::default();
        for (k, n) in items {
            let s = self.get(k, n);
            if let (Some(Grade::Proposed), Some(r)) = (s.grade, &s.record) {
                a.add(r);
            }
        }
        a
    }

    /// The one Trust line at the top of `summary`. A person's import is worded as theirs.
    pub fn line(&self) -> String {
        let c = self.counts();
        let proposed = match c.imported {
            0 => format!("{} proposed by an agent and not reviewed", c.proposed),
            i => {
                let who = self.authors(self.all.iter().map(|(k, n)| (*k, n.as_str()))).importers_words();
                if i == c.proposed {
                    format!("{} imported by {} and not reviewed", i, who)
                } else {
                    format!("{} proposed by an agent and {} imported by {}, not reviewed", c.proposed - i, i, who)
                }
            }
        };
        let mut parts = vec![format!("{} checked against data", c.checked), format!("{} accepted by a person", c.accepted), proposed, format!("{} ungraded", c.ungraded)];
        if c.changed > 0 {
            parts.push(format!("({} of them changed since a person graded them)", c.changed));
        }
        format!(
            "Trust (metrics, data bindings, glossary words and guardrails): {}. Say \"unverified\" when you use anything marked UNVERIFIED below.",
            parts.join(" · ")
        )
    }
}

/// Work out every grade: an entry counts when the thing still matches its fingerprint.
pub fn resolve(ont: &Ontology) -> Graded {
    let mut g = Graded { has_file: ont.trust.is_some(), ..Default::default() };
    let empty = TrustBook::default();
    let book = ont.trust.as_ref().unwrap_or(&empty);
    for k in Kind::ALL {
        let things = things(ont, k);
        for (name, v) in &things {
            if k.is_first() {
                g.all.push((k, name.clone()));
            } else {
                g.more.push((k, name.clone()));
            }
            if let Some(r) = entries(book, k).get(name) {
                let changed = r.of.trim() != fingerprint(v);
                g.map.insert((k, name.clone()), Status { grade: if changed { None } else { Some(r.grade) }, record: Some(r.clone()), changed });
            }
        }
        for (name, r) in entries(book, k) {
            if !things.contains_key(name) {
                g.orphans.push((k, name.clone(), r.clone()));
            }
        }
    }
    g
}

// ---------------------------------------------------------------------------
// Stamping
// ---------------------------------------------------------------------------

/// Who is saving: the save gate gives an agent's write `proposed` and a person's `accepted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Agent,
    Person,
}

impl Who {
    /// From the words history uses: anything with "agent" in it is an agent.
    pub fn of(via: &str) -> Who {
        if via.to_ascii_lowercase().contains("agent") {
            Who::Agent
        } else {
            Who::Person
        }
    }
}

/// One change to `trust.yaml`.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Set(Kind, String, TrustRecord),
    Remove(Kind, String),
}

/// Today's UTC date: the `at` of a new grade, and of every date Lorefile writes by itself (a
/// decision's `at` when a person accepts a run, the day a person left), one rule for all of them
/// (polish after the 0.3.6 re-check). `LOREFILE_NOW` sets the clock (`crate::rules::clock_now`).
pub fn today() -> String {
    crate::rules::clock_now().format("%Y-%m-%d").to_string()
}

/// What a person's save or Accept does to the grade of a definition that is no longer what was graded.
#[derive(Debug, Clone, PartialEq)]
pub enum Regrade {
    /// The record it has, for the new version, and why.
    Keep(TrustRecord, &'static str),
    /// It was checked against rows it no longer reads: whoever stood behind it still does.
    NotChecked(TrustRecord),
    /// It has no grade that counts, and its own text is the same: nobody reviewed it now either.
    Leave,
    /// Accepted, by whoever saves or accepts.
    Accepted,
}

/// Two versions of a thing with the same text: only what it reads (its source, a parent's rows) differs.
fn reads_only(k: Kind, old: &Json, new: &Json) -> bool {
    // a kind that picks its parent's rows has the parent's `source:` in its value
    let own = |v: &Json| without(v.clone(), if k == Kind::Binding && v.get("rows_of").is_some() { &[READS, "source"] } else { &[READS] });
    fingerprint(&own(old)) == fingerprint(&own(new))
}

/// `Regrade` for one definition: `old` and `new` as graded (`things`), `st` its grade before. The review
/// screen asks it too, so what it says about a grade is what happens.
pub fn regrade(k: Kind, st: &Status, old: &Json, new: &Json) -> Regrade {
    let kept = |r: &TrustRecord| TrustRecord { of: fingerprint(new), ..r.clone() };
    // a known question's check lapses when what it uses changes (decision 5): the check stays as it was,
    // with its old fingerprint, so it reads "was checked by …, X changed" until a person checks it again
    if k == Kind::Question && st.grade == Some(Grade::Checked) && reads_only(k, old, new) {
        return Regrade::Leave;
    }
    match (st.grade, &st.record) {
        // who stands behind a definition doesn't change because someone else named its owner
        (Some(Grade::Checked | Grade::Accepted), Some(r)) if owner_only(old, new) => Regrade::Keep(kept(r), "only its owner changes"),
        (Some(Grade::Checked), Some(r)) if reads_only(k, old, new) => {
            let (by, at) = first_accepted(Some(r));
            Regrade::NotChecked(TrustRecord { grade: Grade::Accepted, by: by.unwrap_or_else(|| r.by.clone()), at: at.unwrap_or_else(|| r.at.clone()), of: fingerprint(new), against: None, note: None, accepted_by: None, accepted_at: None })
        }
        (Some(_), Some(r)) if reads_only(k, old, new) => Regrade::Keep(kept(r), "only what it reads changes"),
        _ if reads_only(k, old, new) => Regrade::Leave,
        (Some(Grade::Checked), Some(r)) if fingerprint(&recipe(k, old)) == fingerprint(&recipe(k, new)) => Regrade::Keep(kept(r), "only its words change"),
        _ => Regrade::Accepted,
    }
}

/// The entries a change makes: compare every graded kind before and after.
/// New or changed things get the grade for `who`; deleted ones lose their
/// entry; a person's words-only change to a checked thing keeps the check
/// with a fresh fingerprint. Things the change did not touch are left alone, and one that changed only
/// through what it reads keeps the grade it had: nobody read it.
pub fn restamp(before: &Ontology, after: &Ontology, who: Who, by: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let at = today();
    for k in Kind::ALL {
        let was = things(before, k);
        let now = things(after, k);
        for (name, v) in &now {
            let of = fingerprint(v);
            let fresh = |grade: Grade| TrustRecord { grade, by: by.to_string(), at: at.clone(), of: of.clone(), against: None, note: None, accepted_by: None, accepted_at: None };
            match was.get(name) {
                Some(old) if fingerprint(old) == of => {}
                Some(old) => {
                    let st = before.graded.get(k, name);
                    let rec = match (who, regrade(k, &st, old, v)) {
                        (_, Regrade::Leave) => continue,
                        (Who::Agent, Regrade::Keep(r, _)) if r.grade == Grade::Proposed => r,
                        (Who::Agent, _) => fresh(Grade::Proposed),
                        (Who::Person, Regrade::Keep(r, _) | Regrade::NotChecked(r)) => r,
                        (Who::Person, Regrade::Accepted) => fresh(Grade::Accepted),
                    };
                    out.push(Entry::Set(k, name.clone(), rec));
                }
                None => out.push(Entry::Set(k, name.clone(), fresh(if who == Who::Agent { Grade::Proposed } else { Grade::Accepted }))),
            }
        }
        for name in was.keys() {
            if !now.contains_key(name) {
                out.push(Entry::Remove(k, name.clone()));
            }
        }
    }
    out
}

/// Who first accepted a thing, and when, for a check that replaces its record (format 5): the
/// accepted record's own `by` and `at`, or what a checked record already kept (checked again).
/// Nothing for a record that says neither.
pub fn first_accepted(old: Option<&TrustRecord>) -> (Option<String>, Option<String>) {
    let some = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    match old {
        Some(r) if r.grade == Grade::Accepted => (some(&r.by), some(&r.at)),
        Some(r) if r.grade == Grade::Checked => (r.accepted_by.as_deref().and_then(some), r.accepted_at.as_deref().and_then(some)),
        _ => (None, None),
    }
}

/// Two versions of a thing differ in their `owner` and nothing else.
pub fn owner_only(old: &Json, new: &Json) -> bool {
    fingerprint(&without(old.clone(), &["owner"])) == fingerprint(&without(new.clone(), &["owner"]))
}

/// The entries a rename or merge of a person makes (Part 1, rename mode): every item that changed
/// only in its owner and whose grade matched before keeps that record with a fresh fingerprint,
/// whatever the grade; items with no record get none; a record already changed since is left as it
/// is, so it stays changed since. A rename is a spelling fix, not a review.
pub fn restamp_keep(before: &Ontology, after: &Ontology) -> Vec<Entry> {
    let mut out = Vec::new();
    for k in Kind::ALL {
        let was = things(before, k);
        for (name, v) in &things(after, k) {
            let Some(old) = was.get(name) else { continue };
            let of = fingerprint(v);
            if fingerprint(old) == of || !owner_only(old, v) {
                continue;
            }
            let st = before.graded.get(k, name);
            if let (Some(_), Some(r)) = (st.grade, st.record) {
                out.push(Entry::Set(k, name.clone(), TrustRecord { of, ..r }));
            }
        }
    }
    out
}

/// Lay the entries over a book. Returns true when it changed.
pub fn apply(book: &mut TrustBook, list: &[Entry]) -> bool {
    let mut changed = false;
    for e in list {
        match e {
            Entry::Set(k, n, r) => {
                let m = entries_mut(book, *k);
                if m.get(n) != Some(r) {
                    m.insert(n.clone(), r.clone());
                    changed = true;
                }
            }
            Entry::Remove(k, n) => {
                if entries_mut(book, *k).shift_remove(n).is_some() {
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Accepted or checked things this change would alter or remove (decision 5:
/// an agent never overwrites them, its change waits for a person), each as a
/// sentence: "metric success is checked (Priya, 28 Nov)".
pub fn would_overwrite_graded(before: &Ontology, after: &Ontology) -> Vec<String> {
    let mut out = Vec::new();
    for k in Kind::ALL {
        let now = things(after, k);
        for (name, old) in things(before, k) {
            let st = before.graded.get(k, &name);
            let Some(grade) = st.grade.filter(|g| *g >= Grade::Accepted) else { continue };
            let touched = match now.get(&name) {
                None => true,
                Some(v) => fingerprint(v) != fingerprint(&old),
            };
            if touched {
                let r = st.record.unwrap_or_else(|| TrustRecord { grade, by: String::new(), at: String::new(), of: String::new(), against: None, note: None, accepted_by: None, accepted_at: None });
                out.push(format!("{} is {} ({}, {})", k.name_words(&name), grade.word(), who_said(&r.by), short_date(&r.at)));
            }
        }
    }
    out
}

/// The `by` words for a person: "Priya via page" when a usable name was
/// given, else "person via page". A name is what the person typed (there are
/// no accounts), so it is kept short and plain, and never says "agent".
pub fn by_words(name: Option<&str>, channel: &str) -> String {
    let n = name.unwrap_or("").trim();
    let ok = !n.is_empty()
        && n.chars().count() <= 60
        && n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\'' | '_'))
        && !n.to_lowercase().contains("agent")
        // nor "as", so no person's name reads as an agent's bound caller (#68)
        && !n.to_lowercase().split_whitespace().any(|w| w == "via" || w == "as");
    if ok {
        format!("{} via {}", n, channel)
    } else {
        format!("person via {}", channel)
    }
}

/// The `by` words for an import (`lorefile import … --by NAME`): "NAME via CLI" for a short
/// plain name, as `by_words` takes one, and also one that says agent ("assets drafting agent"):
/// whoever runs an import, what it brings is graded proposed, so the name only says who drafted
/// it. Else "person via CLI", and `false` when a name was given and set aside.
pub fn import_by_words(name: Option<&str>) -> (String, bool) {
    let n = name.unwrap_or("").trim();
    let plain = !n.is_empty()
        && n.chars().count() <= 60
        && n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\'' | '_'))
        && !n.to_lowercase().split_whitespace().any(|w| w == "via");
    if plain {
        (format!("{} via CLI", n), true)
    } else {
        ("person via CLI".to_string(), n.is_empty())
    }
}

// ---------------------------------------------------------------------------
// Accept this area
// ---------------------------------------------------------------------------

/// The kinds in the order an area's counts are said: entities' sources, guardrails, metrics, words
/// (the big review's order of kinds).
const AREA_ORDER: [Kind; 4] = [Kind::Binding, Kind::Guardrail, Kind::Metric, Kind::Term];

/// Where a definition stands in an area's review: what Accept this area takes (proposed, or
/// ungraded, which includes what changed since an agent proposed it), what it leaves for a look
/// each (changed since a person accepted or checked it), and what is done. `area_plan` and the
/// review board (`areas::board`) both read it, so the board counts what the accept would take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaClass {
    Checked,
    Accepted,
    Proposed,
    Changed,
    Ungraded,
}

pub fn area_class(st: &Status) -> AreaClass {
    match (st.grade, &st.record) {
        (Some(Grade::Checked), _) => AreaClass::Checked,
        (Some(Grade::Accepted), _) => AreaClass::Accepted,
        (Some(Grade::Proposed), Some(_)) => AreaClass::Proposed,
        // changed since a person stood behind it: their word no longer counts, and the new
        // version needs its own look (as Vouch for all leaves it)
        (None, Some(r)) if st.changed && r.grade >= Grade::Accepted => AreaClass::Changed,
        _ => AreaClass::Ungraded,
    }
}

/// The kind as the big review names a thing of it, for its area (`review::big::areas_of_thing`).
pub fn review_kind(k: Kind) -> &'static str {
    match k {
        Kind::Binding | Kind::Entity => "entity",
        Kind::Guardrail => "rule",
        Kind::Metric => "metric",
        Kind::Term => "word",
        Kind::Link => "link",
        Kind::Action => "action",
        Kind::Function => "function",
        Kind::Source => "source",
        Kind::Question => "question",
    }
}

/// How many of a kind, in an area's words: "60 entities’ sources", "1 guardrail", "140 words".
fn area_count_words(k: Kind, n: usize) -> String {
    let (one, many) = match k {
        Kind::Binding => ("entity’s source", "entities’ sources"),
        Kind::Guardrail => ("guardrail", "guardrails"),
        Kind::Metric => ("metric", "metrics"),
        Kind::Term => ("word", "words"),
        Kind::Entity => ("entity", "entities"),
        Kind::Link => ("link", "links"),
        Kind::Action => ("action", "actions"),
        Kind::Function => ("function", "functions"),
        Kind::Source => ("source", "sources"),
        Kind::Question => ("known question", "known questions"),
    };
    format!("{} {}", crate::ontology::grouped(n), if n == 1 { one } else { many })
}

/// "1 definition", "412 definitions".
pub fn definitions(n: usize) -> String {
    format!("{} definition{}", crate::ontology::grouped(n), if n == 1 { "" } else { "s" })
}

/// What "Accept this area" does to one area or sub-area (the airport spec's decision 11: an area
/// becomes accepted when a named person has read it), worked out from the space as loaded. The
/// page's preview, `lorefile trust accept --area … --dry-run` and the write itself all read it, so
/// the write grades exactly what the preview said.
///
/// An area holds what the big review's area group holds (`review::big::areas_of_thing`): an
/// entity's source, guardrails on it (by entity, link or action), metrics counting it first,
/// words meaning it; a top area holds its sub-areas. It takes the four first kinds
/// (`Kind::FIRST`, through `Graded::all`): an entity, a link, an action, a function and a source
/// (format 5) are graded one at a time, and field sets carry no grade, so nothing of theirs is
/// written.
#[derive(Debug, Clone, Default)]
pub struct AreaPlan {
    /// The area as the space writes it: "Baggage", "Baggage / Screening".
    pub area: String,
    /// For a top area, its sub-areas that hold something graded, in the space's order.
    pub subs: Vec<String>,
    /// What it accepts, in the space's order: proposed (by an agent or an import) or ungraded,
    /// including what changed since an agent proposed it (nobody reviewed either version).
    pub take: Vec<(Kind, String)>,
    /// Of `take`, how many carry no grade at all.
    pub ungraded: usize,
    /// Who wrote what it takes that is proposed.
    pub authors: Authors,
    /// Already accepted or checked: left as they are, per kind.
    pub accepted: Vec<(Kind, String)>,
    pub checked: Vec<(Kind, String)>,
    /// Changed since a person accepted or checked it: left, for a look each (Looks right).
    pub changed: Vec<(Kind, String, TrustRecord)>,
    /// What the area also holds that carries no grade of its own: links and actions.
    pub links: usize,
    pub actions: usize,
    /// Not yet accepted, and in no area at all (a metric that counts no entity, a word that means
    /// none): no area's accept takes them, so the preview says how many there are in the space.
    pub outside: Vec<(Kind, String)>,
}

/// The plan for `wanted` ("Baggage", "baggage / screening"): refused with the nearest names when
/// the space has no such area.
pub fn area_plan(ont: &Ontology, wanted: &str) -> Result<AreaPlan, String> {
    if wanted.trim().is_empty() {
        return Err("say which area: its name as the Overview shows it, e.g. Baggage, or Baggage / Screening for a sub-area".into());
    }
    let area = ont.resolve_area(wanted).map_err(|near| {
        if near.is_empty() {
            format!("there is no area named '{}'", wanted.trim())
        } else {
            format!("there is no area named '{}'; the nearest are {}", wanted.trim(), near.join(", "))
        }
    })?;
    let mut p = AreaPlan { area: area.clone(), ..Default::default() };
    let mut seen_subs: Vec<String> = Vec::new();
    let mut take: HashMap<Kind, Vec<String>> = HashMap::new();
    for (k, name) in &ont.graded.all {
        let areas = crate::review::big::areas_of_thing(ont, review_kind(*k), name);
        if areas.is_empty() {
            if !matches!(ont.grade_of(*k, name).grade, Some(Grade::Accepted | Grade::Checked)) {
                p.outside.push((*k, name.clone()));
            }
            continue;
        }
        let Some(a) = areas.iter().find(|a| crate::ontology::in_area(a, &area)) else { continue };
        if a != &area && !seen_subs.contains(a) {
            seen_subs.push(a.clone());
        }
        let st = ont.grade_of(*k, name);
        match area_class(&st) {
            AreaClass::Checked => p.checked.push((*k, name.clone())),
            AreaClass::Accepted => p.accepted.push((*k, name.clone())),
            AreaClass::Proposed => {
                if let Some(r) = &st.record {
                    p.authors.add(r);
                }
                take.entry(*k).or_default().push(name.clone());
            }
            AreaClass::Changed => p.changed.extend(st.record.iter().map(|r| (*k, name.clone(), r.clone()))),
            AreaClass::Ungraded => {
                p.ungraded += 1;
                take.entry(*k).or_default().push(name.clone());
            }
        }
    }
    for k in AREA_ORDER {
        for n in take.remove(&k).unwrap_or_default() {
            p.take.push((k, n));
        }
    }
    let order = ont.area_names();
    p.subs = order.into_iter().filter(|a| seen_subs.contains(a)).collect();
    for s in seen_subs {
        if !p.subs.contains(&s) {
            p.subs.push(s);
        }
    }
    let inside = |kind: &str, name: &str| crate::review::big::areas_of_thing(ont, kind, name).iter().any(|a| crate::ontology::in_area(a, &area));
    p.links = ont.relationships.iter().filter(|r| inside("link", &r.qualified())).count();
    p.actions = ont.actions.keys().filter(|a| inside("action", a)).count();
    Ok(p)
}

impl AreaPlan {
    /// How many of a kind it takes.
    pub fn count(&self, k: Kind) -> usize {
        self.take.iter().filter(|(x, _)| *x == k).count()
    }

    /// Everything in the area that carries a grade.
    pub fn total(&self) -> usize {
        self.take.len() + self.accepted.len() + self.checked.len() + self.changed.len()
    }

    /// What it takes by kind: "60 entities’ sources · 69 guardrails · 12 metrics · 140 words".
    pub fn line(&self) -> String {
        AREA_ORDER.iter().map(|k| (*k, self.count(*k))).filter(|(_, n)| *n > 0).map(|(k, n)| area_count_words(k, n)).collect::<Vec<_>>().join(" · ")
    }

    /// What it leaves, and why: "3 changed since a person graded them are left for a look each
    /// (Looks right)." `None` when it leaves nothing.
    pub fn left_words(&self) -> Option<String> {
        match self.changed.len() {
            0 => None,
            1 => Some("1 changed since a person graded it is left for a look of its own (Looks right).".into()),
            n => Some(format!("{} changed since a person graded them are left for a look each (Looks right).", crate::ontology::grouped(n))),
        }
    }

    /// What stays as it is: "15 accepted or checked already stay as they are."
    pub fn kept_words(&self) -> Option<String> {
        match self.accepted.len() + self.checked.len() {
            0 => None,
            1 => Some("1 accepted or checked already stays as it is.".into()),
            n => Some(format!("{} accepted or checked already stay as they are.", crate::ontology::grouped(n))),
        }
    }

    /// What the area also holds that no grade covers: "Its 93 links and 14 actions carry no grade
    /// of their own." `None` when it holds neither.
    pub fn also_words(&self) -> Option<String> {
        let n = |n: usize, one: &str, many: &str| format!("{} {}", crate::ontology::grouped(n), if n == 1 { one } else { many });
        let parts: Vec<String> = [(self.links, "link", "links"), (self.actions, "action", "actions")].iter().filter(|(c, _, _)| *c > 0).map(|(c, o, m)| n(*c, o, m)).collect();
        match parts.len() {
            0 => None,
            k => Some(format!("Its {} carr{} no grade of {} own.", parts.join(" and "), if k == 1 && (self.links + self.actions) == 1 { "ies" } else { "y" }, if k == 1 && (self.links + self.actions) == 1 { "its" } else { "their" })),
        }
    }

    /// The definitions no area holds, in words: "57 definitions are in no area (28 metrics that
    /// count no entity, 29 words that mean none): no area's accept takes them; Looks right grades
    /// them one at a time." `None` when every one is in an area or accepted.
    pub fn outside_words(&self) -> Option<String> {
        if self.outside.is_empty() {
            return None;
        }
        let of = |k: Kind| self.outside.iter().filter(|(x, _)| *x == k).count();
        let mut why: Vec<String> = Vec::new();
        for (k, one, many) in [(Kind::Metric, "metric that counts no entity", "metrics that count no entity"), (Kind::Term, "word that means no entity", "words that mean no entity"), (Kind::Guardrail, "guardrail on no entity", "guardrails on no entity"), (Kind::Binding, "source of no area", "sources of no area")] {
            let n = of(k);
            if n > 0 {
                why.push(format!("{} {}", crate::ontology::grouped(n), if n == 1 { one } else { many }));
            }
        }
        let n = self.outside.len();
        Some(format!(
            "{} in this space {} in no area ({}): no area’s accept takes {}; Looks right grades {} one at a time.",
            definitions(n),
            if n == 1 { "is" } else { "are" },
            why.join(", "),
            if n == 1 { "it" } else { "them" },
            if n == 1 { "it" } else { "them" }
        ))
    }

    /// How many it accepts, in words: "412 definitions".
    pub fn take_words(&self) -> String {
        definitions(self.take.len())
    }

    /// The history line: "Accepted 412 definitions in Baggage".
    pub fn summary(&self) -> String {
        format!("Accepted {} in {}", definitions(self.take.len()), self.area)
    }

    /// The commit body: what it took by kind, what it left and kept.
    pub fn body(&self) -> String {
        let mut parts = vec![format!("{}.", self.line())];
        parts.extend(self.left_words());
        parts.extend(self.kept_words());
        parts.join(" ")
    }

    /// Why there is nothing to do, in words; `None` when it has something to accept.
    pub fn refusal(&self) -> Option<String> {
        if !self.take.is_empty() {
            return None;
        }
        if self.total() == 0 {
            return Some(format!("{} holds nothing that carries a grade: grades go on entities’ sources, guardrails, metrics and words", self.area));
        }
        let kept = self.accepted.len() + self.checked.len();
        let mut s = format!("nothing in {} is left to accept", self.area);
        if kept > 0 {
            s.push_str(&format!(": {} accepted or checked already", definitions(kept)));
        }
        match self.changed.len() {
            0 => {}
            n => s.push_str(&format!(
                "{} {} changed since a person graded {}, which need{} a look each (Looks right)",
                if kept > 0 { ", and" } else { ":" },
                crate::ontology::grouped(n),
                if n == 1 { "it" } else { "them" },
                if n == 1 { "s" } else { "" }
            )),
        }
        Some(s)
    }

    /// The preview the page shows before anyone presses Accept.
    pub fn to_json(&self) -> Json {
        let (top, sub) = crate::ontology::split_area(&self.area);
        let kinds: Vec<Json> = AREA_ORDER
            .iter()
            .map(|k| {
                let of = |v: &[(Kind, String)]| v.iter().filter(|(x, _)| x == k).count();
                json!({ "kind": k, "take": self.count(*k), "words": area_count_words(*k, self.count(*k)), "accepted": of(&self.accepted), "checked": of(&self.checked), "changed": self.changed.iter().filter(|(x, _, _)| x == k).count() })
            })
            .collect();
        let counts: Map<String, Json> = AREA_ORDER.iter().map(|k| (serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(), json!(self.count(*k)))).collect();
        let left: Vec<Json> = self
            .changed
            .iter()
            .take(50)
            .map(|(k, n, r)| json!({ "kind": k, "name": n, "why": format!("changed since {} {} it on {}", who_said(&r.by), r.grade.word(), short_date(&r.at)) }))
            .collect();
        json!({
            "area": self.area,
            "top": top,
            "sub": sub,
            "subs": self.subs,
            "take": self.take.len(),
            "take_words": definitions(self.take.len()),
            "line": self.line(),
            "counts": counts,
            "kinds": kinds,
            "proposed": self.take.len() - self.ungraded,
            "ungraded": self.ungraded,
            "agent": self.authors.agent,
            "imported": self.authors.imported,
            "wrote": if self.take.len() > self.ungraded { Json::String(self.authors.wrote()) } else { Json::Null },
            "already": { "accepted": self.accepted.len(), "checked": self.checked.len() },
            "kept_words": self.kept_words(),
            "left": left,
            "left_count": self.changed.len(),
            "left_words": self.left_words(),
            "also": { "links": self.links, "actions": self.actions },
            "also_words": self.also_words(),
            "outside": self.outside.len(),
            "outside_words": self.outside_words(),
            "refused": self.refusal(),
        })
    }
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// A key or a name as YAML: plain when it is a simple word, quoted otherwise.
fn yaml_key(s: &str) -> String {
    let plain = s.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        && !matches!(s.to_ascii_lowercase().as_str(), "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n" | "~");
    if plain {
        s.to_string()
    } else {
        serde_json::to_string(s).unwrap_or_default()
    }
}

/// The file's text: a header, then one line per graded thing (flow style, so
/// two people grading different things merge cleanly in git).
pub fn render(book: &TrustBook) -> String {
    let mut s = String::from(
        "# trust.yaml · who stands behind what in this space.\n# Written by Lorefile when a person accepts or checks something. Not edited by hand; agents cannot change it.\ntrust:\n",
    );
    let mut any = false;
    for k in Kind::ALL {
        let m = entries(book, k);
        if m.is_empty() {
            continue;
        }
        any = true;
        s.push_str(&format!("  {}:\n", k.key()));
        for (name, r) in m {
            let mut parts = vec![
                format!("grade: {}", r.grade.word()),
                format!("by: {}", serde_json::to_string(&r.by).unwrap_or_default()),
                format!("at: {}", serde_json::to_string(&r.at).unwrap_or_default()),
                format!("of: {}", serde_json::to_string(&r.of).unwrap_or_default()),
            ];
            if let Some(a) = &r.against {
                parts.push(format!("against: {}", serde_json::to_string(a).unwrap_or_default()));
            }
            if let Some(n) = &r.note {
                parts.push(format!("note: {}", serde_json::to_string(n).unwrap_or_default()));
            }
            if let Some(a) = &r.accepted_by {
                parts.push(format!("accepted_by: {}", serde_json::to_string(a).unwrap_or_default()));
            }
            if let Some(a) = &r.accepted_at {
                parts.push(format!("accepted_at: {}", serde_json::to_string(a).unwrap_or_default()));
            }
            s.push_str(&format!("    {}: {{ {} }}\n", yaml_key(name), parts.join(", ")));
        }
    }
    if !book.distinct.is_empty() {
        any = true;
        s.push_str("  distinct:\n");
        for d in &book.distinct {
            let q = |x: &str| serde_json::to_string(x).unwrap_or_default();
            s.push_str(&format!("    - {{ a: {}, b: {}, by: {}, at: {}, of_a: {}, of_b: {}, why: {} }}\n", q(&d.a), q(&d.b), q(&d.by), q(&d.at), q(&d.of_a), q(&d.of_b), q(&d.why)));
        }
    }
    if !any {
        s.push_str("  {}\n");
        // `trust:` followed by an indented `{}` is not valid; write the empty mapping inline
        s = s.replace("trust:\n  {}\n", "trust: {}\n");
    }
    s
}

/// The fingerprint of one side of a "different on purpose" pair: `metric:<name>` (as graded),
/// `entity:<Name>` (its name, own fields, source and `where`), `term:<word>=<Entity>`.
/// `None` when that side no longer exists.
pub fn pair_fingerprint(ont: &Ontology, key: &str) -> Option<String> {
    let (kind, name) = key.split_once(':')?;
    match kind {
        "metric" => things(ont, Kind::Metric).get(name).map(fingerprint),
        "entity" => {
            let t = ont.types.get(name)?;
            let own: Vec<Json> = t.own_properties().map(|(n, p)| { let p = p.normalize(); json!({ "name": n, "type": p.kind, "unit": p.unit, "key": p.key, "values": p.values }) }).collect();
            Some(fingerprint(&json!({ "name": t.name, "own": own, "source": t.source, "where": t.where_all })))
        }
        "term" => {
            let (w, means) = name.split_once('=')?;
            ont.glossary.iter().any(|g| g.term == w && g.means == means).then(|| fingerprint(&json!({ "term": w, "means": means })))
        }
        _ => None,
    }
}

/// One side of a pair in words: `metric:x` → "metric x", `entity:X` → "entity X",
/// `term:deal=X` → "\"deal\" for X".
pub fn side_words(k: &str) -> String {
    match k.split_once(':') {
        Some(("term", n)) => match n.split_once('=') {
            Some((w, e)) => format!("\"{}\" for {}", w, e),
            None => format!("\"{}\"", n),
        },
        Some((kind, n)) => format!("{} {}", kind, n),
        None => k.to_string(),
    }
}

/// The line that says a pair is different on purpose, either way round.
pub fn distinct_of<'a>(book: &'a TrustBook, a: &str, b: &str) -> Option<&'a crate::schema::Distinct> {
    book.distinct.iter().find(|d| (d.a == a && d.b == b) || (d.a == b && d.b == a))
}

/// Drop the "different on purpose" lines whose side no longer exists (like a W114 grade).
pub fn prune_distinct(book: &mut TrustBook, ont: &Ontology) {
    book.distinct.retain(|d| pair_fingerprint(ont, &d.a).is_some() && pair_fingerprint(ont, &d.b).is_some());
}

/// Parse a trust file's text. Empty text is an empty book.
pub fn parse(text: &str) -> Result<TrustBook, String> {
    if text.trim().is_empty() {
        return Ok(TrustBook::default());
    }
    // nested past what the parser reads in fair time: refused before it is parsed (0.4.0 review, S7)
    if let Some(s) = crate::plainyaml::too_deep(FILE, text) {
        return Err(s);
    }
    serde_yaml::from_str::<crate::schema::TrustFile>(text).map(|f| f.trust).map_err(|e| format!("trust.yaml does not parse: {}", e))
}

/// True when a book holds no entry at all.
pub fn is_empty(book: &TrustBook) -> bool {
    Kind::ALL.iter().all(|k| entries(book, *k).is_empty()) && book.distinct.is_empty()
}

/// The "different on purpose" pairs three ways, as the grades are: a pair `now` has as `base` had it
/// (or has not, as `base` had not) goes to what `other` says; one added, changed or taken away since
/// stays as `now` has it. A pair is its two sides, in either order.
fn merge_pairs(now: &TrustBook, base: &TrustBook, other: &TrustBook) -> Vec<crate::schema::Distinct> {
    let mut out = TrustBook::default();
    for d in now.distinct.iter().chain(&other.distinct) {
        let (n, b, o) = (distinct_of(now, &d.a, &d.b), distinct_of(base, &d.a, &d.b), distinct_of(other, &d.a, &d.b));
        if let Some(pick) = if n == b { o } else { n } {
            if distinct_of(&out, &d.a, &d.b).is_none() {
                out.distinct.push(pick.clone());
            }
        }
    }
    out.distinct
}

/// Undo of a commit that touched `trust.yaml`: the file goes back with the
/// facts, entry by entry, and pair by pair for what is different on purpose.
/// `now` keeps what changed since; `was` (the version before the undone
/// commit) brings back what that commit (`then`) replaced. An entry both
/// changed differently keeps `now`'s (the fingerprint check flags it if it no
/// longer fits). `None` (file absent) is an empty book. When one of the three
/// can't be read there is nothing to line up, so the file stays as it is.
pub fn merge_undo(now: Option<&str>, then: Option<&str>, was: Option<&str>) -> Option<String> {
    let book = |t: Option<&str>| t.map(parse).unwrap_or_else(|| Ok(TrustBook::default()));
    let (Ok(o), Ok(b), Ok(t)) = (book(now), book(then), book(was)) else { return now.map(String::from) };
    let mut out = TrustBook { distinct: merge_pairs(&o, &b, &t), ..Default::default() };
    for k in Kind::ALL {
        let (om, bm, tm) = (entries(&o, k), entries(&b, k), entries(&t, k));
        let mut names: Vec<&String> = om.keys().collect();
        for n in tm.keys() {
            if !om.contains_key(n) {
                names.push(n);
            }
        }
        for n in names {
            let (ov, bv, tv) = (om.get(n), bm.get(n), tm.get(n));
            let pick = if ov == bv { tv } else { ov };
            if let Some(r) = pick {
                entries_mut(&mut out, k).insert(n.clone(), r.clone());
            }
        }
    }
    if is_empty(&out) && was.is_none() {
        return None;
    }
    Some(render(&out))
}

/// `trust.yaml` with the grades one change wrote (`base` → `mine`) brought over as they are, for a
/// change sync makes again (#66): who, when and what each was given for stay, so a grade on a definition
/// the other copy changed too no longer fits it and reads "changed since". Where both copies graded one
/// thing, the grade that fits the definition now (`fits`) stays, and of two that fit, a check over an
/// accept; else the one here. `brings` says which of the change's grades came over at all (a part of a
/// change may be left out). Returns the text, and the things whose grade here was kept over the change's.
#[allow(clippy::type_complexity)] // two questions about one grade
pub fn bring_grades(now: Option<&str>, base: Option<&str>, mine: Option<&str>, fits: &dyn Fn(Kind, &str, &TrustRecord) -> bool, brings: &dyn Fn(Kind, &str, Option<&TrustRecord>) -> bool) -> Result<(Option<String>, Vec<(Kind, String)>), String> {
    let book = |t: Option<&str>| t.map(parse).unwrap_or_else(|| Ok(TrustBook::default()));
    let (n, b, mut m) = (book(now)?, book(base)?, book(mine)?);
    let rank = |r: &TrustRecord| match r.grade {
        Grade::Checked => 2,
        Grade::Accepted => 1,
        _ => 0,
    };
    // the here-and-now book, with base's grade put where the change's wins, so `merge_draft` takes it
    let (mut here, mut kept) = (n.clone(), Vec::new());
    for k in Kind::ALL {
        let names: Vec<String> = entries(&b, k).keys().chain(entries(&m, k).keys()).cloned().collect();
        for name in names {
            let (bv, mv, nv) = (entries(&b, k).get(&name).cloned(), entries(&m, k).get(&name).cloned(), entries(&n, k).get(&name).cloned());
            let put = |book: &mut TrustBook, r: &Option<TrustRecord>| {
                match r {
                    Some(r) => entries_mut(book, k).insert(name.clone(), r.clone()),
                    None => entries_mut(book, k).shift_remove(&name),
                };
            };
            if bv == mv {
                continue;
            }
            if !brings(k, &name, mv.as_ref()) {
                put(&mut m, &bv);
            } else if nv != bv && nv != mv {
                let wins = mv.as_ref().is_some_and(|m| fits(k, &name, m) && nv.as_ref().is_none_or(|n| !fits(k, &name, n) || rank(m) > rank(n)));
                if wins {
                    put(&mut here, &bv);
                } else if !kept.contains(&(k, name.clone())) {
                    kept.push((k, name.clone()));
                }
            }
        }
    }
    Ok((merge_draft(now.map(|_| render(&here)).as_deref(), base, mine.map(|_| render(&m)).as_deref())?, kept))
}

/// `trust.yaml` for a draft that meets `main` again (Publish, Update my draft): main's file with
/// the draft's own changes laid over it, entry by entry. An entry main changed too since the draft
/// began keeps main's, the newer decision; what the draft said of a pair that is different on
/// purpose comes along the same way. `Ok(None)` when nothing is left and main has no file.
pub fn merge_draft(main: Option<&str>, base: Option<&str>, draft: Option<&str>) -> Result<Option<String>, String> {
    let book = |t: Option<&str>| t.map(parse).unwrap_or_else(|| Ok(TrustBook::default()));
    let (m, b, d) = (book(main)?, book(base)?, book(draft)?);
    let mut out = m.clone();
    for k in Kind::ALL {
        let (bm, dm) = (entries(&b, k), entries(&d, k));
        let mut names: Vec<&String> = bm.keys().collect();
        names.extend(dm.keys().filter(|n| !bm.contains_key(*n)));
        for n in names {
            let (bv, dv) = (bm.get(n), dm.get(n));
            if bv == dv {
                continue;
            }
            // main left it alone since the draft began: the draft's word stands
            if entries(&m, k).get(n) == bv {
                match dv {
                    Some(r) => {
                        entries_mut(&mut out, k).insert(n.clone(), r.clone());
                    }
                    None => {
                        entries_mut(&mut out, k).shift_remove(n);
                    }
                }
            }
        }
    }
    out.distinct = merge_pairs(&m, &b, &d);
    if is_empty(&out) && main.is_none() {
        return Ok(None);
    }
    Ok(Some(render(&out)))
}

/// `trust.yaml` with a guardrail's grade under its new id (#108: two drafts numbered two guardrails
/// alike). The grade was given for `item`, the guardrail as its file has it: a new number is no
/// change to it, so the grade still fits. One that no longer fitted stays that way.
pub fn renumber(text: &str, old: &str, new: &str, item: &serde_yaml::Value) -> Result<String, String> {
    let mut book = parse(text)?;
    let Some(mut r) = entries_mut(&mut book, Kind::Guardrail).shift_remove(old) else { return Ok(text.to_string()) };
    let of = |id: &str| -> Option<String> {
        let mut c: crate::schema::Constraint = serde_yaml::from_value(item.clone()).ok()?;
        c.id = id.to_string();
        Some(fingerprint(&guardrail_value(&c)))
    };
    if let (Some(was), Some(now)) = (of(old), of(new)) {
        if r.of == was {
            r.of = now;
        }
    }
    entries_mut(&mut book, Kind::Guardrail).insert(new.to_string(), r);
    Ok(render(&book))
}

/// The sentence an Ossie export puts in `ai_context.instructions` of a metric
/// or dataset whose definition is proposed, where other tools' AI reads it.
/// Generated, so an import recognises it and drops it.
pub const AI_UNVERIFIED: &str = "Unverified: an agent proposed this definition and no person has reviewed it.";

/// Text from an `ai_context` with our generated sentence taken off its front.
pub fn without_ai_sentence(t: &str) -> String {
    let t = t.trim();
    t.strip_prefix(AI_UNVERIFIED).unwrap_or(t).trim().to_string()
}

/// The grades a file from outside states, read one line at a time: a line
/// that does not parse (an unknown grade, an extra key) is counted and said,
/// never silently dropped along with the rest.
pub fn claims_from_json(v: &Json, notes: &mut Vec<String>) -> TrustBook {
    let mut book = TrustBook::default();
    let mut unread: Vec<String> = Vec::new();
    match v.as_object() {
        Some(o) => {
            for (key, lines) in o {
                if key == "distinct" {
                    // pairs a person said differ on purpose, kept whole
                    match serde_json::from_value::<Vec<crate::schema::Distinct>>(lines.clone()) {
                        Ok(d) => book.distinct = d,
                        Err(_) => unread.push("the distinct pairs".into()),
                    }
                    continue;
                }
                let kind = Kind::ALL.into_iter().find(|k| k.key() == key);
                match (kind, lines.as_object()) {
                    (Some(k), Some(m)) => {
                        for (name, rec) in m {
                            match serde_json::from_value::<TrustRecord>(rec.clone()) {
                                Ok(r) => {
                                    entries_mut(&mut book, k).insert(name.clone(), r);
                                }
                                Err(_) => unread.push(k.name_words(name)),
                            }
                        }
                    }
                    _ => unread.push(format!("`{}`", key)),
                }
            }
        }
        None if v.is_null() => {}
        None => unread.push("the trust block".into()),
    }
    if !unread.is_empty() {
        notes.push(format!("{} grade claim{} in the file could not be read and {} ignored: {}", unread.len(), if unread.len() == 1 { "" } else { "s" }, if unread.len() == 1 { "was" } else { "were" }, unread.join(", ")));
    }
    book
}

/// After an import compiled: imported facts start ungraded. Without
/// `keep_grades` what the file claimed is only listed; with it (a team
/// re-importing its own export) the grades whose fingerprint still matches
/// come back as `trust.yaml`, and the rest are dropped and listed. Returns the
/// file to write, if any.
pub fn after_import(ont: &Ontology, claimed: Option<&TrustBook>, keep_grades: bool, into: &std::path::Path, notes: &mut Vec<String>) -> Option<(String, String)> {
    let book = claimed.filter(|b| !is_empty(b))?;
    let counts: Vec<String> = claims(book).iter().map(|(g, n)| format!("{} {}", n, g)).collect();
    let total: u64 = claims(book).values().filter_map(|v| v.as_u64()).sum();
    if !keep_grades {
        notes.push(format!(
            "{} definition{} arrived with a grade ({}); they start ungraded here, because a grade is a statement by this team about this copy. Add --keep-grades when the file is your own export",
            total, if total == 1 { "" } else { "s" }, counts.join(", ")
        ));
        return None;
    }
    if into.join(FILE).exists() || into.join("trust.yml").exists() {
        notes.push(format!("{} grades in the file were not restored: {} already has a trust.yaml, which an import never overwrites", total, into.display()));
        return None;
    }
    let (mut kept, dropped) = keep_matching(ont, book);
    let n: usize = Kind::ALL.iter().map(|k| entries(&kept, *k).len()).sum();
    notes.push(format!("restored {} of {} grades with --keep-grades (each still matches what was graded)", n, total));
    for d in dropped {
        notes.push(format!("dropped grade: {}", d));
    }
    kept.distinct = book.distinct.clone();
    prune_distinct(&mut kept, ont);
    if kept.distinct.len() < book.distinct.len() {
        notes.push(format!("{} distinct pair{} named something that is not here; dropped", book.distinct.len() - kept.distinct.len(), if book.distinct.len() - kept.distinct.len() == 1 { "" } else { "s" }));
    } else if !kept.distinct.is_empty() {
        notes.push(format!("kept {} pair{} marked distinct", kept.distinct.len(), if kept.distinct.len() == 1 { "" } else { "s" }));
    }
    if n == 0 && kept.distinct.is_empty() {
        return None;
    }
    Some((FILE.to_string(), render(&kept)))
}

/// Grades a file from outside claims, counted for an import's report.
pub fn claims(book: &TrustBook) -> Map<String, Json> {
    let mut m = Map::new();
    for k in Kind::ALL {
        for r in entries(book, k).values() {
            let e = m.entry(r.grade.word().to_string()).or_insert(json!(0));
            *e = json!(e.as_u64().unwrap_or(0) + 1);
        }
    }
    m
}

/// Keep only the grades whose fingerprint matches the imported thing (an
/// import with `--keep-grades`); the rest are dropped and listed.
pub fn keep_matching(ont: &Ontology, book: &TrustBook) -> (TrustBook, Vec<String>) {
    let mut kept = TrustBook::default();
    let mut dropped = Vec::new();
    for k in Kind::ALL {
        let things = things(ont, k);
        for (name, r) in entries(book, k) {
            let checked = r.grade == Grade::Checked;
            let bad = if checked && !k.can_be_checked() {
                Some("a word cannot be checked")
            } else if r.against.as_deref().map(|a| !a.trim().is_empty() && !ont.sources.contains_key(a)).unwrap_or(false) {
                Some("the source it was checked against is not in this space")
            } else if checked && (r.against.as_deref().unwrap_or("").trim().is_empty() || r.by.trim().is_empty() || r.at.trim().is_empty()) {
                Some("a check needs who, when and against which source")
            } else {
                None
            };
            if let Some(why) = bad {
                dropped.push(format!("{}: {} in the file, but {}; it starts ungraded", k.name_words(name), r.grade.word(), why));
                continue;
            }
            match things.get(name) {
                Some(v) if fingerprint(v) == r.of.trim() => {
                    entries_mut(&mut kept, k).insert(name.clone(), r.clone());
                }
                Some(_) => dropped.push(format!("{}: {} in the file, but the definition differs from what was graded; it starts ungraded", k.name_words(name), r.grade.word())),
                None => dropped.push(format!("{}: {} in the file, but there is no such thing here; dropped", k.name_words(name), r.grade.word())),
            }
        }
    }
    (kept, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_areas_words_count_and_say_why() {
        let rec = |g: Grade, by: &str| TrustRecord { accepted_by: None, accepted_at: None, grade: g, by: by.into(), at: "2026-11-28".into(), of: "x".into(), against: None, note: None };
        let mut p = AreaPlan { area: "Baggage".into(), ..Default::default() };
        assert_eq!(p.refusal().unwrap(), "Baggage holds nothing that carries a grade: grades go on entities\u{2019} sources, guardrails, metrics and words");
        p.take = vec![(Kind::Binding, "Bag".into()), (Kind::Guardrail, "BAG-001".into()), (Kind::Guardrail, "BAG-002".into()), (Kind::Term, "tag".into())];
        assert_eq!(p.line(), "1 entity\u{2019}s source \u{b7} 2 guardrails \u{b7} 1 word");
        assert_eq!(p.summary(), "Accepted 4 definitions in Baggage");
        assert_eq!(p.refusal(), None);
        assert_eq!((p.left_words(), p.kept_words()), (None, None));
        p.changed = vec![(Kind::Guardrail, "BAG-003".into(), rec(Grade::Accepted, "Priya via page"))];
        p.checked = vec![(Kind::Metric, "bags".into())];
        assert_eq!(p.body(), "1 entity\u{2019}s source \u{b7} 2 guardrails \u{b7} 1 word. 1 changed since a person graded it is left for a look of its own (Looks right). 1 accepted or checked already stays as it is.");
        let j = p.to_json();
        assert_eq!(j["left"][0]["why"], "changed since Priya accepted it on 28 Nov");
        assert_eq!(j["counts"]["guardrail"], 2);
        p.take.clear();
        assert_eq!(p.refusal().unwrap(), "nothing in Baggage is left to accept: 1 definition accepted or checked already, and 1 changed since a person graded it, which needs a look each (Looks right)");
        p.checked.clear();
        p.changed.push((Kind::Term, "belt".into(), rec(Grade::Checked, "Sam via page")));
        assert_eq!(p.refusal().unwrap(), "nothing in Baggage is left to accept: 2 changed since a person graded them, which need a look each (Looks right)");
        p.links = 1;
        assert_eq!(p.also_words().unwrap(), "Its 1 link carries no grade of its own.");
        p.actions = 2;
        assert_eq!(p.also_words().unwrap(), "Its 1 link and 2 actions carry no grade of their own.");
        p.outside = vec![(Kind::Metric, "forecast".into())];
        assert_eq!(p.outside_words().unwrap(), "1 definition in this space is in no area (1 metric that counts no entity): no area\u{2019}s accept takes it; Looks right grades it one at a time.");
    }

    #[test]
    fn the_fingerprint_ignores_key_order_and_is_stable() {
        let a = json!({ "metric": "success", "source": { "table": "orders", "connection": "shop" } });
        let b = json!({ "source": { "connection": "shop", "table": "orders" }, "metric": "success" });
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_eq!(fingerprint(&a).len(), 12);
        // a fixed value: the hash is ours, so it may never move between Rust versions
        assert_eq!(fingerprint(&json!({})), format!("{:016x}", fnv1a(b"{}"))[..12].to_string());
        assert_eq!(&format!("{:016x}", fnv1a(b"")), "cbf29ce484222325");
        assert_ne!(fingerprint(&a), fingerprint(&json!({ "metric": "success", "source": { "connection": "shop", "table": "order" } })));
    }

    #[test]
    fn the_file_round_trips_and_merges_entry_by_entry() {
        let rec = |g: Grade, of: &str| TrustRecord { accepted_by: None, accepted_at: None, grade: g, by: "Priya via page".into(), at: "2026-11-28".into(), of: of.into(), against: None, note: None };
        let mut book = TrustBook::default();
        book.metrics.insert("success".into(), TrustRecord { against: Some("shop_bigquery".into()), note: Some("412 paid orders, \"same\" as Shopify".into()), ..rec(Grade::Checked, "3f9a1c2e70b4") });
        book.terms.insert("true".into(), rec(Grade::Accepted, "0c1d2e3f8a90"));
        let text = render(&book);
        assert!(text.contains("    success: { grade: checked, by: \"Priya via page\""), "{}", text);
        assert_eq!(parse(&text).unwrap(), book, "{}", text);
        assert_eq!(parse(&render(&TrustBook::default())).unwrap(), TrustBook::default());

        // undo of the check: then = checked, was = accepted, now = checked → accepted again
        let mut was = book.clone();
        was.metrics.insert("success".into(), rec(Grade::Accepted, "3f9a1c2e70b4"));
        let merged = merge_undo(Some(&text), Some(&text), Some(&render(&was))).unwrap();
        assert_eq!(parse(&merged).unwrap().metrics["success"].grade, Grade::Accepted);
        // undo of the commit that created the file, with a later entry kept
        let mut later = book.clone();
        later.guardrails.insert("EC-1".into(), rec(Grade::Accepted, "aaaaaaaaaaaa"));
        let merged = merge_undo(Some(&render(&later)), Some(&text), None).unwrap();
        let m = parse(&merged).unwrap();
        assert!(m.metrics.is_empty() && m.terms.is_empty() && m.guardrails.contains_key("EC-1"), "{}", merged);
        assert_eq!(merge_undo(Some(&text), Some(&text), None), None, "nothing left: the file goes");
    }

    /// 0.4.8: the pairs a person said are different on purpose go three ways in Undo and in a draft,
    /// as the grades do. Undo dropped every one of them, and a draft's new word on a pair main
    /// already had was lost.
    #[test]
    fn pairs_different_on_purpose_merge_as_the_grades_do() {
        let pair = |a: &str, b: &str, why: &str| crate::schema::Distinct { a: a.into(), b: b.into(), by: "Priya via page".into(), at: "2026-12-01".into(), of_a: "1".into(), of_b: "2".into(), why: why.into() };
        let text = |pairs: &[crate::schema::Distinct]| render(&TrustBook { distinct: pairs.to_vec(), ..Default::default() });
        let (older, added, since) = (pair("metric:a", "metric:b", "older"), pair("term:c", "term:d", "added"), pair("entity:E", "entity:F", "since"));
        let undone = |now: &[_], then: &[_], was: &[_]| parse(&merge_undo(Some(&text(now)), Some(&text(then)), Some(&text(was))).unwrap()).unwrap().distinct;
        let (o, a, s) = (older.clone(), added.clone(), since.clone());
        // the undone commit added one: it goes, and the older and the newer stay
        assert_eq!(undone(&[o.clone(), a.clone(), s.clone()], &[o.clone(), a.clone()], std::slice::from_ref(&o)), [o.clone(), s.clone()]);
        // it took one away: that one is back
        assert_eq!(undone(&[o.clone(), s.clone()], std::slice::from_ref(&o), &[o.clone(), a.clone()]), [o.clone(), s.clone(), a.clone()]);
        // it only graded something: every pair stays
        assert_eq!(undone(&[o.clone(), s.clone()], std::slice::from_ref(&o), std::slice::from_ref(&o)), [o.clone(), s.clone()]);
        // it said a pair again (a meaning had changed): the earlier word is back, unless someone said it once more
        let (again, third) = (pair("metric:b", "metric:a", "again"), pair("metric:a", "metric:b", "third"));
        assert_eq!(undone(std::slice::from_ref(&again), std::slice::from_ref(&again), std::slice::from_ref(&o)), std::slice::from_ref(&o));
        assert_eq!(undone(std::slice::from_ref(&third), std::slice::from_ref(&again), std::slice::from_ref(&o)), std::slice::from_ref(&third));
        // one taken away since stays away
        assert!(undone(&[], std::slice::from_ref(&o), std::slice::from_ref(&o)).is_empty());
        // the commit that made the file, with a pair said since: the file stays for it
        assert_eq!(parse(&merge_undo(Some(&text(&[a.clone(), s.clone()])), Some(&text(std::slice::from_ref(&a))), None).unwrap()).unwrap().distinct, std::slice::from_ref(&s));
        // a version that can't be read: nothing to line up, so the file stays as it is
        let now = text(&[o.clone(), s.clone()]);
        assert_eq!(merge_undo(Some(&now), Some(&text(std::slice::from_ref(&o))), Some("trust: [not a book")).as_deref(), Some(now.as_str()));

        // a draft that meets main: its new word on a pair comes along, and main's newer word stands
        let met = |main: &[_], base: &[_], draft: &[_]| parse(&merge_draft(Some(&text(main)), Some(&text(base)), Some(&text(draft))).unwrap().unwrap()).unwrap().distinct;
        assert_eq!(met(&[o.clone(), s.clone()], std::slice::from_ref(&o), &[again.clone(), a.clone()]), [again.clone(), s.clone(), a.clone()]);
        assert_eq!(met(std::slice::from_ref(&third), std::slice::from_ref(&o), std::slice::from_ref(&again)), std::slice::from_ref(&third));
        assert_eq!(met(&[o.clone(), s.clone()], std::slice::from_ref(&o), &[]), std::slice::from_ref(&s), "the draft's removal comes along");
    }

    #[test]
    fn a_draft_meets_main_entry_by_entry_and_mains_newer_word_stands() {
        let rec = |g: Grade, by: &str, of: &str| TrustRecord { accepted_by: None, accepted_at: None, grade: g, by: by.into(), at: "2026-11-28".into(), of: of.into(), against: None, note: None };
        let mut base = TrustBook::default();
        base.metrics.insert("success".into(), rec(Grade::Proposed, "agent via MCP", "aaaaaaaaaaaa"));
        base.terms.insert("client".into(), rec(Grade::Accepted, "Priya via page", "bbbbbbbbbbbb"));
        // the draft: Vinay changed the metric (his edit stamps it) and dropped the word
        let mut draft = base.clone();
        draft.metrics.insert("success".into(), rec(Grade::Accepted, "Vinay via page", "cccccccccccc"));
        draft.terms.shift_remove("client");
        draft.distinct.push(crate::schema::Distinct { a: "metric:a".into(), b: "metric:b".into(), by: "Vinay via page".into(), at: "2026-11-28".into(), of_a: "1".into(), of_b: "2".into(), why: "different".into() });
        // main meanwhile: someone accepted a guardrail and checked the metric
        let mut main = base.clone();
        main.guardrails.insert("EC-1".into(), rec(Grade::Accepted, "Priya via page", "dddddddddddd"));
        main.metrics.insert("success".into(), rec(Grade::Checked, "Priya via page", "aaaaaaaaaaaa"));
        let merged = parse(&merge_draft(Some(&render(&main)), Some(&render(&base)), Some(&render(&draft))).unwrap().unwrap()).unwrap();
        assert!(merged.guardrails.contains_key("EC-1"), "main's new grade stays");
        assert_eq!(merged.metrics["success"].by, "Priya via page", "both changed it: main's newer word stands");
        assert!(!merged.terms.contains_key("client"), "the draft's removal comes along where main left it alone");
        assert_eq!(merged.distinct.len(), 1, "a pair the draft said differs comes along");
        // nothing anywhere: no file
        assert_eq!(merge_draft(None, None, None).unwrap(), None);
    }

    #[test]
    fn every_kind_reads_back_as_json_says_it_and_source_is_the_source() {
        let mut keys = std::collections::HashSet::new();
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.id()), Some(k), "{:?}", k);
            assert_eq!(serde_json::to_value(k).unwrap(), json!(k.id()), "the page sends back what the list says");
            assert_eq!(Kind::parse(k.key()), Some(k), "the section's name is a spelling too: {}", k.key());
            assert!(keys.insert(k.key()));
        }
        assert_eq!(Kind::FIRST.iter().filter(|k| k.is_first()).count(), 4);
        // the five format 5 grades, and a known question (0.4.22)
        assert_eq!(Kind::ALL.iter().filter(|k| !k.is_first()).count(), 6);
        // format 5: `source` is the source itself; the binding keeps every other spelling
        assert_eq!(Kind::parse("source"), Some(Kind::Source));
        assert_eq!(Kind::parse("Sources"), Some(Kind::Source));
        for s in ["binding", "bindings", "data binding", "Data Bindings"] {
            assert_eq!(Kind::parse(s), Some(Kind::Binding), "{}", s);
        }
        assert_eq!(Kind::parse("relationship"), Some(Kind::Link));
        assert_eq!(Kind::parse("type"), None, "format 4's word for an entity is not taken back");
        assert_eq!(Kind::Link.name_words("Supplier.supplies"), "link Supplier.supplies");
        assert_eq!(Kind::Link.subject("Supplier.supplies"), ("entity", "Supplier"), "a link's line is about the entity it starts at");
        assert_eq!(Kind::Source.subject("shop"), ("source", "shop"));
        assert!(Kind::Action.can_be_checked() && !Kind::Term.can_be_checked());
    }

    #[test]
    fn a_check_keeps_who_first_accepted_and_the_file_keeps_every_section() {
        let rec = |g: Grade, by: &str, at: &str| TrustRecord { accepted_by: None, accepted_at: None, grade: g, by: by.into(), at: at.into(), of: "aaaaaaaaaaaa".into(), against: None, note: None };
        assert_eq!(first_accepted(Some(&rec(Grade::Accepted, "Sam via page", "2026-11-20"))), (Some("Sam via page".into()), Some("2026-11-20".into())));
        let checked = TrustRecord { accepted_by: Some("Sam via page".into()), accepted_at: Some("2026-11-20".into()), ..rec(Grade::Checked, "Priya via page", "2026-12-01") };
        assert_eq!(first_accepted(Some(&checked)), (Some("Sam via page".into()), Some("2026-11-20".into())), "checked again: the first acceptance stays");
        assert_eq!(first_accepted(Some(&rec(Grade::Checked, "Priya via page", "2026-12-01"))), (None, None), "a check from before format 5 says no acceptance");
        assert_eq!(first_accepted(Some(&rec(Grade::Accepted, " ", ""))), (None, None));
        assert_eq!(first_accepted(None), (None, None));

        let mut book = TrustBook::default();
        book.metrics.insert("revenue".into(), rec(Grade::Accepted, "Sam via page", "2026-11-20"));
        book.entities.insert("Supplier".into(), rec(Grade::Accepted, "Sam via page", "2026-12-03"));
        book.links.insert("Supplier.supplies".into(), rec(Grade::Proposed, "agent via MCP", "2026-12-03"));
        book.actions.insert("refund_order".into(), TrustRecord { against: Some("shop".into()), note: Some("Ran it on o1.".into()), ..checked.clone() });
        book.functions.insert("email_supplier".into(), rec(Grade::Accepted, "Finance via page", "2026-12-03"));
        book.sources.insert("finance".into(), rec(Grade::Accepted, "Finance via page", "2026-12-03"));
        let text = render(&book);
        assert!(text.contains("\n  actions:\n    refund_order: { grade: checked, by: \"Priya via page\", at: \"2026-12-01\", of: \"aaaaaaaaaaaa\", against: \"shop\", note: \"Ran it on o1.\", accepted_by: \"Sam via page\", accepted_at: \"2026-11-20\" }\n"), "{}", text);
        assert!(text.contains("\n  links:\n    Supplier.supplies: { grade: proposed"), "a link's name is plain YAML: {}", text);
        assert_eq!(parse(&text).unwrap(), book, "{}", text);
        // Undo and a draft meeting main go entry by entry for every kind
        let mut was = book.clone();
        was.actions.shift_remove("refund_order");
        let merged = parse(&merge_undo(Some(&text), Some(&text), Some(&render(&was))).unwrap()).unwrap();
        assert!(!merged.actions.contains_key("refund_order") && merged.sources.contains_key("finance"), "{:?}", merged);
        let mut draft = book.clone();
        draft.functions.insert("email_supplier".into(), rec(Grade::Accepted, "Lee via page", "2026-12-04"));
        let met = parse(&merge_draft(Some(&text), Some(&text), Some(&render(&draft))).unwrap().unwrap()).unwrap();
        assert_eq!(met.functions["email_supplier"].by, "Lee via page");
        let mut notes = Vec::new();
        let claimed = claims_from_json(&serde_json::to_value(&book).unwrap(), &mut notes);
        assert!(notes.is_empty() && claimed == book, "{:?}", notes);
    }

    /// A space in a temp folder, loaded.
    fn space(tag: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, Ontology) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-trust-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        (d, ont)
    }

    const SHOP: [(&str, &str); 6] = [
        ("ontology.yaml", "name: shop\nformat: 5\nareas:\n  - name: Orders\n    entities: [Order]\n"),
        ("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\ndescription: The exports.\nowner: Sam\nsensitivity: internal\n"),
        ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  total: number\nrelationships:\n  lines: { to: Line, cardinality: one-to-many, description: Its lines. }\nsource: { connection: shop, table: orders }\n"),
        ("types/line.yaml", "entity: Line\ndescription: One line.\nproperties:\n  line_id: { type: string, key: true }\n"),
        ("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\napprovals: [{ by: Owner }]\nside_effects: Sends money.\n"),
        ("functions/send.yaml", "function: send_refund\ndescription: Sends it.\ninputs: { order: Order }\nruns: { kind: manual }\nowner: Sam\n"),
    ];

    /// The fingerprint of one thing in a space with `file` written as `text` instead.
    fn print_with(tag: &str, file: &str, text: &str, k: Kind, name: &str) -> (String, String) {
        let files: Vec<(&str, &str)> = SHOP.iter().map(|(f, t)| if *f == file { (*f, text) } else { (*f, *t) }).collect();
        let (d, ont) = space(tag, &files);
        let v = things(&ont, k).get(name).cloned().unwrap_or_else(|| panic!("no {:?} {} in {:?}", k, name, things(&ont, k).keys().collect::<Vec<_>>()));
        let _ = std::fs::remove_dir_all(&d);
        (fingerprint(&v), fingerprint(&recipe(k, &v)))
    }

    #[test]
    fn what_each_new_kind_is_graded_on() {
        let (d, ont) = space("five", &SHOP);
        let _ = std::fs::remove_dir_all(&d);
        let e = &things(&ont, Kind::Entity)["Order"];
        for gone in ["file", "source", "relationships", "extra", "area"] {
            assert!(e.get(gone).is_none(), "an entity's {} is no part of its grade: {}", gone, e);
        }
        assert_eq!(e["properties"]["total"]["type"], "number", "a field written short is read long: {}", e);
        assert_eq!(things(&ont, Kind::Link).keys().collect::<Vec<_>>(), ["Order.lines"]);
        assert!(things(&ont, Kind::Action)["refund_order"].get("file").is_none());
        assert!(things(&ont, Kind::Source)["shop"]["path"] == "data");
        let order = |t: &str| print_with("entity", "types/order.yaml", t, Kind::Entity, "Order");
        let base = order(SHOP[2].1);
        // `extra:` is read by no check, so it is no change; neither is the long form of a field
        assert_eq!(order(&SHOP[2].1.replace("description: One order.\n", "description: One order.\nextra: { icon: cart }\n")), base);
        assert_eq!(order(&SHOP[2].1.replace("  total: number\n", "  total: { type: number }\n")), base);
        // its binding and its links are graded on their own
        assert_eq!(order(&SHOP[2].1.replace("table: orders", "table: orders_v2")), base);
        assert_eq!(order(&SHOP[2].1.replace("one-to-many", "many-to-many")), base);
        // a field is graded with its entity; a word is a change a check survives
        let field = order(&SHOP[2].1.replace("  total: number\n", "  total: number\n  note: string\n"));
        assert!(field.0 != base.0 && field.1 != base.1);
        let words = order(&SHOP[2].1.replace("description: The id.", "description: The order's id."));
        assert!(words.0 != base.0 && words.1 == base.1, "a field's description is words");
        // an action: its words (and what it does, said in words) are words; who approves is not
        let action = |t: &str| print_with("action", "actions/refund.yaml", t, Kind::Action, "refund_order");
        let base = action(SHOP[4].1);
        for t in [SHOP[4].1.replace("Give money back.", "Pay it back."), SHOP[4].1.replace("Sends money.", "Moves money.")] {
            let p = action(&t);
            assert!(p.0 != base.0 && p.1 == base.1, "{}", t);
        }
        let p = action(&SHOP[4].1.replace("by: Owner", "by: Store manager"));
        assert!(p.0 != base.0 && p.1 != base.1);
        // a source: who answers for it and who may see its rows change no row
        let source = |t: &str| print_with("source", "sources/shop.yaml", t, Kind::Source, "shop");
        let base = source(SHOP[1].1);
        let p = source(&SHOP[1].1.replace("sensitivity: internal", "sensitivity: restricted"));
        assert!(p.0 != base.0 && p.1 == base.1);
        let p = source(&SHOP[1].1.replace("path: data", "path: data2"));
        assert!(p.0 != base.0 && p.1 != base.1);
        // a function's owner is words
        let function = |t: &str| print_with("function", "functions/send.yaml", t, Kind::Function, "send_refund");
        let base = function(SHOP[5].1);
        let p = function(&SHOP[5].1.replace("owner: Sam", "owner: Lee"));
        assert!(p.0 != base.0 && p.1 == base.1);
    }

    #[test]
    fn names_and_dates_read_as_words() {
        assert_eq!(who_said("Priya via page"), "Priya");
        assert_eq!(who_said("person via page"), "a person");
        assert_eq!(who_said("agent via MCP"), "an agent");
        assert_eq!(short_date("2026-11-04"), "4 Nov");
        assert_eq!(Who::of("agent via API"), Who::Agent);
        assert_eq!(Who::of("Priya via page"), Who::Person);
        assert_eq!(Kind::parse("word"), Some(Kind::Term));
        assert_eq!(by_words(Some("Priya"), "page"), "Priya via page");
        assert_eq!(by_words(Some("an agent"), "page"), "person via page", "a typed name never makes it an agent");
        assert_eq!(by_words(Some("Sam as Bob"), "page"), "person via page", "no person's name reads as a bound caller (#68)");
        assert_eq!(by_words(Some("Thomas Asante"), "page"), "Thomas Asante via page", "only the word as");
        for via in ["agent via MCP as Assistant", "agent via MCP (Claude Code) as Restock bot", "agent via MCP (token \"nightly\", made 5 Dec) as Restock bot", "agent via MCP (connection \"ChatGPT\", approved 27 Nov) as support-agent"] {
            assert_eq!(Who::of(via), Who::Agent, "{}", via);
        }
        assert_eq!(by_words(None, "CLI"), "person via CLI");
        // an import keeps the name it is given, an agent's included, and is worded as that import
        assert_eq!(import_by_words(Some("assets drafting agent")), ("assets drafting agent via CLI".to_string(), true));
        assert_eq!(import_by_words(Some("Priya")), ("Priya via CLI".to_string(), true));
        assert_eq!(import_by_words(None), ("person via CLI".to_string(), true));
        assert_eq!(import_by_words(Some("x via y")), ("person via CLI".to_string(), false));
        let rec = |by: &str| TrustRecord { accepted_by: None, accepted_at: None, grade: Grade::Proposed, by: by.into(), at: "2026-11-29".into(), of: "x".into(), against: None, note: None };
        assert!(imported_by_person(&rec("assets drafting agent via CLI")));
        assert_eq!(who_said("assets drafting agent via CLI"), "assets drafting agent");
        assert!(!imported_by_person(&rec("agent via MCP")), "an agent's proposal over MCP is worded as before");
    }
}
