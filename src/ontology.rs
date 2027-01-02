//! The compiled ontology: everything from the YAML folder, indexed and ready for
//! microsecond lookups. Also home to the graph queries, search, describe and the
//! compact Markdown summary that agents load into their context.

use crate::iri::{self, Iris, Key};
use crate::loader::Raw;
use crate::schema::*;
use crate::trust::{self, Kind as TKind};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

/// A relationship after normalisation (inline and standalone look the same).
#[derive(Debug, Clone, Serialize)]
pub struct Relationship {
    pub name: String,
    pub from: String,
    pub to: String,
    pub cardinality: String,
    pub description: String,
    pub properties: IndexMap<String, Property>,
    pub source: Option<EdgeSource>,
    /// The `iri:` written on the link, if any (`Ontology::iris` has the resolved one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iri: Option<String>,
    /// The field that holds the other end's key (format 4); a check decides "linked" by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// `resolved: elsewhere` (format 4): no field here names the other end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    /// Who decided the link, when and where (format 4).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    /// Hidden from agents and exports unless they ask (format 5).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Replaced, with a successor (format 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retired: Option<crate::schema::Retired>,
    /// Plain values no check reads (format 5).
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub extra: IndexMap<String, serde_yaml::Value>,
    /// When a person should look at it again (preview `review-by@1`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_by: Option<String>,
    pub file: String,
}

impl Relationship {
    /// `Supplier.supplies`
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.from, self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Type,
    Relationship,
    Constraint,
    Action,
    Source,
    Term,
    Metric,
    Function,
    /// An area or a sub-area (`Baggage / Arrival and reclaim`): a search hit only (screen-gaps batch 5).
    Area,
    /// A field set (format 3): a search hit only.
    #[serde(rename = "field_set")]
    FieldSet,
    /// A person or a team named as an owner, a reviewer or an approver: a search hit only.
    Owner,
    /// A known question (preview `known-questions@1`): a search hit only; `list` takes it by its word.
    Question,
}

/// What a word's `means:` names (0.4.21): a definition `kind_of` finds, or one field of an entity (`Entity.field`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordTarget {
    Thing(Kind),
    /// The entity and the field, as the space writes them.
    Field(String, String),
}

impl Kind {
    /// What `search`'s `kind` names, in the words agents write: a kind `list` names (`entity`,
    /// `guardrail`, `word`, `area`, …), or `field_set` or `owner`.
    pub fn parse_search(s: &str) -> Option<Kind> {
        let w = s.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        match w.as_str() {
            "field_set" | "field_sets" | "fieldset" | "fieldsets" | "set" | "sets" => return Some(Kind::FieldSet),
            "owner" | "owners" | "person" | "people" | "team" | "teams" | "reviewer" | "approver" => return Some(Kind::Owner),
            "question" | "questions" | "known_question" | "known_questions" => return Some(Kind::Question),
            _ => {}
        }
        Listed::parse(&w).map(Kind::of_listed)
    }

    pub fn of_listed(l: Listed) -> Kind {
        match l {
            Listed::Entity => Kind::Type,
            Listed::Link => Kind::Relationship,
            Listed::Guardrail => Kind::Constraint,
            Listed::Action => Kind::Action,
            Listed::Metric => Kind::Metric,
            Listed::Function => Kind::Function,
            Listed::Source => Kind::Source,
            Listed::Word => Kind::Term,
            Listed::Area => Kind::Area,
        }
    }

    /// The kind as `search` takes it: entity, link, guardrail, …, area, field_set, owner.
    pub fn word(self) -> &'static str {
        match self {
            Kind::FieldSet => "field_set",
            Kind::Owner => "owner",
            Kind::Question => "question",
            k => Listed::of(k).map(|l| l.word()).unwrap_or(""),
        }
    }

    /// Every kind `search` can narrow to, in words.
    pub const SEARCH_WORDS: &'static str = "entity, link, guardrail, action, metric, function, source, word, area, field_set or owner";
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub kind: Kind,
    pub name: String,
    pub snippet: String,
    pub score: u32,
    pub file: String,
    /// The call that goes deeper, for what `describe` does not open by its name: an area's
    /// `summary(area=…)`, an owner's `list(…, owner=…)` (screen-gaps batch 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// What reads one source (`Ontology::source_uses`): `feeds` are the entities first, then
/// "link From.name", "metric …" and "function …"; `samples` are entities that only take their
/// sample rows from it.
#[derive(Debug, Clone, Default)]
pub struct SourceUses {
    pub feeds: Vec<String>,
    pub samples: Vec<String>,
    /// How many of `feeds` are entities, links, metrics and functions.
    pub counts: [usize; 4],
}

impl SourceUses {
    /// "feeds 55 entities and 1 link · sample rows for 99 entities", or "not used by anything yet".
    pub fn words(&self) -> String {
        let fed: Vec<String> = self.counts.iter().zip(["entity", "link", "metric", "function"]).filter(|(n, _)| **n > 0).map(|(n, w)| plural(*n, w)).collect();
        let mut parts = Vec::new();
        if !fed.is_empty() {
            let last = fed.len() - 1;
            parts.push(format!("feeds {}", if last == 0 { fed[0].clone() } else { format!("{} and {}", fed[..last].join(", "), fed[last]) }));
        }
        if !self.samples.is_empty() {
            parts.push(format!("sample rows for {}", plural(self.samples.len(), "entity")));
        }
        if parts.is_empty() {
            "not used by anything yet".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeInfo {
    pub name: String,
    pub description: String,
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct EdgeInfo {
    pub relationship: String,
    pub from: String,
    pub to: String,
    pub cardinality: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Subgraph {
    pub root: String,
    pub nodes: Vec<NodeInfo>,
    pub edges: Vec<EdgeInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    pub types: usize,
    pub relationships: usize,
    pub constraints: usize,
    pub actions: usize,
    pub sources: usize,
    pub glossary_terms: usize,
    pub metrics: usize,
    pub functions: usize,
    pub files: usize,
}

#[derive(Debug, Default)]
pub struct Ontology {
    pub root: PathBuf,
    /// The folder as the caller named it (`Raw::named`).
    pub named: PathBuf,
    pub manifest: Manifest,
    pub types: IndexMap<String, TypeDef>,
    pub relationships: Vec<Relationship>,
    pub constraints: IndexMap<String, Constraint>,
    pub actions: IndexMap<String, ActionDef>,
    pub sources: IndexMap<String, SourceDef>,
    pub glossary: Vec<GlossaryTerm>,
    pub metrics: IndexMap<String, MetricDef>,
    pub functions: IndexMap<String, FunctionDef>,
    /// Known questions by name (preview `known-questions@1`, 0.4.22): the questions a business asks,
    /// each with its recipe. Empty in a space that doesn't turn the preview on.
    pub questions: IndexMap<String, crate::questions::QuestionDef>,
    /// Field sets by name (format 3): groups of fields entities include.
    pub field_sets: IndexMap<String, FieldSet>,
    /// Files that hold both metrics and functions (format 3).
    pub logic_files: Vec<String>,
    pub files: Vec<String>,
    /// Problems the loader hit (bad YAML etc). Surfaced by the validator.
    pub load_problems: Vec<String>,
    /// Duplicates the loader saw; the validator turns these into errors.
    pub duplicates: Vec<(Kind, String, String)>,
    /// Every IRI, resolved: declared with `iri:` or derived from the namespace.
    pub iris: Iris,
    /// `trust.yaml` as written; `None` when the space has none.
    pub trust: Option<TrustBook>,
    /// `people.yaml` as written; `None` when the space has none.
    pub people: Option<crate::schema::PeopleFile>,
    /// Every grade, resolved against the fingerprints (see `trust::resolve`).
    pub graded: trust::Graded,
    /// What `resolve_kinds` found wrong with `extends` and `where` (E020–E024), for the validator.
    pub kind_problems: Vec<KindProblem>,
    /// What `resolve_sets` and `resolve_kinds` found wrong with field sets (E026, E027).
    pub set_problems: Vec<KindProblem>,
    /// A `sensitivity:` that is none of the four words, on a field an entity has from its parent or a field set and
    /// writes again (W129): (entity, field, the word). On a field of its own it is an error (E042).
    pub odd_marks: Vec<(String, String, String)>,
    /// The space's file format is newer than this binary reads (E019).
    pub newer_format: Option<u32>,
    /// The bases it uses whose own format is newer than this binary reads (E019, naming the base).
    pub newer_bases: Vec<(String, u32)>,
    /// A `format:` that is no whole number, in this space (`None`) or a base it uses (its label):
    /// refused like a newer format (E019).
    pub odd_formats: Vec<(Option<String>, String)>,
    /// What format 4 added, as the space's own files spell it (`format4::uses_4`): asked beside
    /// the compiled space, which has lost some spellings (a key list of one, an input's long form,
    /// a format-4 key written empty).
    pub spelled_4: Vec<&'static str>,
    /// Keys a conversion writes beside `divide_by` that Lorefile doesn't read (W165): (file,
    /// entity, words).
    pub unread: Vec<(String, String, String)>,
    /// `format:` as ontology.yaml says (absent is 1).
    pub format: u32,
    /// The space says an older format than this binary writes: read through the migrate steps in
    /// memory, W157, every save refused until `lorefile migrate` (`older_refusal`).
    pub older_format: Option<u32>,
    /// What the migrate steps changed reading an older space in memory, file by file.
    pub migrated: Vec<crate::migrate::Change>,
    /// Load problems with a code of their own: `(code, file, sentence)` (E039).
    pub coded: Vec<(&'static str, String, String)>,
    /// The previews the space turns on (read from `preview:`), every place a preview key is
    /// written, and E036/E037 from the loader (format freeze spec, 3a).
    pub previews_on: Vec<crate::preview::Named>,
    pub preview_uses: Vec<crate::preview::Use>,
    pub preview_diags: Vec<crate::validate::Diag>,
    /// Files that did not load, each with the names it looks like it defines (read from its
    /// text), so `validate` can say which later errors follow from it.
    pub failed_files: Vec<(String, Vec<String>)>,
    /// What `uses:` loaded (format 4): "pack shopify", "space client-base".
    pub used: Vec<String>,
    /// For each base loaded, the base this space's `uses:` lists that brought it (`Raw::through`).
    pub through: IndexMap<String, String>,
    /// The used definitions this space writes again, and so overrides (W147).
    pub overrides: Vec<crate::compose::Override>,
    /// The params the used bases declare, and this space's own (`params:`).
    pub declared_params: IndexMap<String, Yaml>,
    /// The changes laid over the folder to compile this (a proposal's files): `validate` compiles
    /// the space a second time without `private/` on top of them (E041).
    pub applied: crate::loader::Overrides,
    /// For a space kept in a store (#72): the folder its rows are read from (`Store::rows`; the
    /// anchor, where nothing is, when the store names none). `None` for a folder: its root.
    pub rows: Option<PathBuf>,
    /// For a space kept in a store (#72): its manifest's name and text, as loaded (`Raw::own_manifest`).
    pub own_manifest: Option<(String, String)>,
    /// Set by `private::public_view`: per entity, and per link by its qualified name, the keys its
    /// rows carry that hold a private field's values (the field and its column), which the SQL door leaves out.
    pub hidden_columns: HashMap<String, Vec<String>>,
    /// Set by `private::public_view`: per entity whose rows are written in its file and lost a private value there, those
    /// rows as written. Its kinds pick theirs from these, each entity's hidden columns are taken out of what it answers
    /// (`DataLayer::instances`, `query`'s views), and nothing writes them out.
    pub written: HashMap<String, Vec<IndexMap<String, Yaml>>>,
    /// Set by `private::public_view`: per entity, the fields masked in its rows in the whole space (`data::masked_in`),
    /// so that a mark a private kind makes holds for who may not see that kind.
    pub marked_too: HashMap<String, Vec<String>>,
    /// Set by `private::public_view`: how a caller who may not see private definitions reads text,
    /// every private name in it `(private)`, as the last guard writes the answer. Search, `list`'s
    /// words and a summary's task match a shown definition's text as that caller reads it (`seen`),
    /// so a private name its description mentions finds nothing there, as a made-up name does.
    pub masked: Option<crate::private::Scrub>,
    /// Lookups `from_raw` builds once, so no question walks every link, area or entity.
    idx: Index,
    /// Everyone who owns, reviews or approves something (`people::answering`), worked out the
    /// first time a search names one: what owner hits come from (screen-gaps batch 5).
    answering: std::sync::OnceLock<Vec<crate::people::One>>,
    /// People as `people::derive` names them from the space alone (no history), worked out the first time the
    /// sidebar's step 8, a plain name for who made a save, or History asks (0.4.21 review: every summary did it).
    people_seen: std::sync::OnceLock<crate::people::Derived>,
    /// Per entity, the fields its kinds mark personal or restricted (`marked_by_kinds`), worked out once.
    kind_marks: std::sync::OnceLock<HashMap<String, Vec<String>>>,
    /// `people.yaml` by name and every owner spelling by its fold (`people::Lookups`, 0.4.24), worked out the first
    /// time People looks a name up: no name is found by reading the whole people list again.
    people_lookups: std::sync::OnceLock<crate::people::Lookups>,
}

/// What `from_raw` indexes (readiness spec, work package 2). Positions are into
/// `relationships`; every list keeps the order of the files, so answers read as before.
#[derive(Debug, Default)]
struct Index {
    /// The links that start at each entity.
    from: HashMap<String, Vec<usize>>,
    /// The links that end at each entity.
    to: HashMap<String, Vec<usize>>,
    /// Links by name, ASCII lower-cased (as `relationship` compares them).
    named: HashMap<String, Vec<usize>>,
    /// The first area in ontology.yaml whose `types:` lists each entity.
    listed: HashMap<String, String>,
    /// The entities that are directly a kind of each entity.
    kinds: HashMap<String, Vec<String>>,
    /// Lower-cased entity name → the first entity of that name (`type_`'s fallback).
    lower: HashMap<String, String>,
    /// Lower-cased glossary word → what the first such word means.
    words: HashMap<String, String>,
    /// Entities bound to a (connection, table), and to a (connection, tool).
    by_table: HashMap<(String, String), Vec<String>>,
    by_tool: HashMap<(String, String), Vec<String>>,
    /// Guardrails by what they apply to, ASCII lower-cased: positions into `constraints`. A rule
    /// written on an entity in another case, or by one of its words, is filed under the entity.
    rules_on: HashMap<String, Vec<usize>>,
}

/// One problem with a kind: the code, the file, the entity it is about, and the sentence.
#[derive(Debug, Clone)]
pub struct KindProblem {
    pub code: &'static str,
    pub file: String,
    pub entity: String,
    pub message: String,
}

/// How deep `extends` may go.
pub const MAX_KIND_DEPTH: usize = 6;

/// Is this one of `format_4_uses`'s words for the rule language (a rule function, a shorthand, a
/// `sql:` template)? An older copy loads a space whose only format-4 words are these, and answers
/// `unknown` for those rules, where an unknown key stops it loading the file (W118 says which).
pub fn is_rule_language(word: &str) -> bool {
    word.starts_with("the rule function") || word.starts_with("the shorthand") || word.starts_with("a `{{…}}` template")
}

/// "a Bag", "an Order": the article an entity's name takes, by its first letter.
pub fn a_an(name: &str) -> String {
    let vowel = name.chars().next().map(|c| "AEIOUaeiou".contains(c)).unwrap_or(false);
    format!("{} {}", if vowel { "an" } else { "a" }, name)
}

/// `PurchaseOrder` → `purchase_order`. Used for CEL variable names.
/// The base a file of a space built on others comes from: `uses/<label>/…`, the label written with
/// `-` for its space (`compose::apply_at`). A label `used` lists is matched first (the longest), so
/// a folder name with `-` or `/` in it reads back as written; any other `uses/` file reads its
/// first part (a base's own base). `None` for a file of the space itself.
pub fn layer_of(used: &[String], file: &str) -> Option<String> {
    let rest = file.strip_prefix("uses/")?;
    if let Some(l) = used.iter().filter(|l| rest.starts_with(&format!("{}/", l.replace(' ', "-")))).max_by_key(|l| l.len()) {
        return Some(l.clone());
    }
    let first = rest.split('/').next().unwrap_or(rest);
    Some(match first.split_once('-') {
        Some((kind, name)) if kind == "pack" || kind == "space" => format!("{} {}", kind, name),
        _ => first.to_string(),
    })
}

pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let prev_lower = i > 0 && (chars[i - 1].is_lowercase() || chars[i - 1].is_ascii_digit());
            let next_lower = i + 1 < chars.len() && chars[i + 1].is_lowercase();
            if i > 0 && (prev_lower || next_lower) && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else if *c == '-' || *c == ' ' {
            out.push('_');
        } else {
            out.push(*c);
        }
    }
    out
}

/// One line saying where a metric comes from: `shop_bigquery.orders · where status = 'paid' · count distinct order_id`.
fn metric_source_brief(s: &MetricSource) -> String {
    let mut parts = vec![if s.tool.is_empty() { format!("{}.{}", s.connection, s.table) } else { format!("{} tool {}{}", s.connection, s.tool, if s.params.is_empty() { String::new() } else { format!(" {}", serde_json::to_string(&s.params).unwrap_or_default()) }) }];
    if !s.filter.is_empty() {
        parts.push(format!("where {}", s.filter));
    }
    if !s.measure.is_empty() {
        parts.push(s.measure.clone());
    }
    parts.join(" · ")
}

/// One line saying how a function runs: `call tool mmm_run_budget_optimizer on the ads MCP server with {...}`.
pub fn function_runs_brief(f: &FunctionDef) -> String {
    match &f.runs {
        None => "nowhere declared yet".to_string(),
        Some(r) => match r.kind.as_str() {
            "mcp" if !r.steps.is_empty() => format!(
                "{} calls, in order: {}",
                r.steps.len(),
                r.steps.iter().map(|st| format!("`{}` on `{}`{}", st.tool, if st.server.is_empty() { r.server.as_str() } else { st.server.as_str() }, if st.args.is_empty() { String::new() } else { format!(" with {}", serde_json::to_string(&st.args).unwrap_or_default()) })).collect::<Vec<_>>().join(", then ")
            ),
            "mcp" => format!("call tool `{}` on the `{}` MCP server{}", r.tool, r.server, if r.args.is_empty() { String::new() } else { format!(" with {}", serde_json::to_string(&r.args).unwrap_or_default()) }),
            "http" => format!("{} {}", if r.method.is_empty() { "POST" } else { r.method.as_str() }, r.url),
            "manual" => "a person does it; record the request".to_string(),
            other => format!("runs as `{}`", other),
        },
    }
}

fn metric_from(m: &MetricDef) -> String {
    if let Some(s) = &m.source {
        return metric_source_brief(s);
    }
    if !m.variants.is_empty() {
        return m.variants.iter().map(|v| format!("when {} → {}", v.when, metric_source_brief(&v.source))).collect::<Vec<_>>().join("; ");
    }
    if m.sql.is_some() { "sql (see describe)".to_string() } else { "nowhere yet".to_string() }
}

/// A kind's redeclared field against its parent's: the merged field when it only narrows (its
/// own description, `required: true`, fewer enum values, a unit where the parent had none),
/// else what it may not do. A redeclaration that leaves `type:` out reads as `string` (the
/// format's default), so `string` over another type is taken as "not said" and the parent's
/// type stays; `required` can only be added, never taken away.
/// Who may see its values is never given up: the stricter of the two marks stays (`keep_marks`).
fn narrowing(base: &Property, mine: &Property) -> Result<Property, &'static str> {
    if mine.kind != base.kind && mine.kind != "string" {
        return Err("change its type");
    }
    if let (Some(a), Some(b)) = (&base.unit, &mine.unit) {
        if a.trim() != b.trim() {
            return Err("change its unit");
        }
    }
    if !mine.values.is_empty() && !base.values.is_empty() && mine.values.iter().any(|v| !base.values.contains(v)) {
        return Err("widen its values");
    }
    if mine.key && !base.key {
        return Err("make it the key");
    }
    let mut out = base.clone();
    if !mine.description.trim().is_empty() {
        out.description = mine.description.clone();
    }
    out.required = base.required || mine.required;
    if !mine.values.is_empty() {
        out.values = mine.values.clone();
    }
    if base.unit.is_none() && mine.unit.is_some() {
        out.unit = mine.unit.clone();
    }
    keep_marks(&mut out, mine);
    Ok(out)
}

/// A field written in two places is as closed as the stricter of them says: `private: true` in one is enough, and so
/// is `sensitivity: personal` or `restricted` (of those two, the word of the second). A word that is none of the four
/// is not taken: no space that compiled may stop to (`odd_mark`, W129, says it instead).
fn keep_marks(out: &mut Property, mine: &Property) {
    let word = |p: &Property| {
        let w = p.sensitivity.as_deref().map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
        crate::migrate::SENSITIVITY.iter().position(|x| *x == w)
    };
    let (mine_at, out_at) = (word(mine), word(out));
    if mine_at > out_at || (mine.masked() && out.masked()) {
        out.sensitivity = mine_at.map(|i| crate::migrate::SENSITIVITY[i].to_string());
    }
    out.private |= mine.private;
}

/// A field's `sensitivity` that is none of the four words exactly as they are written.
fn odd_mark(p: &Property) -> Option<String> {
    p.sensitivity.as_deref().filter(|s| !s.trim().is_empty() && !crate::migrate::SENSITIVITY.contains(s)).map(str::to_string)
}

fn field_kind_words(p: &Property) -> String {
    let unit = p.unit.as_deref().unwrap_or("").trim();
    match p.kind.as_str() {
        "string" => "text".into(),
        "integer" => "a whole number".into(),
        "number" if unit.len() == 3 && unit.chars().all(|c| c.is_ascii_uppercase()) => format!("money ({})", unit),
        "number" => "a number".into(),
        "boolean" => "yes / no".into(),
        "enum" => "one of a list".into(),
        other => other.to_string(),
    }
}

fn field_words(p: &Property) -> String {
    format!("is {}", field_kind_words(p))
}

/// The kind (in `preview::KINDS`' words) and name a `describe` answer is about: (`entity`, `Order`),
/// (`link`, `Order.refunds`), (`guardrail`, `OR-001`).
fn described(j: &Json) -> Option<(String, String)> {
    let kind: String = match j["kind"].as_str() {
        Some("type") => "entity".into(),
        Some("relationship") => "link".into(),
        Some("constraint") | Some("guardrail") => "guardrail".into(),
        Some("field_set") => "field set".into(),
        Some("term") | Some("word") => "word".into(),
        Some(k) => k.to_string(),
        None => return None,
    };
    // a guardrail is named by its id (its `name` is a title)
    let id_first = kind == "guardrail";
    let name = if id_first { j["id"].as_str() } else { None };
    let name = name.or_else(|| j["qualified"].as_str()).or_else(|| j["name"].as_str()).or_else(|| j["id"].as_str()).or_else(|| j["connection"].as_str()).or_else(|| j["term"].as_str()).unwrap_or("").to_string();
    Some((kind, name))
}

/// A JSON value as words: text as it is, anything else as written.
pub(crate) fn yaml_words_json(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Null => "null".into(),
        other => other.to_string(),
    }
}

pub(crate) fn yaml_words(v: &Yaml) -> String {
    match v {
        Yaml::String(s) => s.clone(),
        other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
    }
}

/// Why a `where` value can't be one of the field's values, or `None` when it fits.
fn value_misfit(p: &Property, v: &Yaml) -> Option<&'static str> {
    let fits = match p.kind.as_str() {
        "integer" => v.as_i64().is_some() || v.as_str().map(|s| s.trim().parse::<i64>().is_ok()).unwrap_or(false),
        "number" => v.as_f64().is_some() || v.as_str().map(|s| s.trim().parse::<f64>().is_ok()).unwrap_or(false),
        "boolean" => v.as_bool().is_some() || v.as_str().map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "false")).unwrap_or(false),
        "enum" if !p.values.is_empty() => p.values.iter().any(|x| x == v || yaml_words(x) == yaml_words(v)),
        _ => true,
    };
    if fits {
        None
    } else if p.kind == "enum" {
        Some("isn't among its values")
    } else {
        Some("isn't one")
    }
}

/// Where `needle` (written in lower case) first sits in `hay`, at or after byte `from`, matched
/// without case: a byte range of `hay` itself. Lowercasing changes some letters' length (ẞ, the
/// Kelvin and Ohm signs shrink, İ grows), so an index found in `hay.to_lowercase()` is not one in
/// `hay`, and slicing `hay` with it can cut a letter in two.
pub(crate) fn find_ci(hay: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let want: Vec<char> = needle.chars().collect();
    if want.is_empty() {
        return None;
    }
    for (start, _) in hay.char_indices().filter(|(i, _)| *i >= from) {
        let mut k = 0;
        for (j, c) in hay[start..].char_indices() {
            let mut same = true;
            for l in c.to_lowercase() {
                if k < want.len() && want[k] == l {
                    k += 1;
                } else {
                    same = false;
                    break;
                }
            }
            if !same {
                break;
            }
            if k == want.len() {
                return Some((start, start + j + c.len_utf8()));
            }
        }
    }
    None
}

/// A character that shows as nothing, or as a mark nobody reads: every control, every format character (Unicode's Cf,
/// the interlinear annotation marks U+FFF9 to U+FFFB among them), and the fillers and selectors that show as nothing.
/// What a house rule may not hold (the 0.4.34 security review, B1), and what a save's answer never quotes from another
/// definition (0.4.35 review, B1): text pushed to an AI that never asked to read it.
pub(crate) fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x034F | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x115F..=0x1160
            | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

pub(crate) fn truncate(s: &str, n: usize) -> String {
    let s = s.trim().replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        let cut: String = s.chars().take(n.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

impl Ontology {
    /// Where the space's row files are read from (`data/`, and the paths its sources name): its
    /// folder, or, for a space kept in a store (#72), the folder the store names for them.
    pub fn rows_root(&self) -> &std::path::Path {
        self.rows.as_deref().unwrap_or(&self.root)
    }

    pub fn from_raw(raw: Raw) -> Ontology {
        let mut ont = Ontology {
            root: raw.root,
            named: raw.named,
            manifest: raw.manifest.unwrap_or_else(|| Manifest {
                name: "ontology".into(),
                ..Default::default()
            }),
            files: raw.files,
            load_problems: raw.problems,
            glossary: raw.glossary,
            trust: raw.trust,
            people: raw.people,
            newer_format: raw.newer_format,
            newer_bases: raw.newer_bases,
            odd_formats: raw.odd_formats,
            spelled_4: raw.spelled_4,
            unread: raw.unread,
            format: raw.format.unwrap_or(1),
            older_format: raw.older_format,
            migrated: raw.migrated,
            coded: raw.coded,
            previews_on: raw.previews_on,
            preview_uses: raw.preview_uses,
            preview_diags: raw.preview_diags,
            failed_files: raw.failed,
            logic_files: raw.logic_files,
            used: raw.used,
            through: raw.through,
            overrides: raw.overrides,
            declared_params: raw.declared_params,
            applied: raw.applied,
            rows: raw.rows,
            own_manifest: raw.own_manifest,
            ..Default::default()
        };
        for fs in raw.field_sets {
            if let Some(prev) = ont.field_sets.get(&fs.name) {
                ont.set_problems.push(KindProblem { code: "E026", file: fs.file.clone(), entity: String::new(), message: format!("field set `{}` is written twice ({} and {})", fs.name, prev.file, fs.file) });
                continue;
            }
            ont.field_sets.insert(fs.name.clone(), fs);
        }
        // each entity's area as ontology.yaml lists it: the first area that names it
        for d in &ont.manifest.domains {
            for t in &d.types {
                ont.idx.listed.entry(t.clone()).or_insert_with(|| d.name.clone());
            }
        }
        // (from, name) of every link so far: a second one of the same is a duplicate
        let mut link_names: HashSet<(String, String)> = HashSet::new();

        // a `|` inside a composite key part is written `\|` once the space is format 5 on disk (format 5
        // spec D3, E4): a format 4 space read in memory keeps reading its keys as before
        let escaped = raw.current;
        for mut t in raw.types {
            t.escaped_keys = escaped;
            if let Some(prev) = ont.types.get(&t.name) {
                ont.duplicates.push((Kind::Type, t.name.clone(), format!("{} and {}", prev.file, t.file)));
                continue;
            }
            // inline relationships become first-class relationships
            for (rname, r) in &t.relationships {
                link_names.insert((t.name.clone(), rname.clone()));
                ont.relationships.push(Relationship {
                    name: rname.clone(),
                    from: t.name.clone(),
                    to: r.to.clone(),
                    cardinality: r.cardinality.clone(),
                    description: r.description.clone(),
                    properties: r.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect(),
                    source: r.source.clone(),
                    iri: r.iri.clone(),
                    via: r.via.clone(),
                    resolved: r.resolved.clone(),
                    decided: r.decided.clone(),
                    private: r.private,
                    retired: r.retired.clone(),
                    extra: r.extra.clone(),
                    review_by: r.review_by.clone(),
                    file: t.file.clone(),
                });
            }
            ont.types.insert(t.name.clone(), t);
        }
        for r in raw.relationships {
            let rel = Relationship {
                name: r.name,
                from: r.from,
                to: r.to,
                cardinality: r.cardinality,
                description: r.description,
                properties: r.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect(),
                source: r.source,
                iri: r.iri,
                via: r.via,
                resolved: r.resolved,
                decided: r.decided,
                private: r.private,
                retired: r.retired,
                extra: r.extra,
                review_by: r.review_by,
                file: r.file,
            };
            if !link_names.insert((rel.from.clone(), rel.name.clone())) {
                ont.duplicates.push((Kind::Relationship, rel.qualified(), String::new()));
                continue;
            }
            ont.relationships.push(rel);
        }
        for (i, r) in ont.relationships.iter().enumerate() {
            ont.idx.from.entry(r.from.clone()).or_default().push(i);
            ont.idx.to.entry(r.to.clone()).or_default().push(i);
            ont.idx.named.entry(r.name.to_ascii_lowercase()).or_default().push(i);
        }
        for c in raw.constraints {
            if let Some(prev) = ont.constraints.get(&c.id) {
                ont.duplicates.push((Kind::Constraint, c.id.clone(), format!("{} and {}", prev.file, c.file)));
                continue;
            }
            ont.constraints.insert(c.id.clone(), c);
        }
        for a in raw.actions {
            if let Some(prev) = ont.actions.get(&a.name) {
                ont.duplicates.push((Kind::Action, a.name.clone(), format!("{} and {}", prev.file, a.file)));
                continue;
            }
            ont.actions.insert(a.name.clone(), a);
        }
        for s in raw.sources {
            if ont.sources.contains_key(&s.connection) {
                ont.duplicates.push((Kind::Source, s.connection.clone(), String::new()));
                continue;
            }
            ont.sources.insert(s.connection.clone(), s);
        }
        for m in raw.metrics {
            if let Some(prev) = ont.metrics.get(&m.name) {
                ont.duplicates.push((Kind::Metric, m.name.clone(), format!("{} and {}", prev.file, m.file)));
                continue;
            }
            ont.metrics.insert(m.name.clone(), m);
        }
        for f in raw.functions {
            if let Some(prev) = ont.functions.get(&f.name) {
                ont.duplicates.push((Kind::Function, f.name.clone(), format!("{} and {}", prev.file, f.file)));
                continue;
            }
            ont.functions.insert(f.name.clone(), f);
        }
        // known questions: a name written twice, or the name of another definition, is E002 as a
        // metric's is (`describe` opens a question by its name)
        for q in raw.questions {
            // any other definition `describe` opens by name, in any case (0.4.22 review)
            let same = |k: &String| k.eq_ignore_ascii_case(&q.name);
            let clash = ont.metrics.keys().any(same) || ont.functions.keys().any(same) || ont.types.keys().any(same) || ont.actions.keys().any(same) || ont.sources.keys().any(same) || ont.constraints.keys().any(same) || ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(&q.name));
            if let Some(prev) = ont.questions.get(&q.name) {
                ont.duplicates.push((Kind::Question, q.name.clone(), format!("{} and {}", prev.file, q.file)));
                continue;
            }
            if clash {
                ont.duplicates.push((Kind::Question, q.name.clone(), format!("in {}: another definition has this name; a known question needs a name of its own", q.file)));
                continue;
            }
            ont.questions.insert(q.name.clone(), q);
        }
        // the `questions:` section of trust.yaml is part of the preview too (E037 while it is off)
        if !ont.previews_on.iter().any(|n| n.name == crate::questions::PREVIEW) && ont.trust.as_ref().is_some_and(|t| !t.questions.is_empty()) {
            ont.preview_diags.push(crate::validate::Diag { level: crate::validate::Level::Error, code: "E037", message: format!("The `questions:` section of trust.yaml is part of preview `{}`. Turn it on with `lorefile preview on {}`, or take the section out.", crate::questions::PREVIEW, crate::questions::PREVIEW), file: crate::trust::FILE.to_string(), subject: None, pair: None });
        }
        let mut set_problems = ont.resolve_sets();
        ont.set_problems.append(&mut set_problems);
        ont.kind_problems = ont.resolve_kinds();
        let mut idx = std::mem::take(&mut ont.idx);
        for t in ont.types.values() {
            if let Some(p) = &t.parent {
                idx.kinds.entry(p.clone()).or_default().push(t.name.clone());
            }
            idx.lower.entry(t.name.to_lowercase()).or_insert_with(|| t.name.clone());
            if let Some(s) = &t.source {
                if !s.table.is_empty() {
                    idx.by_table.entry((s.connection.clone(), s.table.clone())).or_default().push(t.name.clone());
                }
                if !s.tool.is_empty() {
                    idx.by_tool.entry((s.connection.clone(), s.tool.clone())).or_default().push(t.name.clone());
                }
            }
        }
        for g in &ont.glossary {
            idx.words.entry(g.term.to_lowercase()).or_insert_with(|| g.means.clone());
        }
        ont.idx = idx;
        let mut rules_on: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, c) in ont.constraints.values().enumerate() {
            let on = ont.type_(&c.applies_to).map(|t| t.name.to_ascii_lowercase()).unwrap_or_else(|| c.applies_to.to_ascii_lowercase());
            rules_on.entry(on).or_default().push(i);
        }
        ont.idx.rules_on = rules_on;
        ont.iris = ont.resolve_iris();
        ont.graded = trust::resolve(&ont);
        ont
    }

    /// A copy of the compiled space with `edit` applied to its parts, its lookups built again and
    /// its IRIs worked out again; the grades are copied as they were (the caller may narrow them).
    /// What `private::public_view` builds the space a caller who may not see private definitions
    /// reads from (format 5 spec, B5).
    pub fn copy_with(&self, edit: impl FnOnce(&mut Ontology)) -> Ontology {
        let mut o = Ontology {
            root: self.root.clone(),
            named: self.named.clone(),
            manifest: self.manifest.clone(),
            types: self.types.clone(),
            relationships: self.relationships.clone(),
            constraints: self.constraints.clone(),
            actions: self.actions.clone(),
            sources: self.sources.clone(),
            glossary: self.glossary.clone(),
            metrics: self.metrics.clone(),
            functions: self.functions.clone(),
            questions: self.questions.clone(),
            field_sets: self.field_sets.clone(),
            logic_files: self.logic_files.clone(),
            files: self.files.clone(),
            load_problems: self.load_problems.clone(),
            duplicates: self.duplicates.clone(),
            iris: Iris::default(),
            trust: self.trust.clone(),
            people: self.people.clone(),
            graded: self.graded.clone(),
            kind_problems: self.kind_problems.clone(),
            set_problems: self.set_problems.clone(),
            odd_marks: self.odd_marks.clone(),
            newer_format: self.newer_format,
            newer_bases: self.newer_bases.clone(),
            odd_formats: self.odd_formats.clone(),
            spelled_4: self.spelled_4.clone(),
            unread: self.unread.clone(),
            format: self.format,
            older_format: self.older_format,
            migrated: self.migrated.clone(),
            coded: self.coded.clone(),
            previews_on: self.previews_on.clone(),
            preview_uses: self.preview_uses.clone(),
            preview_diags: self.preview_diags.clone(),
            failed_files: self.failed_files.clone(),
            used: self.used.clone(),
            through: self.through.clone(),
            overrides: self.overrides.clone(),
            declared_params: self.declared_params.clone(),
            applied: self.applied.clone(),
            rows: self.rows.clone(),
            own_manifest: self.own_manifest.clone(),
            hidden_columns: self.hidden_columns.clone(),
            written: self.written.clone(),
            marked_too: self.marked_too.clone(),
            masked: self.masked.clone(),
            idx: Index::default(),
            answering: std::sync::OnceLock::new(),
            people_seen: std::sync::OnceLock::new(),
            people_lookups: std::sync::OnceLock::new(),
            kind_marks: std::sync::OnceLock::new(),
        };
        edit(&mut o);
        o.reindex();
        o.iris = o.resolve_iris();
        o
    }

    /// Every lookup `from_raw` builds, built again from the parts as they are now.
    fn reindex(&mut self) {
        self.kind_marks = std::sync::OnceLock::new();
        let mut idx = Index::default();
        for d in &self.manifest.domains {
            for t in &d.types {
                idx.listed.entry(t.clone()).or_insert_with(|| d.name.clone());
            }
        }
        for (i, r) in self.relationships.iter().enumerate() {
            idx.from.entry(r.from.clone()).or_default().push(i);
            idx.to.entry(r.to.clone()).or_default().push(i);
            idx.named.entry(r.name.to_ascii_lowercase()).or_default().push(i);
        }
        for t in self.types.values() {
            if let Some(p) = &t.parent {
                idx.kinds.entry(p.clone()).or_default().push(t.name.clone());
            }
            idx.lower.entry(t.name.to_lowercase()).or_insert_with(|| t.name.clone());
            if let Some(s) = &t.source {
                if !s.table.is_empty() {
                    idx.by_table.entry((s.connection.clone(), s.table.clone())).or_default().push(t.name.clone());
                }
                if !s.tool.is_empty() {
                    idx.by_tool.entry((s.connection.clone(), s.tool.clone())).or_default().push(t.name.clone());
                }
            }
        }
        for g in &self.glossary {
            idx.words.entry(g.term.to_lowercase()).or_insert_with(|| g.means.clone());
        }
        self.idx = idx;
        let mut rules_on: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, c) in self.constraints.values().enumerate() {
            let on = self.type_(&c.applies_to).map(|t| t.name.to_ascii_lowercase()).unwrap_or_else(|| c.applies_to.to_ascii_lowercase());
            rules_on.entry(on).or_default().push(i);
        }
        self.idx.rules_on = rules_on;
    }

    // ---------- field sets (`includes`, format 3) ----------

    /// Copies each included field set's fields into the entity, after its own, each marked with
    /// the set it came from (as a kind's fields are marked with their parent). A field may come
    /// from one place only: two sets giving one name, or a set and the entity's own field that
    /// changes more than the words, is E027. An unknown set or a set used twice under one prefix
    /// is E026. A set's field is never the key: the key is the entity's own.
    fn resolve_sets(&mut self) -> Vec<KindProblem> {
        let mut out: Vec<KindProblem> = Vec::new();
        for fs in self.field_sets.values() {
            for (f, spec) in &fs.properties {
                if spec.normalize().key {
                    out.push(KindProblem { code: "E026", file: fs.file.clone(), entity: String::new(), message: format!("field set {}: `{}` is marked as the key; a set's fields are shared, so the key stays the entity's own", fs.name, f) });
                }
            }
            if fs.properties.is_empty() {
                out.push(KindProblem { code: "E026", file: fs.file.clone(), entity: String::new(), message: format!("field set {} has no fields", fs.name) });
            }
        }
        let names: Vec<String> = self.types.keys().cloned().collect();
        for n in names {
            if self.types[&n].includes.is_empty() {
                continue;
            }
            let mut t = self.types[&n].clone();
            let own = t.properties.clone();
            let mut added: IndexMap<String, PropertySpec> = IndexMap::new();
            let mut from: IndexMap<String, String> = IndexMap::new();
            let mut used: Vec<(String, Option<String>)> = Vec::new();
            for inc in &t.includes {
                let want = inc.set().trim();
                let Some(fs) = self.field_sets.get(want).or_else(|| self.field_sets.values().find(|x| x.name.eq_ignore_ascii_case(want))) else {
                    let near = nearest(want, self.field_sets.keys().map(|k| k.as_str()), 4);
                    out.push(KindProblem { code: "E026", file: t.file.clone(), entity: t.name.clone(), message: format!("{} includes the field set `{}`, which doesn't exist{}", t.name, want, if near.is_empty() { " (fields/<name>.yaml with `field_set: <name>` makes one)".to_string() } else { format!("; nearest: {}", near.join(", ")) }) });
                    continue;
                };
                if let Some(p) = inc.prefix() {
                    if p.trim().is_empty() || !p.trim().chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                        out.push(KindProblem { code: "E026", file: t.file.clone(), entity: t.name.clone(), message: format!("{} includes {} with the prefix `{}`; a prefix is lower-case letters, digits and _", t.name, fs.name, p) });
                        continue;
                    }
                }
                let key = (fs.name.clone(), inc.prefix().map(|p| p.trim().to_string()));
                if used.contains(&key) {
                    out.push(KindProblem { code: "E026", file: t.file.clone(), entity: t.name.clone(), message: format!("{} includes {} twice{}: give each a different prefix", t.name, fs.name, inc.prefix().map(|p| format!(" with the prefix {}", p)).unwrap_or_default()) });
                    continue;
                }
                used.push(key);
                for (f, spec) in &fs.properties {
                    let name = inc.field_name(f);
                    let mut sp = spec.normalize();
                    sp.key = false;
                    if let Some(other) = from.get(&name) {
                        if let Some(PropertySpec::Full(first)) = added.get_mut(&name) {
                            keep_marks(first, &sp);
                        }
                        out.push(KindProblem { code: "E027", file: t.file.clone(), entity: t.name.clone(), message: format!("{}.{} comes from the field sets {} and {}; a field comes from one place", t.name, name, other, fs.name) });
                        continue;
                    }
                    match own.get(&name).map(|x| x.normalize()) {
                        // its own field of the same name may only add words or narrow, as a kind may
                        Some(mine) => match narrowing(&sp, &mine) {
                            Ok(merged) => {
                                self.odd_marks.extend(odd_mark(&mine).map(|w| (n.clone(), name.clone(), w)));
                                t.properties.insert(name.clone(), PropertySpec::Full(merged));
                            }
                            Err(why) => {
                                out.push(KindProblem { code: "E027", file: t.file.clone(), entity: t.name.clone(), message: format!("{}.{} {} in the field set {}; {} can't {}", t.name, name, field_words(&sp), fs.name, t.name, why) });
                                let mut kept = mine.clone();
                                keep_marks(&mut kept, &sp);
                                t.properties.insert(name.clone(), PropertySpec::Full(kept));
                            }
                        },
                        None => {
                            added.insert(name.clone(), PropertySpec::Full(sp));
                            from.insert(name, fs.name.clone());
                        }
                    }
                }
            }
            for (f, spec) in added {
                t.properties.insert(f, spec);
            }
            t.from_set = from;
            self.types.insert(n, t);
        }
        out
    }

    // ---------- kinds (`extends`) ----------

    /// Works out every `extends`: the parent's real name, loops and depth, then, parents before
    /// kinds, the fields each kind gets (the parent's first, narrowed where the kind says so,
    /// then its own), its key, its domain and its `where` chain. What is wrong is returned in
    /// words; a kind whose `extends` is wrong is compiled as a plain entity.
    fn resolve_kinds(&mut self) -> Vec<KindProblem> {
        let mut out: Vec<KindProblem> = Vec::new();
        let names: Vec<String> = self.types.keys().cloned().collect();
        let mut push = |code: &'static str, t: &TypeDef, message: String| out.push(KindProblem { code, file: t.file.clone(), entity: t.name.clone(), message });
        // 1. each `extends` names one existing entity
        let mut parent: IndexMap<String, String> = IndexMap::new();
        for n in &names {
            let t = &self.types[n];
            if let Some(w) = &t.where_ {
                if t.extends.is_none() && !w.is_empty() {
                    push("E024", t, format!("{} has `where` but extends nothing: where needs extends", t.name));
                }
            }
            let Some(e) = &t.extends else { continue };
            let all = e.all();
            if all.len() != 1 {
                push("E020", t, format!("an entity extends one other entity; `extends: [{}]` names {}", all.join(", "), if all.is_empty() { "none".to_string() } else { all.len().to_string() }));
                continue;
            }
            let want = all[0].trim();
            let found = self.types.get(want).map(|x| x.name.clone()).or_else(|| self.types.values().find(|x| x.name.eq_ignore_ascii_case(want)).map(|x| x.name.clone()));
            match found {
                Some(p) if p == t.name => push("E020", t, format!("{} extends itself", t.name)),
                Some(p) => {
                    parent.insert(t.name.clone(), p);
                }
                None => match self.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(want)) {
                    Some(g) => push("E020", t, format!("`{}` is a word for {}; extend {}", want, g.means, g.means)),
                    None => push("E020", t, format!("{} extends {}, which doesn't exist", t.name, want)),
                },
            }
        }
        // 2. no loops, at most six levels
        let mut broken: Vec<String> = Vec::new();
        for n in &names {
            let mut chain = vec![n.clone()];
            let mut cur = n.clone();
            while let Some(p) = parent.get(&cur) {
                if chain.contains(p) {
                    if chain[0] == *p || !broken.contains(p) {
                        let start = chain.iter().position(|x| x == p).unwrap_or(0);
                        let mut circle: Vec<String> = chain[start..].to_vec();
                        circle.push(p.clone());
                        if !broken.iter().any(|b| circle.contains(b)) {
                            push("E020", &self.types[n], format!("{} goes round in a circle", circle.join(" → ")));
                        }
                        broken.extend(circle);
                    }
                    break;
                }
                chain.push(p.clone());
                cur = p.clone();
            }
            if chain.len() > MAX_KIND_DEPTH + 1 && !broken.contains(n) {
                push("E020", &self.types[n], format!("{} levels of kinds ({}): at most {}", chain.len() - 1, chain.join(" → "), MAX_KIND_DEPTH));
                broken.push(n.clone());
            }
        }
        for b in &broken {
            parent.shift_remove(b);
        }
        // 3. parents before kinds
        let mut order: Vec<String> = Vec::new();
        let mut placed: HashSet<String> = HashSet::new();
        fn visit(n: &str, parent: &IndexMap<String, String>, order: &mut Vec<String>, placed: &mut HashSet<String>) {
            if placed.contains(n) {
                return;
            }
            if let Some(p) = parent.get(n) {
                visit(p, parent, order, placed);
            }
            placed.insert(n.to_string());
            order.push(n.to_string());
        }
        for n in &names {
            visit(n, &parent, &mut order, &mut placed);
        }
        let ancestor_links = |ont: &Ontology, p: &str| -> Vec<String> {
            let mut chain = vec![p.to_string()];
            let mut cur = p.to_string();
            while let Some(x) = parent.get(&cur) {
                chain.push(x.clone());
                cur = x.clone();
            }
            ont.links_from_any(&chain).iter().map(|r| r.name.clone()).collect()
        };
        for n in order {
            let Some(p) = parent.get(&n).cloned() else { continue };
            let pt = self.types[&p].clone();
            let mut t = self.types[&n].clone();
            t.parent = Some(p.clone());
            // fields: the parent's, in its order, narrowed where the kind redeclares them; then its own
            let own = t.properties.clone();
            let parent_key = pt.key_property();
            let mut props: IndexMap<String, PropertySpec> = IndexMap::new();
            let mut inherited: IndexMap<String, String> = IndexMap::new();
            for (f, spec) in &pt.properties {
                let from = pt.inherited.get(f).cloned().unwrap_or_else(|| p.clone());
                let base = spec.normalize();
                // (where the two can't go together, the parent's field stays, with the marks of both)
                let both = |mine: &Property| {
                    let mut kept = base.clone();
                    keep_marks(&mut kept, mine);
                    PropertySpec::Full(kept)
                };
                if let Some(set) = t.from_set.get(f).cloned() {
                    // a field from a field set and from the parent: the parent's stays
                    self.set_problems.push(KindProblem { code: "E027", file: t.file.clone(), entity: t.name.clone(), message: format!("{}.{} comes from the field set {} and from {}; a field comes from one place", t.name, f, set, p) });
                    t.from_set.shift_remove(f);
                    props.insert(f.clone(), own.get(f).map_or_else(|| spec.clone(), |x| both(&x.normalize())));
                    inherited.insert(f.clone(), from);
                    continue;
                }
                match own.get(f).map(|x| x.normalize()) {
                    None => {
                        props.insert(f.clone(), spec.clone());
                        inherited.insert(f.clone(), from);
                    }
                    Some(mine) => match narrowing(&base, &mine) {
                        Ok(merged) => {
                            self.odd_marks.extend(odd_mark(&mine).map(|w| (n.clone(), f.clone(), w)));
                            props.insert(f.clone(), PropertySpec::Full(merged));
                        }
                        Err(why) => {
                            out.push(KindProblem { code: "E021", file: t.file.clone(), entity: t.name.clone(), message: format!("{}.{} {} in {}; a kind can't {}", t.name, f, field_words(&base), p, why) });
                            props.insert(f.clone(), both(&mine));
                            inherited.insert(f.clone(), from);
                        }
                    },
                }
            }
            for (f, spec) in &own {
                if props.contains_key(f) {
                    continue;
                }
                let mut sp = spec.normalize();
                if sp.key {
                    if let Some(k) = &parent_key {
                        out.push(KindProblem { code: "E022", file: t.file.clone(), entity: t.name.clone(), message: format!("{} is identified by {}; {} can't be identified by {}", p, k, t.name, f) });
                        sp.key = false;
                        props.insert(f.clone(), PropertySpec::Full(sp));
                        continue;
                    }
                }
                props.insert(f.clone(), spec.clone());
            }
            t.properties = props;
            t.inherited = inherited;
            // links: a kind may add links, never reuse an ancestor's link name
            let taken = ancestor_links(self, &p);
            for r in self.links_from_any(std::slice::from_ref(&t.name)) {
                if taken.contains(&r.name) {
                    out.push(KindProblem { code: "E023", file: r.file.clone(), entity: t.name.clone(), message: format!("{}.{} already comes from {}", t.name, r.name, p) });
                }
            }
            // the domain: its parent's, unless it says or is listed
            if t.domain.is_none() && !self.idx.listed.contains_key(&t.name) {
                t.domain = self.domain_of(&p);
                t.domain_follows = t.domain.is_some();
            }
            // where: the parent's fields, values that fit, and never beside an own source
            if let Some(w) = t.where_.clone().filter(|w| !w.is_empty()) {
                if t.source.is_some() {
                    out.push(KindProblem { code: "E024", file: t.file.clone(), entity: t.name.clone(), message: format!("{} has both where and a source: a kind picks its parent's rows or has its own, not both", t.name) });
                }
                let mut all = if pt.is_where_kind() { pt.where_all.clone() } else { IndexMap::new() };
                for (f, v) in &w {
                    match pt.properties.get(f).map(|x| x.normalize()) {
                        None => out.push(KindProblem { code: "E024", file: t.file.clone(), entity: t.name.clone(), message: format!("where names `{}`, which {} has no field called", f, p) }),
                        Some(fp) => {
                            for val in v.all() {
                                if let Some(why) = value_misfit(&fp, &val) {
                                    out.push(KindProblem { code: "E024", file: t.file.clone(), entity: t.name.clone(), message: format!("{} is {} in {}; {} {}", f, field_kind_words(&fp), p, yaml_words(&val), why) });
                                }
                            }
                        }
                    }
                    all.entry(f.clone()).or_default().extend(v.all());
                }
                t.where_all = all;
                t.rows_of = Some(if pt.is_where_kind() { pt.rows_of.clone().unwrap_or(p.clone()) } else { p.clone() });
            }
            if !t.instances.is_empty() && (t.is_where_kind() || t.source.is_some()) {
                out.push(KindProblem { code: "E024", file: t.file.clone(), entity: t.name.clone(), message: format!("{} is a kind with its own instances and a {}: inline rows are only for a kind with neither", t.name, if t.source.is_some() { "source" } else { "where" }) });
            }
            self.types.insert(n, t);
        }
        out
    }

    /// The parents of an entity, nearest first.
    pub fn ancestors(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = self.types.get(name).and_then(|t| t.parent.clone());
        while let Some(p) = cur {
            if out.contains(&p) || out.len() > MAX_KIND_DEPTH {
                break;
            }
            cur = self.types.get(&p).and_then(|t| t.parent.clone());
            out.push(p);
        }
        out
    }

    /// The entities that are directly a kind of this one.
    pub fn kinds_of(&self, name: &str) -> Vec<String> {
        self.idx.kinds.get(name).cloned().unwrap_or_default()
    }

    /// The links positions name, in file order, each once.
    fn links_at_positions(&self, mut pos: Vec<usize>) -> Vec<&Relationship> {
        pos.sort_unstable();
        pos.dedup();
        pos.into_iter().map(|i| &self.relationships[i]).collect()
    }

    /// The links that start at any of these entities, in file order.
    pub fn links_from_any(&self, names: &[String]) -> Vec<&Relationship> {
        self.links_at_positions(names.iter().flat_map(|n| self.idx.from.get(n).into_iter().flatten().copied()).collect())
    }

    /// The links that start or end at any of these entities, in file order, each once.
    pub fn links_touching(&self, names: &[String]) -> Vec<&Relationship> {
        self.links_at_positions(names.iter().flat_map(|n| self.idx.from.get(n).into_iter().flatten().chain(self.idx.to.get(n).into_iter().flatten()).copied()).collect())
    }

    /// The links that start or end at this one entity (not its parents), in file order.
    pub fn links_at(&self, name: &str) -> Vec<&Relationship> {
        self.links_at_positions(self.idx.from.get(name).into_iter().flatten().chain(self.idx.to.get(name).into_iter().flatten()).copied().collect())
    }

    /// The entities whose `source:` reads this table of this connection, in file order.
    pub fn bound_to_table(&self, connection: &str, table: &str) -> &[String] {
        self.idx.by_table.get(&(connection.to_string(), table.to_string())).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// The entities whose `source:` calls this tool of this connection, in file order.
    pub fn bound_to_tool(&self, connection: &str, tool: &str) -> &[String] {
        self.idx.by_tool.get(&(connection.to_string(), tool.to_string())).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Every kind below this one, at any depth.
    pub fn all_kinds_of(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut had: HashSet<String> = HashSet::new();
        let mut todo = self.kinds_of(name);
        while let Some(k) = todo.pop() {
            if had.insert(k.clone()) {
                todo.extend(self.kinds_of(&k));
                out.push(k);
            }
        }
        out
    }

    /// The fields an entity's kinds, at any depth, mark personal or restricted, each once.
    pub fn marked_by_kinds(&self, name: &str) -> &[String] {
        let all = self.kind_marks.get_or_init(|| {
            let mut of: HashMap<String, Vec<String>> = HashMap::new();
            for t in self.types.values() {
                let marked = t.masked_fields();
                for a in if marked.is_empty() { Vec::new() } else { self.ancestors(&t.name) } {
                    let list = of.entry(a).or_default();
                    marked.iter().for_each(|f| if !list.contains(f) { list.push(f.clone()) });
                }
            }
            of
        });
        all.get(name).map_or(&[], |l| l)
    }

    /// `a` is `b`, or a kind of `b` at any depth: what fits where `b` is asked for.
    pub fn is_a(&self, a: &str, b: &str) -> bool {
        a == b || self.ancestors(a).iter().any(|x| x == b)
    }

    /// The entity and its ancestors, nearest first.
    pub fn self_and_ancestors(&self, name: &str) -> Vec<String> {
        let mut v = vec![name.to_string()];
        v.extend(self.ancestors(name));
        v
    }

    /// "kind is promo and channel is email or sms": a `where` in words.
    pub fn where_words(w: &IndexMap<String, Vec<Yaml>>) -> String {
        w.iter()
            .map(|(f, vs)| {
                let vals: Vec<String> = vs.iter().map(yaml_words).collect();
                let said = match vals.len() {
                    0 => String::new(),
                    1 => vals[0].clone(),
                    n => format!("{} or {}", vals[..n - 1].join(", "), vals[n - 1]),
                };
                format!("{} is {}", f, said)
            })
            .collect::<Vec<_>>()
            .join(" and ")
    }

    /// Whether a kind picks its rows by a field its reader may not see: one whose values this view leaves out of its
    /// rows, or out of the rows it picks from (`hidden_columns`).
    pub fn picks_by_hidden(&self, t: &TypeDef, field: &str) -> bool {
        [Some(&t.name), t.rows_of.as_ref()].into_iter().flatten().filter_map(|n| self.hidden_columns.get(n)).flatten().any(|c| c.eq_ignore_ascii_case(field))
    }

    /// What a kind picks its rows by, in words its reader may read: `where_words`, and of a private field that there is
    /// one, never its name or its value.
    pub fn where_said(&self, t: &TypeDef) -> String {
        let shown: IndexMap<String, Vec<Yaml>> = t.where_all.iter().filter(|(f, _)| !self.picks_by_hidden(t, f)).map(|(f, v)| (f.clone(), v.clone())).collect();
        let mut said: Vec<String> = Vec::new();
        if !shown.is_empty() {
            said.push(Self::where_words(&shown));
        }
        if shown.len() < t.where_all.len() {
            said.push(crate::private::PICKED.to_string());
        }
        said.join(" and ")
    }

    /// What a metric over an entity counts of that entity's kinds (decision 11): "Counts Sale's
    /// rows, so it includes PromoSales (where kind is promo). It does not include WholesaleSale's
    /// separate rows: never add the two." `None` when the entities it counts have no kinds.
    pub fn metric_kinds_note(&self, m: &MetricDef) -> Option<String> {
        let mut out = Vec::new();
        for e in crate::plane::metric_entities(m, self) {
            let Some(et) = self.types.get(&e) else { continue };
            let base = et.rows_of.clone().unwrap_or_else(|| e.clone());
            let kinds: Vec<&TypeDef> = self.all_kinds_of(&e).iter().filter_map(|k| self.types.get(k)).collect();
            let inc: Vec<String> = kinds.iter().filter(|t| t.is_where_kind() && t.rows_of.as_deref() == Some(base.as_str())).map(|t| format!("{}s (where {})", t.name, self.where_said(t))).collect();
            let sep: Vec<String> = kinds.iter().filter(|t| t.source.is_some()).map(|t| t.name.clone()).collect();
            if inc.is_empty() && sep.is_empty() {
                continue;
            }
            let mut s = format!("Counts {}'s rows", e);
            if !inc.is_empty() {
                s.push_str(&format!(", so it includes {}", inc.join(" and ")));
            }
            s.push('.');
            if !sep.is_empty() {
                s.push_str(&format!(" It does not include {}'s separate rows: never add the two.", sep.join(" or ")));
            }
            out.push(s);
        }
        if out.is_empty() { None } else { Some(out.join(" ")) }
    }

    /// "PromoSale is a kind of Sale. It has Sale's 9 fields (line_id, …) plus 2 of its own: promo_code, campaign. Sale's links (placed_by → Customer) and Sale's 3 guardrails apply to it too."
    pub fn kind_sentence(&self, t: &TypeDef) -> String {
        let Some(p) = &t.parent else { return String::new() };
        // a narrowed field is still the parent's field: count it there
        let in_parent = |f: &str| self.types.get(p).map(|pt| pt.properties.contains_key(f)).unwrap_or(false);
        let inh: Vec<&String> = t.properties.keys().filter(|f| in_parent(f)).collect();
        let own: Vec<&String> = t.properties.keys().filter(|f| !in_parent(f)).collect();
        let list = |v: &[&String]| if v.len() > 4 { format!("{}, …", v[..4].iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ")) } else { v.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ") };
        let chain = self.ancestors(&t.name);
        let links: Vec<String> = self.links_from_any(&chain).iter().map(|r| format!("{} → {}", r.name, r.to)).collect();
        let rules = self.constraints.values().filter(|c| chain.iter().any(|a| c.applies_to.eq_ignore_ascii_case(a))).count();
        let mut s = format!("{} is a kind of {}. It has {}'s {} field{}{}", t.name, p, p, inh.len(), if inh.len() == 1 { "" } else { "s" }, if inh.is_empty() { String::new() } else { format!(" ({})", list(&inh)) });
        s.push_str(&if own.is_empty() { ", and none of its own.".to_string() } else { format!(" plus {} of its own: {}.", own.len(), list(&own)) });
        match (links.is_empty(), rules) {
            (true, 0) => {}
            (false, 0) => s.push_str(&format!(" {}'s links ({}) apply to it too.", p, links.join(", "))),
            (true, n) => s.push_str(&format!(" {}'s {} guardrail{} apply to it too.", p, n, if n == 1 { "" } else { "s" })),
            (false, n) => s.push_str(&format!(" {}'s links ({}) and {}'s {} guardrail{} apply to it too.", p, links.join(", "), p, n, if n == 1 { "" } else { "s" })),
        }
        s
    }

    /// Where a kind's rows are, short: "where kind is promo", "its own rows in user_files.promo_sales".
    pub fn kind_how(&self, t: &TypeDef) -> String {
        if t.is_where_kind() {
            format!("where {}", self.where_said(t))
        } else if let Some(s) = &t.source {
            format!("its own rows in {}.{}", s.connection, if s.table.is_empty() { s.tool.as_str() } else { s.table.as_str() })
        } else {
            "no rows of its own".into()
        }
    }

    /// The rows line agents read for a kind (Part 3 of the sub-kinds spec), or `None` for an entity that is no kind.
    pub fn kind_rows_words(&self, t: &TypeDef) -> Option<String> {
        let p = t.parent.as_ref()?;
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or(p.clone());
            let at = self.types.get(&base).and_then(|b| b.source.as_ref()).map(|s| format!(" ({}.{})", s.connection, if s.table.is_empty() { s.tool.as_str() } else { s.table.as_str() })).unwrap_or_default();
            let has_rows = self.types.get(&base).map(|b| b.source.is_some() || !b.instances.is_empty()).unwrap_or(false);
            return Some(if has_rows {
                format!("{}'s rows where {}{}. Every number about {}s already includes {}s.", base, self.where_said(t), at, p, t.name)
            } else {
                format!("{}'s rows where {}, and {} has no data yet.", base, self.where_said(t), base)
            });
        }
        if let Some(s) = &t.source {
            let from_user = self.sources.get(&s.connection).map(|x| crate::learn::is_from_user(&x.kind)).unwrap_or(false);
            return Some(format!(
                "its own, in {}.{}{}. They may also be among {}'s rows: never add a {} number and a {} number together. Ask the user if a total needs both.",
                s.connection,
                if s.table.is_empty() { s.tool.as_str() } else { s.table.as_str() },
                if from_user { ", a file a person gives you" } else { "" },
                p, p, t.name
            ));
        }
        Some(format!("none of its own: {} is a kind of {} for its words and rules.", t.name, p))
    }

    /// What this space uses that format 3 brought (sub-areas, field sets, `sample:`, a file of both
    /// metrics and functions, `skips:`, an area's owner or reviewer), in words; empty when nothing.
    /// Lorefile 0.2.0 reads none of it.
    pub fn format_3_uses(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.manifest.domains.iter().any(|d| !d.areas.is_empty()) {
            out.push("sub-areas");
        }
        if !self.field_sets.is_empty() || self.types.values().any(|t| !t.includes.is_empty()) {
            out.push("field sets");
        }
        if self.types.values().any(|t| t.sample.is_some()) {
            out.push("`sample:`");
        }
        if !self.logic_files.is_empty() {
            out.push("metrics and functions in one file");
        }
        if self.actions.values().any(|a| !a.skips.is_empty()) {
            out.push("an action's `skips:`");
        }
        if crate::areas::any_steward(self) {
            out.push("an area's owner or reviewer");
        }
        out
    }

    /// What this space uses that format 4 brought (Lorefile 0.3.4), in words; empty when nothing.
    /// Lorefile 0.3.3 and earlier refuse each as an unknown key, so the space says `format: 4` and an older
    /// binary asks to be upgraded instead.
    pub fn format_4_uses(&self) -> Vec<String> {
        let mut out = self.compiled_4_uses();
        // and what the files spell that a compiled space no longer shows (`format4::uses_4`)
        for w in &self.spelled_4 {
            if !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        }
        out
    }

    /// `format_4_uses` as the compiled space alone sees it, in the words `format4` shares with the
    /// text check, then the rule language.
    pub fn compiled_4_uses(&self) -> Vec<String> {
        use crate::format4 as f4;
        let mut out: Vec<&'static str> = Vec::new();
        if self.relationships.iter().any(|r| r.via.is_some()) {
            out.push(f4::VIA);
        }
        if self.manifest.time_zone.is_some() {
            out.push(f4::TIME_ZONE);
        }
        if !self.manifest.uses.is_empty() || !self.manifest.params.is_empty() || !self.manifest.overrides.is_empty() {
            out.push(f4::USES);
        }
        // any field a file writes in its long form: an entity's own, a field set's, a link's
        let any_field = |f: &dyn Fn(&crate::schema::Property) -> bool| -> bool {
            let long = |p: &PropertySpec| matches!(p, PropertySpec::Full(x) if f(x));
            self.types.values().any(|t| t.own_properties().any(|(_, p)| long(p))) || self.field_sets.values().any(|s| s.properties.values().any(long)) || self.relationships.iter().any(|r| r.properties.values().any(f))
        };
        if self.types.values().any(|t| !t.forbidden.is_empty()) || any_field(&|x| x.sensitivity.is_some()) {
            out.push(f4::FORBIDDEN);
        }
        if self.glossary.iter().any(|g| g.scope.is_some()) {
            out.push(f4::WORD_IN);
        }
        if !crate::decisions::all(self).iter().all(|r| r.on == "skip" || r.on == "waiver") || any_field(&|x| !x.decided.is_empty()) {
            out.push(f4::DECIDED);
        }
        if self.types.values().any(|t| !t.waivers.is_empty()) || self.actions.values().any(|a| !a.waivers.is_empty()) {
            out.push(f4::WAIVERS);
        }
        if self.actions.values().any(|a| a.skips.iter().any(|k| k.by.is_some() || k.at.is_some() || k.source.is_some())) {
            out.push(f4::SKIP_WHO);
        }
        if self.actions.values().any(|a| a.does.is_some()) {
            out.push(f4::DOES);
        }
        if self.actions.values().any(|a| a.inputs.values().any(|s| crate::schema::InputSpec::parse(s).is_format_4())) {
            out.push(f4::INPUT);
        }
        let said = |b: &Option<crate::schema::TypeSource>| b.as_ref().map(|b| !b.filter.is_empty() || !b.convert.is_empty()).unwrap_or(false);
        if self.types.values().any(|t| said(&t.source) || said(&t.sample) || !t.copies.is_empty() || t.rows.is_some()) || self.relationships.iter().any(|r| r.resolved.is_some()) {
            out.push(f4::BINDING);
        }
        if self.types.values().any(|t| t.composite_key() || t.source.as_ref().map(|b| b.key.contains(',')).unwrap_or(false)) {
            out.push(f4::COMPOSITE);
        }
        // a column written `metadata.status`: 0.3.3 reads a column of that name, so null
        let path = |b: &Option<crate::schema::TypeSource>| b.as_ref().map(|b| b.columns.values().any(|c| crate::schema::TypeSource::path_of(c).is_some())).unwrap_or(false);
        if self.types.values().any(|t| path(&t.source) || path(&t.sample)) {
            out.push(f4::JSON_PATH);
        }
        if self.constraints.values().any(|c| self.kind_of(&c.applies_to) == Some(Kind::FieldSet)) {
            out.push(f4::FIELD_SET_RULE);
        }
        let shaped = |m: &MetricDef| {
            m.time.is_some() || !m.must_fix.is_empty() || m.window.is_some() || m.unit.is_some() || m.events.is_some() || m.cohort.is_some() || m.as_of.is_some() || m.settles_after.is_some() || m.refreshed.is_some() || matches!(m.grain, Grain::Spec(_))
        };
        if self.metrics.values().any(|m| shaped(m) || m.variants.iter().any(|v| v.time.is_some() || !v.must_fix.is_empty() || v.window.is_some() || v.unit.is_some())) {
            out.push(f4::METRIC);
        }
        if self.metrics.values().any(|m| m.derived.is_some() || !m.combines.is_empty() || m.variants.iter().any(|v| v.derived.is_some() || v.name.is_some())) {
            out.push(f4::DERIVED);
        }
        if self.metrics.values().any(|m| m.basis.map(|b| b.is_format_4()).unwrap_or(false) || m.variants.iter().any(|v| v.basis.map(|b| b.is_format_4()).unwrap_or(false))) {
            out.push(f4::BASIS);
        }
        if self.functions.values().any(|f| f.auth.is_some() || matches!(f.writes_back, Some(crate::schema::OneOrMany::Many(_))) || f.runs.as_ref().map(|r| !r.steps.is_empty()).unwrap_or(false)) {
            out.push(f4::FUNCTION);
        }
        let mut out: Vec<String> = out.into_iter().map(String::from).collect();
        // the rule language (format freeze spec, step 5a): Lorefile's own functions, the shorthands,
        // and a `sql:` template, read from each guardrail by the helper an import's files use too
        let (mut functions, mut shorthands, mut template): (Vec<&str>, Vec<&str>, bool) = (Vec::new(), Vec::new(), false);
        for c in self.constraints.values() {
            let f = crate::rules::rule_format_4(&c.rule, c.sql.as_deref());
            functions.extend(f.functions);
            shorthands.extend(f.shorthands);
            template |= f.template;
        }
        let named = |xs: &mut Vec<&str>, one: &str, many: &str| -> Option<String> {
            xs.sort();
            xs.dedup();
            match xs.len() {
                0 => None,
                1 => Some(format!("{} {}", one, xs[0])),
                n => Some(format!("{} {} and {}", many, xs[..n - 1].join(", "), xs[n - 1])),
            }
        };
        let mut calls: Vec<String> = functions.iter().map(|f| format!("`{}()`", f)).collect();
        calls.sort();
        calls.dedup();
        let mut calls: Vec<&str> = calls.iter().map(|c| c.as_str()).collect();
        out.extend(named(&mut calls, "the rule function", "the rule functions"));
        out.extend(named(&mut shorthands, "the shorthand", "the shorthands"));
        if template {
            out.push("a `{{…}}` template in a guardrail's `sql:`".into());
        }
        out
    }

    /// What this space uses that format 2 brought (kinds, `distinct:` pairs, area colours,
    /// `people.yaml`), in words; empty when nothing. Lorefile 0.1.0 reads none of it.
    pub fn format_2_uses(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.types.values().any(|t| t.extends.is_some() || t.where_.is_some()) {
            out.push("kinds (`extends`, `where`)");
        }
        if self.trust.as_ref().map(|b| !b.distinct.is_empty()).unwrap_or(false) {
            out.push("`distinct:`");
        }
        if self.manifest.domains.iter().any(|d| d.color.is_some()) {
            out.push("area colours");
        }
        if self.people.is_some() {
            out.push("people.yaml");
        }
        out
    }

    /// E019's one sentence when this space, or a base it uses, says a format newer than this
    /// Lorefile reads, or a `format:` that is no whole number; `None` when it can be read. Every
    /// read tool, `check`, every save and every import into the space answers with it instead of an
    /// answer (STABILITY.md).
    pub fn newer_refusal(&self) -> Option<String> {
        if let Some(f) = self.newer_format {
            return Some(crate::schema::newer_sentence("This space", f));
        }
        let whose = |w: &Option<String>| w.as_ref().map(|l| format!("The {} this space uses", l)).unwrap_or_else(|| "This space".into());
        if let Some((w, said)) = self.odd_formats.iter().find(|(w, _)| w.is_none()) {
            return Some(crate::schema::odd_format_sentence(&whose(w), said));
        }
        if let Some((label, f)) = self.newer_bases.first() {
            return Some(crate::schema::newer_sentence(&format!("The {} this space uses", label), *f));
        }
        self.odd_formats.first().map(|(w, said)| crate::schema::odd_format_sentence(&whose(w), said))
    }

    /// W157's sentence when the space is in an older format than this binary writes: every save,
    /// import and accept answers with it instead (format freeze spec, step 2: read, don't write).
    /// Reads and checks work as usual. `None` for a format 5 space.
    pub fn older_refusal(&self) -> Option<String> {
        self.older_format.map(crate::schema::older_sentence)
    }

    /// The file format this space needs, and in words what needs it: 4, 3 or 2 with what that
    /// format brought, or 1 and nothing. The one answer for a compiled space (format freeze spec,
    /// step 5b): W118, every save, the exports and the tests ask it, so they can't drift apart.
    pub fn format_needed(&self) -> (u32, Vec<String>) {
        let four = self.format_4_uses();
        if !four.is_empty() {
            return (4, four);
        }
        let three = self.format_3_uses();
        if !three.is_empty() {
            return (3, three.into_iter().map(String::from).collect());
        }
        let two = self.format_2_uses();
        if !two.is_empty() {
            return (2, two.into_iter().map(String::from).collect());
        }
        (1, Vec::new())
    }

    /// Swap in another trust book (the one a save is about to write) and resolve again.
    pub fn set_trust(&mut self, book: Option<TrustBook>) {
        self.trust = book;
        self.graded = trust::resolve(self);
        // who decided what is part of how People names someone: worked out again when asked
        self.answering = std::sync::OnceLock::new();
        self.people_seen = std::sync::OnceLock::new();
    }

    /// The grade of one thing right now.
    pub fn grade_of(&self, k: TKind, name: &str) -> trust::Status {
        self.graded.get(k, name)
    }

    /// A metric's basis, or a variant's when they differ: "transactional", "attributed · modelled".
    pub fn basis_words(m: &MetricDef) -> Option<String> {
        let words = Self::bases_of(m);
        if words.is_empty() { None } else { Some(words.join(" · ")) }
    }

    /// Every basis a metric says: its own, then each variant's that differs. Empty when none.
    pub fn bases_of(m: &MetricDef) -> Vec<&'static str> {
        let mut words: Vec<&'static str> = Vec::new();
        if let Some(b) = m.basis {
            words.push(b.word());
        }
        for v in &m.variants {
            if let Some(b) = v.basis {
                if !words.contains(&b.word()) {
                    words.push(b.word());
                }
            }
        }
        words
    }

    /// Resolves the IRI of everything that has one.
    fn resolve_iris(&self) -> Iris {
        let mut iris = iri::base(&self.manifest);
        let terms = self.term_words();
        let man = "ontology.yaml";
        iris.put(Key::Space, None, man, &terms);
        for d in &self.manifest.domains {
            iris.put(Key::Domain(d.name.clone()), None, man, &terms);
        }
        for t in self.types.values() {
            iris.put(Key::Entity(t.name.clone()), t.iri.as_deref(), &t.file, &terms);
            // a field a kind gets from its parent keeps the parent's IRI: only own fields get one here
            let parent_has = |f: &str| t.parent.as_ref().and_then(|p| self.types.get(p)).map(|p| p.properties.contains_key(f)).unwrap_or(false);
            for (pn, p) in t.properties.iter().filter(|(n, _)| !parent_has(n)) {
                iris.put(Key::Field(t.name.clone(), pn.clone()), p.normalize().iri.as_deref(), &t.file, &terms);
            }
        }
        for r in &self.relationships {
            iris.put(Key::Link(r.from.clone(), r.name.clone()), r.iri.as_deref(), &r.file, &terms);
        }
        for (i, g) in self.glossary.iter().enumerate() {
            iris.put(Key::Term(i), g.iri.as_deref(), g.file_or_default(), &terms);
        }
        for c in self.constraints.values() {
            iris.put(Key::Guardrail(c.id.clone()), c.iri.as_deref(), &c.file, &terms);
        }
        for a in self.actions.values() {
            iris.put(Key::Action(a.name.clone()), a.iri.as_deref(), &a.file, &terms);
        }
        // areas, sub-areas, metrics, functions, sources and field sets, each with its own `iri:` when
        // it says one (format 5, D4)
        iris.put_the_rest(self);
        iris
    }

    /// The glossary's words, in order (term IRIs are derived from them).
    pub fn term_words(&self) -> Vec<String> {
        self.glossary.iter().map(|g| g.term.clone()).collect()
    }

    // ---------- IRIs ----------

    pub fn iri_type(&self, name: &str) -> String {
        self.iris.get(&Key::Entity(name.to_string()))
    }
    pub fn iri_field(&self, type_name: &str, field: &str) -> String {
        // an inherited (or narrowed) field is the parent's field: the same IRI
        if let Some(p) = self.types.get(type_name).and_then(|t| t.parent.clone()) {
            if self.types.get(&p).map(|pt| pt.properties.contains_key(field)).unwrap_or(false) {
                return self.iri_field(&p, field);
            }
        }
        self.iris.get(&Key::Field(type_name.to_string(), field.to_string()))
    }
    pub fn iri_link(&self, r: &Relationship) -> String {
        self.iris.get(&Key::Link(r.from.clone(), r.name.clone()))
    }
    pub fn iri_guardrail(&self, id: &str) -> String {
        self.iris.get(&Key::Guardrail(id.to_string()))
    }
    pub fn iri_action(&self, name: &str) -> String {
        self.iris.get(&Key::Action(name.to_string()))
    }
    #[cfg_attr(not(feature = "rdf"), allow(dead_code))] // read by the Turtle export only
    pub fn iri_term(&self, index: usize) -> String {
        self.iris.map.get(&Key::Term(index)).cloned().unwrap_or_else(|| self.iris.derived(&Key::Term(index), &self.term_words()))
    }
    pub fn iri_metric(&self, name: &str) -> String {
        self.iris.get(&Key::Metric(name.to_string()))
    }
    pub fn iri_function(&self, name: &str) -> String {
        self.iris.get(&Key::Function(name.to_string()))
    }
    pub fn iri_source(&self, connection: &str) -> String {
        self.iris.get(&Key::Source(connection.to_string()))
    }
    pub fn iri_domain(&self, name: &str) -> String {
        self.iris.get(&Key::Domain(name.to_string()))
    }
    /// The IRI of whatever a name refers to (a glossary term's `means`).
    #[cfg_attr(not(feature = "rdf"), allow(dead_code))] // read by the Turtle export only
    pub fn iri_of_name(&self, name: &str) -> Option<String> {
        if let Some(t) = self.type_(name) {
            return Some(self.iri_type(&t.name));
        }
        if let Some(r) = self.relationship(name).first() {
            return Some(self.iri_link(r));
        }
        if let Some(a) = self.action(name) {
            return Some(self.iri_action(&a.name));
        }
        if let Some(c) = self.constraint(name) {
            return Some(self.iri_guardrail(&c.id));
        }
        if self.metrics.contains_key(name) {
            return Some(self.iri_metric(name));
        }
        if self.functions.contains_key(name) {
            return Some(self.iri_function(name));
        }
        if self.sources.contains_key(name) {
            return Some(self.iri_source(name));
        }
        None
    }

    pub fn stats(&self) -> Stats {
        Stats {
            types: self.types.len(),
            relationships: self.relationships.len(),
            constraints: self.constraints.len(),
            actions: self.actions.len(),
            sources: self.sources.len(),
            glossary_terms: self.glossary.len(),
            metrics: self.metrics.len(),
            functions: self.functions.len(),
            files: self.files.len(),
        }
    }

    // ---------- layers (`uses:`, #75) ----------

    /// The base a definition comes from, by the file `compose` gave it (`uses/pack-personal/…`):
    /// `pack personal`, `space acme-sales`. `None` for this space's own files.
    pub fn layer_of(&self, file: &str) -> Option<String> {
        layer_of(&self.used, file)
    }

    /// The base this space's `uses:` lists that brought `label` (itself when listed directly).
    pub fn listed_base(&self, label: &str) -> String {
        self.through.get(label).cloned().unwrap_or_else(|| label.to_string())
    }

    /// "through space mid" when `label` was brought by another base `uses:` lists; `None` when it is
    /// listed itself (#75: a base brings its own bases with it, the 0.4.4 review, ontology 2).
    pub fn through_words(&self, label: &str) -> Option<String> {
        self.through.get(label).filter(|d| d.as_str() != label).map(|d| format!("through {}", d))
    }

    /// Where a definition (or a row, or a field) comes from, in words: its base's label, or `this
    /// space` for one of the space's own files.
    pub fn origin_words(&self, file: &str) -> String {
        self.layer_of(file).unwrap_or_else(|| "this space".to_string())
    }

    // ---------- name resolution ----------

    /// Find a type by exact name, case-insensitive name, or glossary term.
    pub fn type_(&self, name: &str) -> Option<&TypeDef> {
        if let Some(t) = self.types.get(name) {
            return Some(t);
        }
        let lower = name.to_lowercase();
        if let Some(t) = self.idx.lower.get(&lower).and_then(|n| self.types.get(n)) {
            return Some(t);
        }
        self.idx.words.get(&lower).and_then(|means| self.types.get(means))
    }

    /// Relationships matching a plain name (`supplies`) or qualified (`Supplier.supplies`).
    pub fn relationship(&self, name: &str) -> Vec<&Relationship> {
        let named = |n: &str| self.idx.named.get(&n.to_ascii_lowercase()).into_iter().flatten().map(|&i| &self.relationships[i]);
        if let Some((from, rel)) = name.split_once('.') {
            return named(rel).filter(|r| r.from.eq_ignore_ascii_case(from)).collect();
        }
        named(name).collect()
    }

    /// The link an effect means when it runs `name` from a `from` to a `to`: link names are
    /// global, so two entities may each declare one called `offloaded_from`, and the link is
    /// found through the entity it belongs to, the one it starts at. A qualified name, or a name
    /// only one entity declares, is that link. Else the one link of that name that starts at a
    /// `from` type or a parent of it (narrowed by its end when several do), from the first of
    /// `froms` that settles it. `Err` holds every link of the name when none or several
    /// fit (empty when the name is unknown).
    pub fn link_for(&self, name: &str, froms: &[&str], tos: &[&str]) -> Result<&Relationship, Vec<&Relationship>> {
        let all = self.relationship(name);
        if all.len() == 1 {
            return Ok(all[0]);
        }
        if all.is_empty() {
            return Err(all);
        }
        for from in froms {
            let starts: Vec<&Relationship> = all.iter().copied().filter(|r| self.is_a(from, &r.from)).collect();
            if starts.len() == 1 {
                return Ok(starts[0]);
            }
            if starts.len() > 1 {
                let ends: Vec<&Relationship> = starts.iter().copied().filter(|r| tos.iter().any(|t| self.is_a(t, &r.to))).collect();
                if ends.len() == 1 {
                    return Ok(ends[0]);
                }
            }
        }
        Err(all)
    }

    /// "EbsStay (→ EarlyBagStore) and StorageRecord (→ WarehouseLocation)": the entities that
    /// declare links of one name, for a warning that has to name both.
    pub fn link_owners_words(rels: &[&Relationship]) -> String {
        let parts: Vec<String> = rels.iter().map(|r| format!("{} (→ {})", r.from, r.to)).collect();
        match parts.len() {
            0 => String::new(),
            1 => parts[0].clone(),
            n => format!("{} and {}", parts[..n - 1].join(", "), parts[n - 1]),
        }
    }

    pub fn action(&self, name: &str) -> Option<&ActionDef> {
        self.actions
            .get(name)
            .or_else(|| self.actions.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }

    pub fn constraint(&self, id: &str) -> Option<&Constraint> {
        self.constraints
            .get(id)
            .or_else(|| self.constraints.iter().find(|(k, _)| k.eq_ignore_ascii_case(id)).map(|(_, v)| v))
    }

    /// What does this name refer to?
    pub fn kind_of(&self, name: &str) -> Option<Kind> {
        if self.type_(name).is_some() {
            Some(Kind::Type)
        } else if !self.relationship(name).is_empty() {
            Some(Kind::Relationship)
        } else if self.action(name).is_some() {
            Some(Kind::Action)
        } else if self.constraint(name).is_some() {
            Some(Kind::Constraint)
        } else if self.sources.contains_key(name) {
            Some(Kind::Source)
        } else if self.metrics.contains_key(name) {
            Some(Kind::Metric)
        } else if self.functions.contains_key(name) {
            Some(Kind::Function)
        } else if self.field_set(name).is_some() {
            // a rule on a field set runs on every entity that includes it (format 4)
            Some(Kind::FieldSet)
        } else {
            None
        }
    }

    /// The field a word means when its `means:` is `Entity.field` (0.4.21): `(entity, field)` as the space writes
    /// them. Only when nothing `kind_of` finds has that name, so `Client.partner`, a link, still means the link
    /// even if a field has that name too. The field may be the entity's own, one from a parent (`extends`) or one
    /// from a field set it includes. No new key: format 5's `means:` is text, and this is what it may name.
    pub fn word_field(&self, means: &str) -> Option<(String, String)> {
        let (e, f) = means.trim().split_once('.')?;
        let (e, f) = (e.trim(), f.trim());
        if e.is_empty() || f.is_empty() || f.contains('.') {
            return None;
        }
        let t = self.types.get(e).or_else(|| self.idx.lower.get(&e.to_lowercase()).and_then(|n| self.types.get(n)))?;
        let field = t.properties.keys().find(|k| k.as_str() == f).or_else(|| t.properties.keys().find(|k| k.eq_ignore_ascii_case(f)))?;
        if self.kind_of(means).is_some() {
            return None;
        }
        Some((t.name.clone(), field.clone()))
    }

    /// What a word's `means:` names (0.4.21): what `kind_of` finds, else a field (`word_field`). `None` for nothing
    /// here, which W108 warns about.
    pub fn word_target(&self, means: &str) -> Option<WordTarget> {
        match self.kind_of(means) {
            Some(k) => Some(WordTarget::Thing(k)),
            None => self.word_field(means).map(|(e, f)| WordTarget::Field(e, f)),
        }
    }

    /// The words for one field of an entity (0.4.21), not retired: those that mean `Entity.field`, and those that
    /// mean the same field on a parent it gets it from. In the glossary's order.
    pub fn field_words(&self, entity: &str, field: &str) -> Vec<&crate::schema::GlossaryTerm> {
        if self.glossary.is_empty() {
            return Vec::new();
        }
        self.glossary
            .iter()
            // the field's own name first: `word_field` reads every action and guardrail, so it runs only for words
            // about a field of this name (0.4.21 review: describe took seconds with many field words)
            .filter(|g| g.retired.is_none() && g.means.split_once('.').is_some_and(|(_, f)| f.trim().eq_ignore_ascii_case(field)))
            .filter(|g| self.word_field(&g.means).is_some_and(|(e, f)| f == field && self.is_a(entity, &e)))
            .collect()
    }

    /// Every field word in the space by the field it names (0.4.21): `(entity, field)` → the terms, in the
    /// glossary's order, worked out once for a loop over many entities (the export, the page's plane).
    pub fn field_words_all(&self) -> HashMap<(String, String), Vec<String>> {
        let mut out: HashMap<(String, String), Vec<String>> = HashMap::new();
        for g in self.glossary.iter().filter(|g| g.retired.is_none() && g.means.contains('.')) {
            if let Some(k) = self.word_field(&g.means) {
                out.entry(k).or_default().push(g.term.clone());
            }
        }
        out
    }

    /// The includes of a field set on an entity, its parents' included: one per time it is included
    /// (a set included twice, with two prefixes, is two).
    pub fn includes_of<'a>(&'a self, entity: &str, set: &str) -> Vec<&'a crate::schema::Include> {
        self.self_and_ancestors(entity).into_iter().filter_map(|n| self.types.get(&n)).flat_map(|t| t.includes.iter()).filter(|i| i.set().eq_ignore_ascii_case(set)).collect()
    }

    pub fn domain_of(&self, type_name: &str) -> Option<String> {
        if let Some(t) = self.types.get(type_name) {
            if let Some(d) = &t.domain {
                return Some(d.clone());
            }
        }
        self.idx.listed.get(type_name).cloned()
    }

    /// Links from this entity, its own first, then those it gets from its parents.
    pub fn outgoing(&self, type_name: &str) -> Vec<&Relationship> {
        let chain = self.self_and_ancestors(type_name);
        let mut out: Vec<&Relationship> = Vec::new();
        for n in &chain {
            out.extend(self.idx.from.get(n).into_iter().flatten().map(|&i| &self.relationships[i]));
        }
        out
    }

    /// Links that end here, or at a parent: a link that ends at Sale accepts any kind of Sale.
    pub fn incoming(&self, type_name: &str) -> Vec<&Relationship> {
        let chain = self.self_and_ancestors(type_name);
        let mut out: Vec<&Relationship> = Vec::new();
        for n in &chain {
            out.extend(self.idx.to.get(n).into_iter().flatten().map(|&i| &self.relationships[i]));
        }
        out
    }

    // ---------- constraints ----------

    /// The guardrails whose `applies_to` is this name (any case; an entity's words count as the entity).
    pub fn rules_on(&self, name: &str) -> Vec<&Constraint> {
        let key = self.type_(name).map(|t| t.name.to_ascii_lowercase()).unwrap_or_else(|| name.to_ascii_lowercase());
        self.idx.rules_on.get(&key).into_iter().flatten().filter_map(|&i| self.constraints.get_index(i).map(|(_, c)| c)).collect()
    }

    /// Constraints that apply to a type, relationship, or action. For a type: its own, its
    /// parents' and its links' rules, which is what an action's check runs on an input of that
    /// type, except the rules on its links whose other end the action does not take
    /// (`check_plan` says which). For an action: every rule its check runs.
    pub fn constraints_for(&self, name: &str) -> Vec<&Constraint> {
        let mut out: Vec<&Constraint> = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        // the names it is written on: this one, and for an entity its parents and its links (plain and qualified)
        let mut keys: Vec<String> = vec![name.to_ascii_lowercase()];
        if let Some(t) = self.type_(name) {
            // rules on its parents apply to a kind too, never the other way round
            let chain = self.self_and_ancestors(&t.name);
            keys.extend(chain.iter().map(|n| n.to_ascii_lowercase()));
            // and the rules on the field sets it (or a parent) includes (format 4)
            for n in &chain {
                if let Some(x) = self.types.get(n) {
                    keys.extend(x.includes.iter().map(|i| i.set().to_ascii_lowercase()));
                }
            }
            for r in self.links_touching(&chain) {
                keys.push(r.name.to_ascii_lowercase());
                keys.push(r.qualified().to_ascii_lowercase());
            }
        }
        for key in &keys {
            for &i in self.idx.rules_on.get(key).into_iter().flatten() {
                if seen.insert(i) {
                    if let Some((_, c)) = self.constraints.get_index(i) {
                        out.push(c);
                    }
                }
            }
        }
        // an action: everything its check runs (`check_plan`): the rules on it, on its inputs'
        // entities, parents and links, its inputs' kinds', and what `checks` lists, less its skips
        if let Some(a) = self.action(name).filter(|_| self.type_(name).is_none()) {
            for p in self.check_plan(a).runs {
                if let Some(i) = self.constraints.get_index_of(&p.rule.id) {
                    if seen.insert(i) {
                        out.push(p.rule);
                    }
                }
            }
        }
        out.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.id.cmp(&b.id)));
        out
    }

    /// Actions whose inputs include this type, or a parent of it (a PromoSale can be passed to an action that takes a Sale).
    pub fn actions_involving(&self, type_name: &str) -> Vec<&ActionDef> {
        let chain = self.self_and_ancestors(type_name);
        self.actions
            .values()
            .filter(|a| a.input_entities().iter().any(|(_, t)| chain.contains(t)))
            .collect()
    }

    /// The rules on actions that take this entity (or a parent of it) and read that input, by
    /// action in the actions' order: a condition for one step sits on its action, so an agent
    /// asking "what rules apply to orders?" needs to hear of them too (0.3.0 review, O5).
    pub fn rules_on_actions_taking(&self, type_name: &str) -> Vec<(String, Vec<String>)> {
        let Some(t) = self.type_(type_name) else { return Vec::new() };
        let chain = self.self_and_ancestors(&t.name);
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for a in self.actions.values() {
            let mut names: Vec<String> = a.input_entities().into_iter().filter(|(_, ty)| chain.contains(ty)).map(|(n, _)| n).collect();
            names.dedup();
            if names.is_empty() {
                continue;
            }
            let mut ids: Vec<String> = self
                .rules_on(&a.name)
                .into_iter()
                .filter(|c| self.kind_of(&c.applies_to) == Some(Kind::Action))
                .filter(|c| crate::rules::compile(&c.rule).map(|p| crate::rules::variables_of(&p).iter().any(|v| names.contains(v))).unwrap_or(false))
                .map(|c| c.id.clone())
                .collect();
            ids.sort();
            if !ids.is_empty() {
                out.push((a.name.clone(), ids));
            }
        }
        out
    }

    /// `rules_on_actions_taking` in one sentence, with the call that shows them: "4 more on actions
    /// that take an Order: cancel_order (EC-001), refund_order (EC-004, PM-001, RT-004). Each
    /// action's own: constraints_for(\"cancel_order\")." None when there are none.
    pub fn rules_on_actions_words(&self, type_name: &str) -> Option<String> {
        let list = self.rules_on_actions_taking(type_name);
        let first = list.first()?.0.clone();
        let t = self.type_(type_name).map(|t| t.name.clone()).unwrap_or_else(|| type_name.to_string());
        let n: usize = list.iter().map(|(_, ids)| ids.len()).sum();
        let shown: Vec<String> = list.iter().take(8).map(|(a, ids)| format!("{} ({})", a, ids.join(", "))).collect();
        let more = if list.len() > 8 { format!(", and {} more actions", list.len() - 8) } else { String::new() };
        Some(format!("{} more on actions that take {}: {}{}. Each action's own: constraints_for({}).", n, a_an(&t), shown.join(", "), more, json!(first)))
    }

    /// The metrics that count an entity and the functions that take it, give it or write it back:
    /// what `list(kind="metric" | "function", about=…)` gives, for an entity's "Used in".
    pub fn used_in(&self, type_name: &str) -> (Vec<String>, Vec<String>) {
        let metrics = self.metrics.keys().filter(|m| self.entities_of(Listed::Metric, m).iter().any(|e| e == type_name)).cloned().collect();
        let functions = self.functions.keys().filter(|f| self.entities_of(Listed::Function, f).iter().any(|e| e == type_name)).cloned().collect();
        (metrics, functions)
    }

    // ---------- graph ----------

    pub fn neighbors(&self, name: &str, depth: usize) -> Option<Subgraph> {
        let root = self.type_(name)?.name.clone();
        let depth = depth.clamp(1, 6);
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        let mut edges: Vec<EdgeInfo> = Vec::new();
        let mut edge_seen: HashSet<String> = HashSet::new();
        seen.insert(root.clone(), 0);
        queue.push_back((root.clone(), 0));
        while let Some((node, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            let chain = self.self_and_ancestors(&node);
            for r in self.links_touching(&chain) {
                let key = format!("{}>{}>{}", r.from, r.name, r.to);
                if edge_seen.insert(key) {
                    edges.push(EdgeInfo {
                        relationship: r.name.clone(),
                        from: r.from.clone(),
                        to: r.to.clone(),
                        cardinality: r.cardinality.clone(),
                    });
                }
                let other = if chain.contains(&r.from) { &r.to } else { &r.from };
                if !seen.contains_key(other) {
                    seen.insert(other.clone(), d + 1);
                    queue.push_back((other.clone(), d + 1));
                }
            }
        }
        let mut nodes: Vec<NodeInfo> = seen
            .into_iter()
            .map(|(n, d)| NodeInfo {
                description: self.types.get(&n).map(|t| truncate(&t.description, 140)).unwrap_or_default(),
                name: n,
                depth: d,
            })
            .collect();
        nodes.sort_by(|a, b| a.depth.cmp(&b.depth).then(a.name.cmp(&b.name)));
        Some(Subgraph { root, nodes, edges })
    }

    /// Shortest path between two types, following relationships in either direction.
    pub fn path(&self, from: &str, to: &str) -> Option<Vec<EdgeInfo>> {
        let start = self.type_(from)?.name.clone();
        let goal = self.type_(to)?.name.clone();
        if start == goal {
            return Some(vec![]);
        }
        let mut prev: HashMap<String, (String, EdgeInfo)> = HashMap::new();
        let mut queue = VecDeque::from([start.clone()]);
        let mut seen: HashSet<String> = HashSet::from([start.clone()]);
        while let Some(node) = queue.pop_front() {
            let chain = self.self_and_ancestors(&node);
            for r in self.links_touching(&chain) {
                let other = if chain.contains(&r.from) { r.to.clone() } else { r.from.clone() };
                if seen.insert(other.clone()) {
                    prev.insert(
                        other.clone(),
                        (
                            node.clone(),
                            EdgeInfo {
                                relationship: r.name.clone(),
                                from: r.from.clone(),
                                to: r.to.clone(),
                                cardinality: r.cardinality.clone(),
                            },
                        ),
                    );
                    if other == goal {
                        let mut path = Vec::new();
                        let mut cur = goal.clone();
                        while cur != start {
                            let (p, e) = prev.get(&cur).unwrap().clone();
                            path.push(e);
                            cur = p;
                        }
                        path.reverse();
                        return Some(path);
                    }
                    queue.push_back(other);
                }
            }
        }
        None
    }

    // ---------- search ----------

    /// Text as the caller this space answers reads it: on the public view, every private name in
    /// it `(private)` (`masked`); anywhere else, as written. What search, `list`'s words and a
    /// summary's task match.
    pub fn seen<'s>(&self, text: &'s str) -> std::borrow::Cow<'s, str> {
        match &self.masked {
            Some(m) => m.seen(text),
            None => std::borrow::Cow::Borrowed(text),
        }
    }

    /// Texts joined by spaces, each as the caller reads it (`seen`): a private name is read in each
    /// text, never across two, as the answer writes them.
    fn seen_joined(&self, parts: &[&str]) -> String {
        parts.iter().map(|p| self.seen(p)).collect::<Vec<_>>().join(" ")
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let mut hits = self.search_all(query, false);
        hits.truncate(limit.max(1));
        hits
    }

    /// Every hit for a query, scored, in no order (`search_all` sorts them).
    fn search_hits(&self, query: &str) -> Vec<Hit> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        // each text as the caller reads it: on the public view a private name in it is `(private)`
        let score_text = |text: &str, weight: u32| -> u32 {
            let t = self.seen(text).to_lowercase();
            if t == q {
                return weight + 40;
            }
            if t.contains(&q) {
                return weight;
            }
            let hits = words.iter().filter(|w| t.contains(*w)).count() as u32;
            if hits == words.len() as u32 && hits > 0 {
                weight / 2
            } else if hits > 0 {
                weight / 4
            } else {
                0
            }
        };
        let mut hits: Vec<Hit> = Vec::new();

        for t in self.types.values() {
            let mut s = score_text(&t.name, 100).max(score_text(&snake(&t.name).replace('_', " "), 90));
            s = s.max(score_text(&t.description, 40));
            for tag in &t.tags {
                s = s.max(score_text(tag, 50));
            }
            for (pn, p) in &t.properties {
                s = s.max(score_text(pn, 35)).max(score_text(&p.normalize().description, 20));
            }
            if s > 0 {
                hits.push(Hit { kind: Kind::Type, name: t.name.clone(), snippet: truncate(&t.description, 140), score: s, file: t.file.clone(), next: None });
            }
        }
        for r in &self.relationships {
            let s = score_text(&r.name, 80).max(score_text(&r.description, 35));
            if s > 0 {
                hits.push(Hit {
                    kind: Kind::Relationship,
                    name: r.qualified(),
                    snippet: format!("{} → {} ({})", r.from, r.to, r.cardinality),
                    score: s,
                    file: r.file.clone(),
                    next: None,
                });
            }
        }
        for c in self.constraints.values() {
            let mut s = score_text(&c.id, 100).max(score_text(&c.name, 70)).max(score_text(&c.description, 35));
            s = s.max(score_text(&c.rule, 30)).max(score_text(&c.rationale, 25)).max(score_text(&c.applies_to, 30));
            for tag in &c.tags {
                s = s.max(score_text(tag, 45));
            }
            if s > 0 {
                hits.push(Hit {
                    kind: Kind::Constraint,
                    name: c.id.clone(),
                    snippet: format!("[{}] {} — on {}", c.severity, c.name, c.applies_to),
                    score: s,
                    file: c.file.clone(),
                    next: None,
                });
            }
        }
        for a in self.actions.values() {
            let s = score_text(&a.name, 90).max(score_text(&a.name.replace('_', " "), 85)).max(score_text(&a.description, 40));
            if s > 0 {
                hits.push(Hit { kind: Kind::Action, name: a.name.clone(), snippet: truncate(&a.description, 140), score: s, file: a.file.clone(), next: None });
            }
        }
        for g in &self.glossary {
            let s = score_text(&g.term, 95).max(score_text(&g.description, 30));
            if s > 0 {
                // a word for a field (0.4.21) says which, and opens its entity
                let field = g.means.contains('.').then(|| self.word_field(&g.means)).flatten();
                let means = match &field {
                    Some((e, f)) => format!("the field {} of {}", f, e),
                    None => format!("means {}", g.means),
                };
                hits.push(Hit {
                    kind: Kind::Term,
                    name: g.term.clone(),
                    snippet: format!("{}{}", means, if g.description.is_empty() { String::new() } else { format!(" — {}", truncate(&g.description, 100)) }),
                    score: s,
                    file: g.file_or_default().into(),
                    next: field.map(|(e, _)| format!("describe({})", json!(e))),
                });
            }
        }
        for m in self.metrics.values() {
            let s = score_text(&m.name, 95).max(score_text(&m.name.replace('_', " "), 85)).max(score_text(&m.description, 40)).max(score_text(&m.caveats, 20));
            if s > 0 {
                hits.push(Hit { kind: Kind::Metric, name: m.name.clone(), snippet: truncate(&m.description, 140), score: s, file: m.file.clone(), next: None });
            }
        }
        for f in self.functions.values() {
            let s = score_text(&f.name, 95).max(score_text(&f.name.replace('_', " "), 85)).max(score_text(&f.description, 40));
            if s > 0 {
                hits.push(Hit { kind: Kind::Function, name: f.name.clone(), snippet: truncate(&f.description, 140), score: s, file: f.file.clone(), next: None });
            }
        }
        for s in self.sources.values() {
            let sc = score_text(&s.connection, 80).max(score_text(&s.kind, 40)).max(score_text(&s.description, 30));
            if sc > 0 {
                hits.push(Hit { kind: Kind::Source, name: s.connection.clone(), snippet: format!("{} source", s.kind), score: sc, file: s.file.clone(), next: None });
            }
        }
        // known questions (preview `known-questions@1`): by their name and the ways people ask them
        for q in self.questions.values() {
            let mut s = score_text(&q.name, 90).max(score_text(&q.name.replace('_', " "), 85)).max(score_text(&q.asks, 80)).max(score_text(&q.answer, 30));
            for a in &q.also_asked {
                s = s.max(score_text(a, 70));
            }
            if s > 0 {
                hits.push(Hit { kind: Kind::Question, name: q.name.clone(), snippet: truncate(&q.asks, 140), score: s, file: q.file.clone(), next: Some(format!("describe({})", json!(q.name))) });
            }
        }
        self.more_hits(&score_text, &mut hits);
        hits
    }

    /// Everyone who owns, reviews or approves something, as People names them (worked out once).
    pub fn answering(&self) -> &[crate::people::One] {
        self.answering.get_or_init(|| crate::people::answering(self))
    }

    /// `people::derive(self, &[])`, worked out once for this loaded space (0.4.21).
    pub fn people_seen(&self) -> &crate::people::Derived {
        self.people_seen.get_or_init(|| crate::people::derive(self, &[]))
    }

    /// `people::Lookups` for this loaded space, worked out once (0.4.24).
    pub fn people_lookups(&self) -> &crate::people::Lookups {
        self.people_lookups.get_or_init(|| crate::people::Lookups::of(self))
    }

    /// Areas and sub-areas, field sets and owners as hits (screen-gaps batch 5, Find #5): "reclaim"
    /// finds the sub-area `Baggage / Arrival and reclaim`, "audit" the field set, "passenger
    /// services" the Head of passenger services and what they own.
    fn more_hits(&self, score_text: &dyn Fn(&str, u32) -> u32, hits: &mut Vec<Hit>) {
        // areas: the ones ontology.yaml names, then any an entity names that it does not
        let mut areas = self.area_names();
        // "Other" holds what is in no area: no area to find, unless ontology.yaml names one so
        let other_named = self.manifest.domains.iter().any(|d| d.name == "Other");
        for a in self.area_groups().keys() {
            if !areas.contains(a) && (a != "Other" || other_named) {
                areas.push(a.clone());
            }
        }
        let found: Vec<(String, u32)> = areas
            .into_iter()
            .filter_map(|a| {
                let (_, sub) = split_area(&a);
                let s = score_text(&a, 85).max(sub.map(|x| score_text(x, 90)).unwrap_or(0)).max(score_text(self.area_description(&a).unwrap_or(""), 25));
                (s > 0).then_some((a, s))
            })
            .collect();
        if !found.is_empty() {
            let counts = self.area_counts();
            let entities = |a: &str| counts.iter().filter(|(k, _)| in_area(k, a)).map(|(_, c)| c[0]).sum::<usize>();
            for (a, s) in found {
                let (top, sub) = split_area(&a);
                let subs = self.manifest.domains.iter().find(|d| d.name == a).map(|d| d.areas.len()).unwrap_or(0);
                let what = match sub {
                    Some(_) => format!("sub-area of {} · {}", top, plural(entities(&a), "entity")),
                    None if subs > 0 => format!("area · {} · {}", plural(subs, "sub-area"), plural(entities(&a), "entity")),
                    None => format!("area · {}", plural(entities(&a), "entity")),
                };
                let desc = self.area_description(&a).unwrap_or("").trim().to_string();
                hits.push(Hit {
                    kind: Kind::Area,
                    snippet: truncate(&if desc.is_empty() { what } else { format!("{}: {}", what, desc) }, 140),
                    next: Some(format!("summary(area={})", json!(a))),
                    name: a,
                    score: s,
                    file: "ontology.yaml".into(),
                });
            }
        }
        for fs in self.field_sets.values() {
            let mut s = score_text(&fs.name, 90).max(score_text(&fs.name.replace('_', " "), 85)).max(score_text(&fs.description, 30));
            for pn in fs.properties.keys() {
                s = s.max(score_text(pn, 25));
            }
            if s > 0 {
                let users = self.includers_of(&fs.name).len();
                let what = format!("field set · {} · included by {}", plural(fs.properties.len(), "field"), plural(users, "entity"));
                hits.push(Hit {
                    kind: Kind::FieldSet,
                    name: fs.name.clone(),
                    snippet: truncate(&if fs.description.trim().is_empty() { what } else { format!("{}: {}", what, fs.description.trim()) }, 140),
                    score: s,
                    file: fs.file.clone(),
                    next: Some(format!("describe({})", json!(fs.name))),
                });
            }
        }
        // owners: only when a name written in an owner field or an approval matches, so a search
        // that names nobody costs nothing more
        let mut named: Vec<String> = crate::people::owners(self).into_iter().map(|(_, _, who, _)| who).collect();
        named.extend(crate::people::approvals(self).into_iter().flat_map(|(_, n)| n));
        if named.iter().any(|n| score_text(n, 80) > 0) {
            for p in self.answering() {
                let s = std::iter::once(&p.name).chain(p.also.iter()).map(|n| score_text(n, 80)).max().unwrap_or(0);
                if s == 0 {
                    continue;
                }
                // the calls that list what they own, one per kind of thing
                let calls: Vec<String> = p
                    .owns
                    .iter()
                    .filter(|(_, v)| !v.is_empty())
                    .filter_map(|(k, _)| match *k {
                        crate::people::AREA_OWNER | crate::people::AREA_REVIEWER => Some(format!("list(kind=\"area\", owner={})", json!(p.name))),
                        k => Listed::parse(k).map(|l| format!("list(kind={}, owner={})", json!(l.word()), json!(p.name))),
                    })
                    .chain((!p.approves.is_empty()).then(|| format!("list(kind=\"action\", approver={})", json!(p.name))))
                    .fold(Vec::new(), |mut v, c| {
                        if !v.contains(&c) {
                            v.push(c);
                        }
                        v
                    });
                hits.push(Hit {
                    kind: Kind::Owner,
                    snippet: format!("{} {}", if p.team { "team ·" } else { "person ·" }, p.does_words().unwrap_or_default()),
                    name: p.name.clone(),
                    score: s,
                    file: if self.people.is_some() { crate::people::FILE.to_string() } else { String::new() },
                    next: (!calls.is_empty()).then(|| calls.join(" · ")),
                });
            }
        }
    }

    /// Field hits for the web page's jump list only (`GET /api/search?fields=1`, design system decision 7):
    /// "Order.payment_status" with the field's sentence, or its values when they matched. Kept out of `search`,
    /// so the MCP tool's answer stays exactly as it was.
    pub fn field_hits(&self, query: &str, limit: usize) -> Vec<Json> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let mut out: Vec<(u32, String, Json)> = Vec::new();
        for t in self.types.values() {
            for (pn, spec) in &t.properties {
                let p = spec.normalize();
                let name = pn.to_lowercase();
                let values: Vec<String> = p.values.iter().map(yaml_words).collect();
                let in_values = values.iter().any(|v| v.to_lowercase().contains(&q));
                let score = if name == q {
                    130
                } else if name.contains(&q) {
                    90
                } else if name.replace('_', " ").contains(&q) {
                    85
                } else if in_values {
                    30
                } else if p.description.to_lowercase().contains(&q) {
                    25
                } else {
                    0
                };
                if score == 0 {
                    continue;
                }
                let snippet = if in_values && !p.description.to_lowercase().contains(&q) { values.join(" / ") } else { p.description.clone() };
                let full = format!("{}.{}", t.name, pn);
                out.push((
                    score,
                    full.clone(),
                    json!({ "kind": "field", "name": full, "entity": t.name, "property": pn, "snippet": truncate(&snippet, 140), "score": score, "file": t.file }),
                ));
            }
        }
        // a field's other names (0.4.21): "POC" lands on Client's onboarding_contact, saying what it matched
        for g in self.glossary.iter().filter(|g| g.retired.is_none() && g.means.contains('.')) {
            let term = g.term.to_lowercase();
            let score = if term == q { 125 } else if term.contains(&q) { 80 } else { 0 };
            if score == 0 {
                continue;
            }
            let Some((e, f)) = self.word_field(&g.means) else { continue };
            let full = format!("{}.{}", e, f);
            if out.iter().any(|(sc, n, _)| *n == full && *sc >= score) {
                continue;
            }
            out.retain(|(_, n, _)| *n != full);
            let file = self.types.get(&e).map(|t| t.file.clone()).unwrap_or_default();
            out.push((score, full.clone(), json!({ "kind": "field", "name": full, "entity": e, "property": f, "snippet": format!("also called “{}”", g.term), "score": score, "file": file })));
        }
        out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        out.truncate(limit.max(1));
        out.into_iter().map(|(_, _, j)| j).collect()
    }

    // ---------- describe ----------

    pub fn constraint_brief(&self, c: &Constraint) -> Json {
        let mut j = json!({
            "id": c.id, "name": c.name, "severity": c.severity, "applies_to": c.applies_to,
            "rule": c.rule, "rationale": c.rationale, "iri": self.iri_guardrail(&c.id),
        });
        if self.graded.has_file {
            j["grade"] = json!(self.grade_of(TKind::Guardrail, &c.id).word());
        }
        j
    }

    pub fn describe(&self, name: &str) -> Option<Json> {
        let mut j = self.describe_inner(name)?;
        // the known questions that use an entity (preview `known-questions@1`), said only when there are some
        if j["kind"] == "type" {
            let qs = crate::questions::entity_rows(self, j["name"].as_str().unwrap_or(name));
            if !qs.is_empty() {
                j["questions"] = json!(qs);
            }
        }
        Some(j)
    }

    /// What reads a shared shape, an entity other entities here are kinds of (0.4.33): "12 kinds read this
    /// (GlobexSpendGoogle, GlobexSpendMeta, … 3 shown), and every space built on acme-base. Write here only what is true
    /// of all of them; what is true of only one goes on that kind." `None` for an entity no kind here reads, outside a
    /// space others build on. A private kind is never counted or named; spaces built on its home are named only as
    /// "every space built on X". One entity: `shared_all` for many.
    pub fn shared_words(&self, name: &str) -> Option<String> {
        self.shared_all().remove(name)
    }

    /// `shared_words` of every entity, in one pass over the space (0.4.33 reviews): the kinds by parent, the private
    /// set and the spaces built on this one worked out once.
    pub fn shared_all(&self) -> HashMap<String, String> {
        let set = crate::private::PrivateSet::of(self);
        let mut kinds: HashMap<String, Vec<&str>> = HashMap::new();
        for k in self.types.values().filter(|k| k.retired.is_none() && !k.file.starts_with("uses/") && !set.is_private(crate::private::Kind::Entity, &k.name)) {
            if let Some(p) = k.parent.clone().or_else(|| k.extends_name()) {
                kinds.entry(p).or_default().push(k.name.as_str());
            }
        }
        let built = !crate::compose::built_on(&self.root).is_empty();
        let mut out = HashMap::new();
        for t in self.types.values() {
            let words = match kinds.get_mut(&t.name) {
                Some(ks) if !ks.is_empty() => {
                    ks.sort_unstable();
                    let shown: Vec<&str> = ks.iter().take(3).copied().collect();
                    let list = if ks.len() > 3 { format!("{}, … {} shown", shown.join(", "), shown.len()) } else { shown.join(", ") };
                    let home = match self.layer_of(&t.file) {
                        Some(l) => Some(self.listed_base(&l).strip_prefix("space ").map(str::to_string).unwrap_or_else(|| self.listed_base(&l))),
                        None => built.then(|| self.manifest.name.clone()),
                    };
                    let also = home.map(|h| format!(", and every space built on {}", h)).unwrap_or_default();
                    format!("{} read this ({}){}. Write here only what is true of all of them; what is true of only one goes on that kind.", if ks.len() == 1 { "1 kind".to_string() } else { format!("{} kinds", ks.len()) }, list, also)
                }
                // in a base, the kinds are in the spaces built on it, never named here: it is still read by all of them
                _ if built && self.layer_of(&t.file).is_none() => format!("Every space built on {} reads this. Write here only what is true of all of them; what is true of only one space goes on its own kinds there.", self.manifest.name),
                _ => continue,
            };
            out.insert(t.name.clone(), words);
        }
        out
    }

    fn describe_inner(&self, name: &str) -> Option<Json> {
        let mut j = self.describe_as_written(name)?;
        self.with_extra(&mut j);
        // each decision's facts in words: who reported it, where it was confirmed, when accepted (#67)
        crate::decisions::with_words(&mut j);
        // the files and links that are evidence for it, kept in the user's own storage (0.4.17)
        crate::references::with_references(self, &mut j);
        self.with_review(&mut j);
        self.with_layer(&mut j);
        self.retired_first(name, &mut j);
        Some(j)
    }

    /// A review date in a `describe` answer (preview `review-by@1`, #77): `review_by` as written
    /// and, once it is past, `past_review`, the sentence beside the trust one ("Past its review date
    /// (2026-06-30): look at it again."); on each field and link an entity's answer lists too. A
    /// decision's is in its `words`.
    fn with_review(&self, j: &mut Json) {
        if !crate::review_dates::is_on(self) {
            return;
        }
        let all = crate::review_dates::all(self);
        if all.is_empty() {
            return;
        }
        let find = |kind: &str, name: &str| all.iter().find(|d| d.kind == kind && d.name == name).map(|d| d.date.clone());
        let put = |it: &mut Json, date: String| {
            if let Some(s) = crate::review_dates::sentence(&date) {
                it["past_review"] = json!(s);
            }
            it["review_by"] = json!(date);
        };
        let Some((kind, name)) = described(j) else { return };
        if let Some(date) = find(&kind, &name) {
            put(&mut *j, date);
        }
        if kind == "entity" || kind == "field set" {
            for list in ["properties", "relationships"] {
                let item_kind = if list == "properties" { "field" } else { "link" };
                if let Some(items) = j.get_mut(list).and_then(|x| x.as_array_mut()) {
                    for it in items.iter_mut() {
                        let owner = it["from"].as_str().unwrap_or(&name).to_string();
                        let n = format!("{}.{}", owner, it["name"].as_str().unwrap_or(""));
                        if let Some(date) = find(item_kind, &n) {
                            put(it, date);
                        }
                    }
                }
            }
        }
    }

    /// Where a definition comes from (#75), in a space built on others: `comes_from` with the base's
    /// label or "this space", and "(overrides …)" when this space's replaces a base's. On an entity
    /// a used pack or space defines and this space extends (#71): `added_in` on each field the
    /// extension adds, and `extension` and `extension_words` with the file and what it adds.
    fn with_layer(&self, j: &mut Json) {
        let Some(file) = j.get("file").and_then(|f| f.as_str()).map(str::to_string) else { return };
        if self.used.is_empty() && !file.starts_with("uses/") {
            return;
        }
        let kind = match j["kind"].as_str() {
            Some("type") => "entity",
            Some("relationship") => "link",
            Some("constraint") | Some("guardrail") => "guardrail",
            Some("term") | Some("word") => "word",
            Some("field_set") => "field set",
            Some(k) => k,
            None => "",
        }
        .to_string();
        let name = j["name"].as_str().or_else(|| j["id"].as_str()).or_else(|| j["connection"].as_str()).or_else(|| j["term"].as_str()).unwrap_or("").to_string();
        if let Some(Json::Object(l)) = self.layer_json(&kind, &name, &file) {
            for (k, v) in l {
                if k != "overrides" || j.get("overrides").is_none() {
                    j[k.as_str()] = v;
                }
            }
        }
        if kind != "entity" {
            return;
        }
        let Some(t) = self.types.get(&name) else { return };
        if t.added.is_empty() && t.row_from.is_empty() {
            return;
        }
        if let Some(items) = j.get_mut("properties").and_then(|x| x.as_array_mut()) {
            for it in items.iter_mut() {
                if let Some(f) = it["name"].as_str().and_then(|n| t.added.get(n)) {
                    // this space's file as it is; another layer's in words with its own file
                    let words = match self.layer_of(f) {
                        Some(l) => format!("{} ({})", l, f.splitn(3, '/').nth(2).unwrap_or(f)),
                        None => f.clone(),
                    };
                    it["added_in"] = json!(words);
                }
            }
        }
        if let Some(w) = self.extension_words(t) {
            j["extension"] = json!(t.extension);
            j["extension_words"] = json!(w);
        }
    }

    /// Where one definition comes from (#75), for `describe` and the page: `comes_from` (its base's
    /// label, or "this space", with "(overrides …)" when this space's replaces a base's),
    /// `overrides`, `same_as` when this space's copy says what the base's says (W168), and
    /// `promote_to`, the spaces it may be promoted into (the spaces `uses:` names, without a prefix),
    /// for this space's own. `None` in a space built on nothing. `kind` as overrides name it:
    /// entity, link, guardrail, action, source, word, metric, function, field set.
    pub fn layer_json(&self, kind: &str, name: &str, file: &str) -> Option<Json> {
        if self.used.is_empty() && !file.starts_with("uses/") {
            return None;
        }
        let layer = self.layer_of(file);
        let lower = name.to_lowercase();
        let o = self.overrides.iter().find(|o| o.kind == kind && (o.name == name || (kind == "word" && o.name.split('=').next() == Some(lower.as_str()))));
        let mut notes: Vec<String> = layer.as_deref().and_then(|l| self.through_words(l)).into_iter().collect();
        let mut j = json!({});
        if let Some(o) = o {
            if o.between_bases {
                notes.push(format!("shadows {}", o.from));
                j["shadows"] = json!(o.from);
            } else {
                notes.push(format!("overrides {}", o.from));
                j["overrides"] = json!(o.from);
            }
            // the same, and not kept on purpose in `overrides:` (W168): the page offers Remove my copy
            if o.same && !self.manifest.overrides.iter().any(|n| n.kind.eq_ignore_ascii_case(o.kind) && n.name == o.name) {
                j["same_as"] = json!(o.from);
            }
        }
        let base = layer.clone().unwrap_or_else(|| "this space".to_string());
        let words = if notes.is_empty() { base } else { format!("{} ({})", base, notes.join("; ")) };
        j["comes_from"] = json!(words);
        if layer.is_none() && matches!(kind, "entity" | "word" | "metric" | "action" | "guardrail" | "function") {
            let to: Vec<String> = self.manifest.uses.iter().filter(|u| u.prefix.as_deref().map(|p| p.trim().is_empty()).unwrap_or(true)).filter_map(|u| u.space.as_deref().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect();
            if !to.is_empty() {
                j["promote_to"] = json!(to);
            }
        }
        Some(j)
    }

    /// An extended entity (#71) in one line, as `validate` ends with it: "Project: 5 fields from
    /// pack personal, 1 added here · 2 rows here". `None` for one this space doesn't extend.
    pub fn extension_words(&self, t: &TypeDef) -> Option<String> {
        let here = |f: &String| self.layer_of(f).is_none();
        if !t.extension.as_ref().map(here).unwrap_or(false) {
            return None;
        }
        let added = t.added.values().filter(|f| here(f)).count();
        let rows = t.row_from.iter().filter(|f| here(f)).count();
        let plural = |n: usize, one: &str| format!("{} {}{}", n, one, if n == 1 { "" } else { "s" });
        // what another layer between added (two layers extending one entity), each said apart
        let mut between: IndexMap<String, usize> = IndexMap::new();
        for f in t.added.values().filter(|f| !here(f)) {
            *between.entry(self.layer_of(f).unwrap_or_default()).or_default() += 1;
        }
        let others: String = between.iter().map(|(l, n)| format!(", {} added in {}", n, l)).collect();
        Some(format!("{}: {} from {}{}, {} added here · {} here", t.name, plural(t.properties.len() - t.added.len(), "field"), self.origin_words(&t.file), others, added, plural(rows, "row")))
    }

    /// `extra:` in a `describe` answer (format 5): what a definition says that no check reads,
    /// returned as `extra` on the answer and on each field and link an entity's answer lists.
    /// Answers built from the whole definition carry it already.
    fn with_extra(&self, j: &mut Json) {
        let owned = crate::extra::every_extra(self);
        if owned.is_empty() {
            return;
        }
        let find = |kind: &str, name: &str| owned.iter().find(|o| o.kind == kind && o.name == name).and_then(|o| serde_json::to_value(o.extra).ok());
        let Some((kind, name)) = described(j) else { return };
        let kind = kind.as_str();
        if j.get("extra").map(|x| x.is_null()).unwrap_or(true) {
            if let Some(x) = find(kind, &name) {
                j["extra"] = x;
            }
        }
        if kind == "entity" || kind == "field set" {
            for list in ["properties", "relationships"] {
                let item_kind = if list == "properties" { "field" } else { "link" };
                if let Some(items) = j.get_mut(list).and_then(|x| x.as_array_mut()) {
                    for it in items.iter_mut() {
                        let owner = it["from"].as_str().unwrap_or(&name).to_string();
                        let n = format!("{}.{}", owner, it["name"].as_str().unwrap_or(""));
                        if let Some(x) = find(item_kind, &n) {
                            it["extra"] = x;
                        }
                    }
                }
            }
        }
    }

    /// The retired definition a name (or `Entity.field`, `Entity.link`) is, if it is one.
    pub fn retired_of(&self, name: &str) -> Option<crate::retired::Retiree<'_>> {
        crate::retired::all(self).into_iter().find(|r| r.name == name || r.name.eq_ignore_ascii_case(name))
    }

    /// `describe`'s answer for a retired definition says so first (format 5 spec, D6): `retired`
    /// with its day, successor, reason and the words, ahead of the old definition kept for reading
    /// old reports.
    fn retired_first(&self, name: &str, j: &mut Json) {
        let Some(r) = self.retired_of(name) else { return };
        let Some(o) = j.as_object_mut() else { return };
        let mut out = serde_json::Map::new();
        out.insert("retired".into(), retired_json(r.retired));
        for (k, v) in std::mem::take(o) {
            if k != "retired" {
                out.insert(k, v);
            }
        }
        *o = out;
    }

    fn describe_as_written(&self, name: &str) -> Option<Json> {
        if let Some(f) = self.functions.get(name) {
            let mut j = serde_json::to_value(f).unwrap_or(json!({}));
            j["kind"] = json!("function");
            j["name"] = json!(f.name);
            j["how"] = json!(function_runs_brief(f));
            j["iri"] = json!(self.iri_function(&f.name));
            j["used_by_actions"] = json!(self.actions.values().filter(|a| a.tags.iter().any(|t| t == &format!("does:{}", f.name)) || a.does_steps().map(|s| s.iter().any(|st| st.function == f.name)).unwrap_or(false)).map(|a| a.name.clone()).collect::<Vec<_>>());
            crate::people::describe_owner(self, &mut j, &f.owner);
            return Some(j);
        }
        if let Some(m) = self.metrics.get(name) {
            let mut j = serde_json::to_value(m).unwrap_or(json!({}));
            j["kind"] = json!("metric");
            j["name"] = json!(m.name);
            j["from"] = json!(metric_from(m));
            // the entities it counts and their areas: the metric's page (screen-gaps batch 5, Logic #2)
            j["counts"] = json!(self.entities_of(Listed::Metric, &m.name));
            j["areas"] = json!(self.areas_of(Listed::Metric, &m.name));
            j["iri"] = json!(self.iri_metric(&m.name));
            // on an MCP server (0.4.37), as an entity's binding: how a person connects it, and whether its tool or an
            // argument was missing when an AI last looked
            let mcp_notes = |j: &mut Json, src: &crate::schema::MetricSource| {
                if let Some(c) = crate::mcp_source::connect_block(self, &src.connection) {
                    j["connect"] = c;
                }
                if let Some(n) = crate::mcp_tools::note(self, &src.connection, &src.tool, src.params.keys()) {
                    j["tools_note"] = json!(n);
                }
            };
            if let Some(src) = m.source.as_ref().filter(|_| j["source"].is_object()) {
                mcp_notes(&mut j["source"], src);
            }
            for (i, v) in m.variants.iter().enumerate() {
                if j["variants"][i]["source"].is_object() {
                    mcp_notes(&mut j["variants"][i]["source"], &v.source);
                }
            }
            if let Some(n) = self.metric_kinds_note(m) {
                j["kinds_note"] = json!(n);
            }
            if !m.not_here.is_empty() {
                j["not_here"] = json!(m.not_here);
                j["not_here_words"] = json!(format!("Left out here, by this space's params: the variant{} when {}", if m.not_here.len() == 1 { "" } else { "s" }, m.not_here.join("; when ")));
            }
            if let Some(o) = self.overrides.iter().find(|o| o.kind == "metric" && o.name == m.name) {
                j["overrides"] = json!(o.from);
            }
            if m.file.starts_with("uses/") {
                j["from_base"] = json!(m.file.split('/').nth(1).unwrap_or("").replace('-', " "));
            }
            if self.graded.has_file {
                j["trust"] = self.grade_of(TKind::Metric, &m.name).to_json(TKind::Metric);
            }
            crate::people::describe_owner(self, &mut j, &m.owner);
            return Some(j);
        }
        // a source named exactly this beats an also-called word for an entity (`brs` the source, not
        // the word "BRS" for LoadAuthorisation); an entity of exactly this name still wins
        if let Some(t) = self.type_(name).filter(|t| t.name == name || !self.sources.contains_key(name)) {
            let props: Vec<Json> = t
                .properties
                .iter()
                .map(|(n, p)| {
                    let p = p.normalize();
                    let mut j = json!({ "name": n, "type": p.kind, "description": p.description, "iri": self.iri_field(&t.name, n) });
                    if let Some(from) = t.inherited.get(n) { j["from"] = json!(from); }
                    if let Some(set) = t.from_set.get(n) { j["field_set"] = json!(set); j["from_words"] = json!(format!("from the field set {}", set)); }
                    if p.key { j["key"] = json!(true); }
                    if p.required { j["required"] = json!(true); }
                    if !p.values.is_empty() { j["values"] = serde_json::to_value(&p.values).unwrap_or(Json::Null); }
                    if let Some(u) = &p.unit { j["unit"] = json!(u); }
                    if let Some(sv) = &p.sensitivity { j["sensitivity"] = json!(sv); }
                    if !p.decided.is_empty() { j["decided"] = json!(p.decided); }
                    if let Some(r) = &p.retired { j["retired"] = retired_json(r); }
                    // the field's other names (0.4.21): words that mean `Entity.field`
                    let words: Vec<&str> = self.field_words(&t.name, n).into_iter().map(|g| g.term.as_str()).collect();
                    if !words.is_empty() { j["also_called"] = json!(words); }
                    j
                })
                .collect();
            let outgoing = self.outgoing(&t.name);
            let out: Vec<Json> = outgoing
                .iter()
                .map(|r| {
                    let mut j = json!({ "name": r.name, "to": r.to, "cardinality": r.cardinality, "description": r.description, "iri": self.iri_link(r) });
                    if r.from != t.name { j["from"] = json!(r.from); }
                    if let Some(g) = &r.retired { j["retired"] = retired_json(g); }
                    j
                })
                .collect();
            // a link from the entity to itself (or from a parent to itself) is listed once, with its
            // own links, not again as one that comes in
            let inc: Vec<Json> = self
                .incoming(&t.name)
                .iter()
                .filter(|r| !outgoing.iter().any(|o| std::ptr::eq(*o, **r)))
                .map(|r| {
                    let mut j = json!({ "name": r.name, "from": r.from, "cardinality": r.cardinality, "description": r.description, "iri": self.iri_link(r) });
                    if r.to != t.name { j["ends_at"] = json!(r.to); }
                    j
                })
                .collect();
            let chain = self.ancestors(&t.name);
            let cons: Vec<Json> = self
                .constraints_for(&t.name)
                .iter()
                .map(|c| {
                    let mut j = self.constraint_brief(c);
                    if let Some(a) = chain.iter().find(|a| c.applies_to.eq_ignore_ascii_case(a)) { j["from"] = json!(a); }
                    j
                })
                .collect();
            let acts: Vec<String> = self.actions_involving(&t.name).iter().map(|a| a.name.clone()).collect();
            let on_actions: Vec<Json> = self.rules_on_actions_taking(&t.name).into_iter().map(|(a, ids)| json!({ "action": a, "rules": ids })).collect();
            let (metrics_of, functions_of) = self.used_in(&t.name);
            let mut j = json!({
                "kind": "type",
                "name": t.name,
                "iri": self.iri_type(&t.name),
                "description": t.description,
                "domain": self.domain_of(&t.name),
                "domain_follows": t.domain_follows,
                "key": t.key_property(),
                "properties": props,
                "relationships": out,
                "incoming": inc,
                "constraints": cons,
                "actions": acts,
                "metrics": metrics_of,
                "functions": functions_of,
                "owner": t.owner,
                "tags": t.tags,
                "file": t.file,
            });
            // format 4: who decided it, its waivers, the fields it must never carry, its binding's decisions
            if !t.decided.is_empty() {
                j["decided"] = json!(t.decided);
            }
            if !t.waivers.is_empty() {
                j["waivers"] = json!(t.waivers);
            }
            if !t.forbidden.is_empty() {
                j["forbidden"] = json!(t.forbidden);
            }
            if let Some(o) = self.overrides.iter().find(|o| o.kind == "entity" && o.name == t.name) {
                j["overrides"] = json!(o.from);
            }
            // the rules on its actions, which `constraints` leaves out (they are on the actions)
            if !on_actions.is_empty() {
                j["on_actions"] = json!(on_actions);
                j["on_actions_words"] = json!(self.rules_on_actions_words(&t.name));
            }
            if let Some(p) = &t.parent {
                j["extends"] = json!(p);
                j["is_kind_of"] = json!(self.kind_sentence(t));
                j["rows"] = json!(self.kind_rows_words(t));
            }
            if let Some(w) = &t.where_ {
                j["where"] = serde_json::to_value(w).unwrap_or(Json::Null);
            }
            if !t.includes.is_empty() {
                j["includes"] = serde_json::to_value(&t.includes).unwrap_or(Json::Null);
            }
            let kinds = self.kinds_of(&t.name);
            if !kinds.is_empty() {
                j["kinds"] = json!(kinds.iter().map(|k| json!({ "name": k, "how": self.types.get(k).map(|x| self.kind_how(x)).unwrap_or_default() })).collect::<Vec<_>>());
                j["kinds_words"] = json!(format!("Kinds of {}: {}", t.name, kinds.iter().map(|k| format!("{} ({})", k, self.types.get(k).map(|x| self.kind_how(x)).unwrap_or_default())).collect::<Vec<_>>().join(", ")));
                let separate: Vec<&String> = kinds.iter().filter(|k| self.types.get(*k).map(|x| x.source.is_some()).unwrap_or(false)).collect();
                if !separate.is_empty() && !t.rows_are_kinds() {
                    j["rows_note"] = json!(format!("{}'s rows don't include {}'s own rows: never add the two.", t.name, separate.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(" or ")));
                }
            }
            if let Some(s) = &t.source {
                let kind = self.sources.get(&s.connection).map(|x| x.kind.clone()).unwrap_or_else(|| "unknown".into());
                j["source"] = json!({ "connection": s.connection, "kind": kind, "table": s.table, "key": s.key, "columns": s.columns, "tool": s.tool, "params": s.params });
                if crate::learn::is_from_user(&kind) {
                    j["source"]["readable_here"] = json!(false);
                    j["source"]["hint"] = json!(crate::learn::hint(&t.name, &s.table));
                }
                // on an MCP server (0.4.37): where a person connects it and how they sign in
                if let Some(c) = crate::mcp_source::connect_block(self, &s.connection) {
                    j["source"]["connect"] = c;
                }
                // the server didn't list its tool, or an argument it passes, when an AI last looked (0.4.37)
                if let Some(n) = crate::mcp_tools::note(self, &s.connection, &s.tool, s.params.keys()) {
                    j["source"]["tools_note"] = json!(n);
                }
                if self.graded.has_file {
                    j["source"]["trust"] = self.grade_of(TKind::Binding, &t.name).to_json(TKind::Binding);
                }
                // which rows it keeps and how columns become fields (format 4)
                if !s.filter.is_empty() {
                    j["source"]["filter"] = json!(s.filter);
                    j["source"]["filter_words"] = json!(format!("Only the rows where {}.", crate::data::filter_words(&s.filter)));
                }
                if !s.convert.is_empty() {
                    j["source"]["convert"] = json!(s.convert.iter().map(|(f, c)| (f.clone(), json!(c.words()))).collect::<serde_json::Map<String, Json>>());
                }
            }
            // copies of its rows elsewhere (format 4): the record is `source:`
            if !t.copies.is_empty() {
                j["copies"] = json!(t.copies);
                j["copies_words"] = json!(format!("Copies of its rows: {}. The record ({}) wins when they disagree.", t.copies.iter().map(|c| format!("{}.{}{}", c.connection, if c.table.is_empty() { c.tool.as_str() } else { c.table.as_str() }, c.lag.as_deref().map(|l| format!(", up to {} behind", l)).unwrap_or_default())).collect::<Vec<_>>().join("; "), t.source.as_ref().map(|s| s.connection.clone()).unwrap_or_else(|| "none named".into())));
            }
            if t.rows_are_kinds() {
                j["rows_are_kinds"] = json!(format!("{}'s rows are its kinds' rows, each found by its own key.", t.name));
            }
            // a composite key (format 4): its fields, and how a row's key is written
            if t.composite_key() {
                let ks = t.key_properties();
                j["key_fields"] = json!(ks);
                j["key_words"] = json!(format!("A row's key is its {} joined with `|`, e.g. `{}`.", ks.join(", "), ks.iter().map(|k| format!("<{}>", k)).collect::<Vec<_>>().join("|")));
            }
            if let Some(s) = &t.sample {
                let kind = self.sources.get(&s.connection).map(|x| x.kind.clone()).unwrap_or_else(|| "unknown".into());
                let real = t.source.as_ref().map(|r| r.connection.clone());
                j["sample"] = json!({ "connection": s.connection, "kind": kind, "table": s.table, "key": s.key, "columns": s.columns, "tool": s.tool, "params": s.params,
                    "note": match &real { Some(r) => format!("Sample rows only: instances and validate read these, not {}, where the real rows are.", r), None => "Sample rows only: instances and validate read these.".to_string() } });
            }
            // asked by a glossary word: say what the word means and how well that is backed
            if !t.name.eq_ignore_ascii_case(name) {
                if let Some(g) = self.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name)) {
                    let mut w = json!({ "term": g.term, "means": g.means, "description": g.description });
                    if self.graded.has_file {
                        w["trust"] = self.grade_of(TKind::Term, &g.term).to_json(TKind::Term);
                    }
                    // a word with two meanings says so, as W117 does: this is only the first
                    if let Some(flag) = self.word_flag(g) {
                        w["also_means"] = json!(self.word_also_means(g));
                        w["two_meanings"] = json!(flag);
                    }
                    j["word"] = w;
                }
            }
            if !t.instances.is_empty() {
                j["inline_instances"] = json!(t.instances.len());
            }
            crate::people::describe_owner(self, &mut j, &t.owner);
            return Some(j);
        }
        let rels = self.relationship(name);
        if !rels.is_empty() {
            let items: Vec<Json> = rels
                .iter()
                .map(|r| {
                    let cons: Vec<Json> = self
                        .constraints
                        .values()
                        .filter(|c| c.applies_to.eq_ignore_ascii_case(&r.name) || c.applies_to.eq_ignore_ascii_case(&r.qualified()))
                        .map(|c| self.constraint_brief(c))
                        .collect();
                    let props: Vec<Json> = r.properties.iter().map(|(n, p)| json!({ "name": n, "type": p.kind, "description": p.description })).collect();
                    json!({
                        "kind": "relationship", "name": r.name, "qualified": r.qualified(), "iri": self.iri_link(r),
                        "from": r.from, "to": r.to, "cardinality": r.cardinality,
                        "description": r.description, "properties": props, "constraints": cons,
                        "source": r.source, "file": r.file, "via": r.via, "resolved": r.resolved,
                        "cel_variables": [snake(&r.from), snake(&r.to), "from", "to"],
                    })
                })
                .collect();
            return Some(if items.len() == 1 { items[0].clone() } else { json!({ "kind": "relationships", "matches": items }) });
        }
        if let Some(a) = self.action(name) {
            // every rule its check runs and why (its inputs' entities, parents and links, the
            // kinds their rows may be, what `checks` lists), what it skips and why, and the rules
            // on its inputs' links it leaves out
            let plan = self.plan_json(a);
            let mut j = json!({
                "kind": "action", "name": a.name, "iri": self.iri_action(&a.name), "description": a.description,
                "inputs": a.inputs, "effects": a.effects, "checks": plan["checks"],
                "input_kinds": a.inputs.keys().map(|k| (k.clone(), json!(a.input(k).unwrap_or_default()))).collect::<serde_json::Map<String, Json>>(),
                "requires_approval_from": a.requires_approval_from, "side_effects": a.side_effects,
                "tags": a.tags, "file": a.file,
                "how_to_validate": format!("call validate(action=\"{}\", inputs={{{}}}) with key values or inline records{}", a.name,
                    a.inputs.keys().map(|k| {
                        let sp = a.input(k).unwrap_or_default();
                        let what = match (&sp.value, sp.entities.as_slice()) {
                            (Some(v), _) if v == "enum" => format!("<one of {}>", sp.values.join(" | ")),
                            (Some(v), _) => format!("<{}>", v),
                            (None, [one]) => format!("<{} key>", one),
                            (None, many) => format!("<{} key>", many.join(" or ")),
                        };
                        format!("\"{}\": \"{}\"{}", k, what, if sp.optional { " (optional)" } else { "" })
                    }).collect::<Vec<_>>().join(", "),
                    if a.inputs.values().any(|s| crate::schema::InputSpec::parse(s).is_either()) { "; for an input that takes one of several entities, say which with kinds={\"input\": \"Entity\"} when the row can't tell" } else { "" }),
            });
            if !a.checks.is_empty() {
                j["listed_in_checks"] = json!(a.checks);
            }
            // who approves, as written and in words, who may ask, and the three words agents know (format 5, A7, A8)
            if !a.approvals.is_empty() {
                j["approvals"] = crate::approvals::describe_entries(&a.approvals);
            }
            if !a.may_be_called_by.is_empty() {
                j["may_be_called_by"] = json!(a.may_be_called_by);
            }
            j["agents"] = json!(crate::approvals::agents_words(a));
            if plan["skips"].as_array().map(|v| !v.is_empty()).unwrap_or(false) {
                j["skips"] = plan["skips"].clone();
            }
            if plan["not_run"].as_array().map(|v| !v.is_empty()).unwrap_or(false) {
                j["not_run"] = plan["not_run"].clone();
            }
            // the function that does it (format 4): the contract an agent reads before it calls the
            // tool with its own login; Lorefile never calls it
            if let Ok(steps) = a.does_steps() {
                if !steps.is_empty() {
                    j["does"] = json!(steps.iter().map(|st| {
                        let mut d = json!({ "function": st.function });
                        if !st.when.is_empty() {
                            d["when"] = json!(st.when);
                        }
                        if !st.with.is_empty() {
                            d["with"] = serde_json::to_value(&st.with).unwrap_or(Json::Null);
                        }
                        if let Some(f) = self.functions.get(&st.function) {
                            d["contract"] = json!({ "description": f.description, "inputs": f.inputs, "outputs": f.outputs, "runs": f.runs, "how": function_runs_brief(f), "writes_back": f.writes_back_all(), "auth": f.auth, "caveats": f.caveats });
                            // the values the action doesn't fill: the agent writes them (a subject, a body)
                            let supplies: Vec<&String> = f.inputs.iter().filter(|(n, t)| !st.with.contains_key(*n) && !a.inputs.contains_key(*n) && self.type_(t).is_none()).map(|(n, _)| n).collect();
                            if !supplies.is_empty() {
                                d["agent_supplies"] = json!(supplies);
                            }
                        }
                        d
                    }).collect::<Vec<_>>());
                    j["does_words"] = json!(format!("Lorefile never runs it: once the check passes and approval is given, call {} with your own access", steps.iter().map(|st| if st.when.is_empty() { format!("`{}`", st.function) } else { format!("`{}` when {}", st.function, st.when) }).collect::<Vec<_>>().join(", or ")));
                }
            }
            if !a.decided.is_empty() {
                j["decided"] = json!(a.decided);
            }
            if !a.waivers.is_empty() {
                j["waivers"] = json!(a.waivers);
            }
            return Some(j);
        }
        if let Some(c) = self.constraint(name) {
            let mut j = serde_json::to_value(c).unwrap_or(Json::Null);
            j["kind"] = json!("constraint");
            j["iri"] = json!(self.iri_guardrail(&c.id));
            if self.graded.has_file {
                j["trust"] = self.grade_of(TKind::Guardrail, &c.id).to_json(TKind::Guardrail);
            }
            j["applies_to_kind"] = json!(self.kind_of(&c.applies_to));
            // the names its rule can read: a link's ends by their snake_case names (`team_member`)
            j["can_read"] = json!(crate::validate::rule_names(self, c));
            j["file"] = json!(c.file);
            // the actions whose check runs it (or skips it, with the reason), or none
            let by = self.checked_by(&c.id);
            j["checked_by_words"] = json!(Ontology::checked_by_words(c, &by));
            j["checked_by"] = json!(by);
            crate::people::describe_owner(self, &mut j, &c.owner);
            return Some(j);
        }
        if let Some(s) = self.sources.get(name) {
            // its settings by name only (never a value), what it holds, how much of it is reviewed
            let uses = self.source_uses(s);
            let mut j = crate::sources::describe(self, s);
            j["iri"] = json!(self.iri_source(&s.connection));
            j["used"] = json!(uses.words());
            j["used_by"] = json!(uses.feeds);
            j["sample_for"] = json!(uses.samples);
            j["file"] = json!(s.file);
            // who decided it, as an entity's are said (0.4.22: a flag closed as "right as it is" is a decision here,
            // and the next AI reads its why)
            if !s.decided.is_empty() {
                j["decided"] = json!(s.decided);
            }
            return Some(j);
        }
        if let Some(fs) = self.field_set(name) {
            return Some(self.describe_field_set(fs));
        }
        // a word for a field (0.4.21): its entity's card, that field first, and the word said as the field's
        let lower = name.trim().to_lowercase();
        if let Some((g, (e, f))) = self.glossary.iter().filter(|g| g.term.to_lowercase() == lower && g.means.contains('.')).find_map(|g| self.word_field(&g.means).map(|x| (g, x))) {
            if let Some(mut j) = self.describe(&e) {
                if let Some(props) = j.get_mut("properties").and_then(|p| p.as_array_mut()) {
                    if let Some(i) = props.iter().position(|p| p["name"] == json!(f)) {
                        let first = props.remove(i);
                        props.insert(0, first);
                    }
                }
                let mut words = format!("\"{}\" is a word for the field `{}` of `{}`", g.term, f, e);
                if !g.description.trim().is_empty() {
                    words.push_str(": ");
                    words.push_str(g.description.trim());
                }
                j["word"] = json!({ "term": g.term, "means": g.means, "description": g.description, "field": f, "words": words });
                return Some(j);
            }
        }
        // a word for something that isn't an entity (a metric, a function, an action): what it
        // means, said as the word's (B3a; a word for an entity is found by `type_` above)
        if let Some(g) = self.glossary.iter().find(|g| g.term.to_lowercase() == lower && !g.means.eq_ignore_ascii_case(name.trim())) {
            if let Some(mut j) = self.describe(&g.means) {
                // what the word means, then the glossary's own words for it ("ARR" is a word for
                // metric `stripe_mrr`: MRR times 12.): without them an agent asked for ARR quotes MRR
                let mut words = format!("\"{}\" is a word for {} `{}`", g.term, self.kind_of(&g.means).map(|k| k.word()).unwrap_or("the thing"), g.means);
                if !g.description.trim().is_empty() {
                    words.push_str(": ");
                    words.push_str(g.description.trim());
                }
                j["word"] = json!({ "term": g.term, "means": g.means, "description": g.description, "words": words });
                return Some(j);
            }
        }
        None
    }

    /// What reads a source: what it feeds as the real system (entities bound to it, links whose
    /// edge rows are in it, metrics counted from it, functions that call its server), and the
    /// entities that take only their sample rows from it (format 3 `sample:`), told apart.
    pub fn source_uses(&self, s: &SourceDef) -> SourceUses {
        let here = |c: &str| c == s.connection;
        let mut feeds: Vec<String> = self.types.values().filter(|t| t.source.as_ref().map(|x| here(&x.connection)).unwrap_or(false)).map(|t| t.name.clone()).collect();
        let entities = feeds.len();
        feeds.extend(self.relationships.iter().filter(|r| r.source.as_ref().map(|x| here(&x.connection)).unwrap_or(false)).map(|r| format!("link {}", r.qualified())));
        let links = feeds.len() - entities;
        feeds.extend(self.metrics.values().filter(|m| m.source.as_ref().map(|x| here(&x.connection)).unwrap_or(false) || m.variants.iter().any(|v| here(&v.source.connection))).map(|m| format!("metric {}", m.name)));
        let metrics = feeds.len() - entities - links;
        feeds.extend(
            self.functions
                .values()
                .filter(|f| f.runs.as_ref().map(|r| r.kind == "mcp" && (here(&r.server) || s.server.as_deref() == Some(r.server.as_str()))).unwrap_or(false))
                .map(|f| format!("function {}", f.name)),
        );
        let functions = feeds.len() - entities - links - metrics;
        let samples = self.types.values().filter(|t| t.sample.as_ref().map(|x| here(&x.connection)).unwrap_or(false)).map(|t| t.name.clone()).collect();
        SourceUses { feeds, samples, counts: [entities, links, metrics, functions] }
    }

    /// A field set by name, any case.
    pub fn field_set(&self, name: &str) -> Option<&FieldSet> {
        self.field_sets.get(name).or_else(|| self.field_sets.values().find(|f| f.name.eq_ignore_ascii_case(name)))
    }

    /// The entities that include a field set, in file order.
    pub fn includers_of(&self, set: &str) -> Vec<String> {
        self.types.values().filter(|t| t.includes.iter().any(|i| i.set().eq_ignore_ascii_case(set))).map(|t| t.name.clone()).collect()
    }

    /// `describe` of a field set: its fields and who includes it.
    pub fn describe_field_set(&self, fs: &FieldSet) -> Json {
        let props: Vec<Json> = fs.properties.iter().map(|(n, p)| {
            let p = p.normalize();
            let mut j = json!({ "name": n, "type": p.kind, "description": p.description });
            if p.required { j["required"] = json!(true); }
            if !p.values.is_empty() { j["values"] = serde_json::to_value(&p.values).unwrap_or(Json::Null); }
            if let Some(u) = &p.unit { j["unit"] = json!(u); }
            j
        }).collect();
        json!({
            "kind": "field_set", "name": fs.name, "description": fs.description, "properties": props,
            "included_by": self.includers_of(&fs.name), "file": fs.file,
            "how": "An entity includes it with `includes: [name]` or `includes: [{ set: name, prefix: … }]`; its fields are copied onto the entity. A field set has no rows, links or guardrails of its own.",
        })
    }

    pub fn describe_markdown(&self, name: &str) -> Option<String> {
        let md = self.describe_markdown_as_written(name)?;
        // past its review date (preview `review-by@1`, #77): said right under the title
        let mut md = match self.describe(name).and_then(|j| j["past_review"].as_str().map(str::to_string)) {
            Some(s) => match md.split_once('\n') {
                Some((title, rest)) => format!("{}\n{}\n{}", title, s, rest),
                None => format!("{}\n{}\n", md, s),
            },
            None => md,
        };
        // where it comes from, in a space built on others (#75), and what this space adds (#71)
        if let Some(j) = self.describe(name) {
            if let Some(w) = j["comes_from"].as_str() {
                md.push_str(&format!("\nComes from: {}\n", w));
            }
            if let Some(w) = j["extension_words"].as_str() {
                md.push_str(&format!("Added here ({}): {}\n", j["extension"].as_str().unwrap_or(""), w));
            }
            // the files and links that are evidence for it (0.4.17), kept in the user's own storage
            if let Some(refs) = j["references"].as_array().filter(|r| !r.is_empty()) {
                md.push_str("\nReferences (kept in your storage, not in Lorefile; open them with your own tools):\n");
                for r in refs.iter().take(20) {
                    let at = r["link"].as_str().or(r["ref"].as_str()).unwrap_or("");
                    md.push_str(&format!("- {} in {}: {}{}\n", r["name"].as_str().unwrap_or(""), r["store_words"].as_str().unwrap_or(""), at, r["by"].as_str().filter(|b| !b.is_empty()).map(|b| format!(" (by {})", b)).unwrap_or_default()));
                }
                if refs.len() > 20 {
                    md.push_str(&format!("- … {} more: describe(name) as JSON lists them all\n", refs.len() - 20));
                }
            }
        }
        // a retired definition says so first, then the old definition, for reading old reports
        Some(match self.retired_of(name) {
            Some(r) => format!("{}\n(the old definition follows, for reading old reports)\n\n{}", crate::retired::describe_lines(r.retired).join("\n"), md),
            None => md,
        })
    }

    fn describe_markdown_as_written(&self, name: &str) -> Option<String> {
        if let Some(f) = self.functions.get(name) {
            let io = |m: &IndexMap<String, String>| m.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ");
            let mut md = format!("# {} (function)\n\n{}\n\nInputs: {}\nOutputs: {}\nHow: {}\n", f.name, f.description.trim(), io(&f.inputs), io(&f.outputs), function_runs_brief(f));
            for w in f.writes_back_all() {
                md.push_str(&format!("Writes back: {} → {}{}\n", w.entity, w.connection, if w.table.is_empty() { String::new() } else { format!(".{}", w.table) }));
            }
            if let Some(a) = &f.auth {
                md.push_str(&format!("Auth: {}\n", a));
            }
            if !f.may_be_called_by.is_empty() {
                md.push_str(&format!("May be called by: {}\n", f.may_be_called_by.join(", ")));
            }
            if !f.owner.is_empty() {
                md.push_str(&format!("Owner: {}\n", f.owner));
            }
            if !f.caveats.is_empty() {
                md.push_str(&format!("Caveats: {}\n", f.caveats.trim()));
            }
            return Some(md);
        }
        if let Some(m) = self.metrics.get(name) {
            let mut md = format!("# {} (metric{})\n\n{}\n\n", m.name, if m.grain.is_empty() { String::new() } else { format!(", per {}", m.grain.words()) }, m.description.trim());
            md.push_str(&format!("From: {}\n", metric_from(m)));
            if let Some(n) = self.metric_kinds_note(m) {
                md.push_str(&format!("Kinds: {}\n", n));
            }
            // the metric as structure (format 4): what an agent must pin before it adds a number up
            if let Some(t) = &m.time {
                md.push_str(&format!("Booked on: `{}`{}{}\n", t.field, t.of.as_deref().map(|o| format!(" of {}", o)).unwrap_or_default(), t.zone.as_deref().map(|z| format!(", in {}", z)).unwrap_or_default()));
            }
            if let Grain::Spec(g) = &m.grain {
                if !g.table.is_empty() {
                    md.push_str(&format!("One row of its table: {}\n", g.table.join(" × ")));
                }
            }
            if !m.must_fix.is_empty() {
                md.push_str(&format!("Pin before you add it up: {} (one value each, or the rows are counted several times)\n", m.must_fix.join(", ")));
            }
            if let Some(w) = &m.window {
                md.push_str(&format!("Window: `{}`{}{}{}\n", w.param, if w.values.is_empty() { String::new() } else { format!(", one of {}", w.values.iter().map(yaml_words).collect::<Vec<_>>().join(", ")) }, w.default.as_ref().map(|d| format!(", default {}", yaml_words(d))).unwrap_or_default(), w.anchor.as_deref().map(|a| format!(", counted {} {}", w.direction.as_deref().unwrap_or("from"), a)).unwrap_or_default()));
            }
            if let Some(u) = &m.unit {
                md.push_str(&format!("Unit: {}\n", u.words()));
            }
            if let Some(d) = &m.derived {
                md.push_str(&format!("Derived: {} of {}\n", d.op, d.from.join(", ")));
            }
            if !m.combines.is_empty() {
                md.push_str(&format!("Combines on purpose: {} (see Decided)\n", m.combines.iter().map(|b| b.word()).collect::<Vec<_>>().join(" + ")));
            }
            if let Some(b) = Self::basis_words(m) {
                md.push_str(&format!("Basis: {}\n", b));
            }
            if self.graded.has_file {
                let st = self.grade_of(TKind::Metric, &m.name);
                md.push_str(&format!("Trust: {}{}\n", st.word(), st.say(TKind::Metric).map(|s| format!(". {}", s)).unwrap_or_default()));
            }
            if let Some(sql) = &m.sql {
                md.push_str(&format!("\n```sql\n{}\n```\n", sql.trim()));
            }
            if !m.owner.is_empty() {
                md.push_str(&format!("Owner: {}\n", m.owner));
            }
            if !m.caveats.is_empty() {
                md.push_str(&format!("Caveats: {}\n", m.caveats.trim()));
            }
            return Some(md);
        }
        let j = self.describe(name)?;
        // a word for a metric, a function or an action: that one's page, said as the word's
        if let (Some(means), Some(words)) = (j.pointer("/word/means").and_then(|x| x.as_str()), j.pointer("/word/words").and_then(|x| x.as_str())) {
            if !means.eq_ignore_ascii_case(name.trim()) {
                if let Some(md) = self.describe_markdown(means) {
                    // the sentence ends once: the word's description may bring its own full stop
                    let stop = if words.ends_with(['.', '!', '?']) { "" } else { "." };
                    return Some(format!("{}{}\n\n{}", words, stop, md));
                }
            }
        }
        let mut md = String::new();
        match j["kind"].as_str().unwrap_or("") {
            "type" => {
                md.push_str(&format!("# {} (type)\n\nIRI: {}\n\n{}\n\n", j["name"].as_str().unwrap_or(""), j["iri"].as_str().unwrap_or(""), j["description"].as_str().unwrap_or("")));
                if let Some(d) = j["domain"].as_str() { md.push_str(&format!("Domain: {}\n\n", d)); }
                if let Some(k) = j["is_kind_of"].as_str() { md.push_str(&format!("**{}**\n\n", k)); }
                if let Some(r) = j["rows"].as_str() { md.push_str(&format!("**Rows:** {}\n\n", r)); }
                if let Some(k) = j["kinds_words"].as_str() { md.push_str(&format!("{}{}\n\n", k, j["rows_note"].as_str().map(|n| format!(". {}", n)).unwrap_or_default())); }
                md.push_str("## Properties\n\n| name | type | description |\n|---|---|---|\n");
                for p in j["properties"].as_array().unwrap_or(&vec![]) {
                    let mut t = p["type"].as_str().unwrap_or("").to_string();
                    if p["key"].as_bool().unwrap_or(false) { t.push_str(" (key)"); }
                    if let Some(v) = p["values"].as_array() { t.push_str(&format!(" {}", serde_json::to_string(v).unwrap_or_default())); }
                    if let Some(f) = p["from"].as_str() { t.push_str(&format!(" (from {})", f)); }
                    if let Some(f) = p["field_set"].as_str() { t.push_str(&format!(" (from the field set {})", f)); }
                    if let Some(a) = p["added_in"].as_str() {
                        if a.starts_with("pack ") || a.starts_with("space ") { t.push_str(&format!(" (added in {})", a.split(" (").next().unwrap_or(a))); } else { t.push_str(" (added here)"); }
                    }
                    md.push_str(&format!("| {} | {} | {} |\n", p["name"].as_str().unwrap_or(""), t, p["description"].as_str().unwrap_or("")));
                }
                md.push_str("\n## Relationships\n\n");
                for r in j["relationships"].as_array().unwrap_or(&vec![]) {
                    md.push_str(&format!("- {} ─{}→ {} ({}) {}\n", j["name"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""), r["to"].as_str().unwrap_or(""), r["cardinality"].as_str().unwrap_or(""), r["description"].as_str().unwrap_or("")));
                }
                for r in j["incoming"].as_array().unwrap_or(&vec![]) {
                    md.push_str(&format!("- {} ─{}→ {} ({}) {}\n", r["from"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""), j["name"].as_str().unwrap_or(""), r["cardinality"].as_str().unwrap_or(""), r["description"].as_str().unwrap_or("")));
                }
                md.push_str("\n## Rules\n\n");
                for c in j["constraints"].as_array().unwrap_or(&vec![]) {
                    md.push_str(&format!("- **{}** [{}] {} — `{}`\n", c["id"].as_str().unwrap_or(""), c["severity"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""), c["rule"].as_str().unwrap_or("")));
                }
                if let Some(w) = j["on_actions_words"].as_str() {
                    md.push_str(&format!("\n{}\n", w));
                }
                if let Some(acts) = j["actions"].as_array() {
                    if !acts.is_empty() {
                        md.push_str(&format!("\n## Actions\n\n{}\n", acts.iter().map(|a| format!("- {}", a.as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")));
                    }
                }
                for (key, head) in [("metrics", "Metrics that count it"), ("functions", "Functions that use it")] {
                    if let Some(v) = j[key].as_array().filter(|v| !v.is_empty()) {
                        md.push_str(&format!("\n## {}\n\n{}\n", head, v.iter().map(|a| format!("- {}", a.as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")));
                    }
                }
                if j.get("source").is_some() && !j["source"].is_null() {
                    let s = &j["source"];
                    md.push_str(&format!("\n## Data\n\nconnection `{}` ({}) · table `{}` · key `{}`\n", s["connection"].as_str().unwrap_or(""), s["kind"].as_str().unwrap_or(""), s["table"].as_str().unwrap_or(""), s["key"].as_str().unwrap_or("")));
                }
                if let Some(s) = j.get("sample").filter(|s| !s.is_null()) {
                    md.push_str(&format!("\nSample rows: connection `{}` ({}) · table `{}`. {}\n", s["connection"].as_str().unwrap_or(""), s["kind"].as_str().unwrap_or(""), s["table"].as_str().unwrap_or(""), s["note"].as_str().unwrap_or("")));
                }
            }
            _ => {
                md.push_str(&format!("```json\n{}\n```\n", serde_json::to_string_pretty(&j).unwrap_or_default()));
            }
        }
        Some(md)
    }

    // ---------- summary ----------

    /// Compact Markdown of the whole ontology, meant for a system prompt.
    pub fn summary_markdown(&self) -> String {
        self.summary_of(None, &WHOLE).0
    }

    /// The summary of the whole space (no scope: the text above, unchanged) or of one area
    /// (`summary(area=…)`), and how many bytes and items each part came to, so an area that
    /// does not fit can be narrowed part by part.
    fn summary_of(&self, scope: Option<&Scope>, caps: &Caps) -> (String, Parts) {
        let st = self.stats();
        let mut parts: Parts = [(0, 0); 8];
        let mut md = String::new();
        let inside = |t: &str| scope.map(|s| s.entities.contains(t)).unwrap_or(true);
        // what is in scope: everything, or what touches one of the area's entities; a retired
        // definition is left out and counted at the end (format 5 spec, D6)
        let retired_count = crate::retired::all(self).iter().filter(|r| !matches!(r.what, crate::retired::What::Field | crate::retired::What::Link)).filter(|r| scope.is_none() || inside(&r.subject)).count();
        let types: Vec<&TypeDef> = self.types.values().filter(|t| inside(&t.name) && t.retired.is_none()).collect();
        let guards: Vec<&Constraint> = match scope {
            None => self.constraints.values().collect(),
            Some(s) => self.constraints.values().filter(|c| self.guard_entities(c).iter().any(|e| s.entities.contains(e))).collect(),
        };
        let actions: Vec<&ActionDef> = match scope {
            None => self.actions.values().filter(|a| a.retired.is_none()).collect(),
            Some(_) => self.actions.values().filter(|a| a.retired.is_none() && a.input_entities().iter().any(|(_, t)| inside(t))).collect(),
        };
        let metrics: Vec<&MetricDef> = match scope {
            None => self.metrics.values().filter(|m| m.retired.is_none()).collect(),
            Some(_) => self.metrics.values().filter(|m| m.retired.is_none() && crate::plane::metric_entities(m, self).iter().any(|e| inside(e))).collect(),
        };
        let functions: Vec<&FunctionDef> = match scope {
            None => self.functions.values().filter(|f| f.retired.is_none()).collect(),
            Some(_) => self.functions.values().filter(|f| f.retired.is_none() && (f.inputs.values().chain(f.outputs.values()).any(|t| inside(t)) || f.writes_back_all().iter().any(|w| inside(&w.entity)))).collect(),
        };
        let words: Vec<&GlossaryTerm> = match scope {
            None => self.glossary.iter().filter(|g| g.retired.is_none()).collect(),
            Some(_) => self.glossary.iter().filter(|g| g.retired.is_none() && self.type_(&g.means).map(|t| inside(&t.name)).unwrap_or(false)).collect(),
        };
        let fed_by = |s: &SourceDef| -> Vec<String> {
            let mut used: Vec<String> = types.iter().filter(|t| t.source.as_ref().map(|x| x.connection == s.connection).unwrap_or(false)).map(|t| t.name.clone()).collect();
            used.extend(metrics.iter().filter(|m| m.source.as_ref().map(|x| x.connection == s.connection).unwrap_or(false) || m.variants.iter().any(|v| v.source.connection == s.connection)).map(|m| format!("metric {}", m.name)));
            used.extend(functions.iter().filter(|f| f.runs.as_ref().map(|r| r.kind == "mcp" && (r.server == s.connection || Some(r.server.as_str()) == s.server.as_deref())).unwrap_or(false)).map(|f| format!("function {}", f.name)));
            used
        };
        // a place for files (`holds: references`, 0.4.17) holds no rows: it has its own section below
        let sources: Vec<&SourceDef> = match scope {
            None => self.sources.values().filter(|s| s.retired.is_none() && !crate::references::is_store(s)).collect(),
            Some(_) => self.sources.values().filter(|s| s.retired.is_none() && !fed_by(s).is_empty()).collect(),
        };
        // in an area's summary, where the rest of a part is: the whole summary says what it always said
        let rest = |kind: &str, extra: &str, offset: usize| -> String {
            let area = scope.map(|s| s.area.as_str()).unwrap_or("");
            format!("list(kind=\"{}\", area={}{}, offset={})", kind, json!(area), extra, offset)
        };

        match scope {
            None => {
                md.push_str(&format!("# {} — ontology summary\n\n", self.manifest.name));
                if !self.manifest.description.is_empty() {
                    md.push_str(&format!("{}\n\n", self.manifest.description.trim()));
                }
                // a place for files (0.4.17) holds no rows: counted on its own
                let places = self.sources.values().filter(|s| crate::references::is_store(s)).count();
                md.push_str(&format!(
                    "{} types · {} relationships · {} rules · {} actions · {} data sources{}\n\n",
                    st.types, st.relationships, st.constraints, st.actions, st.sources - places,
                    match places { 0 => String::new(), 1 => " · 1 place for files".to_string(), n => format!(" · {} places for files", n) }
                ));
            }
            Some(s) => {
                md.push_str(&format!("# {} — {}\n\n", self.manifest.name, s.area));
                if let Some(d) = self.manifest.domains.iter().find(|d| d.name.eq_ignore_ascii_case(&s.area)).filter(|d| !d.description.trim().is_empty()) {
                    md.push_str(&format!("{}\n\n", d.description.trim()));
                }
                md.push_str(&format!("One area of the ontology: {} of its {} entities. `summary` with no area gives the map of every area.\n\n", types.len(), st.types));
                let links = types.iter().map(|t| self.idx.from.get(&t.name).map(|v| v.len()).unwrap_or(0)).sum::<usize>();
                md.push_str(&format!("{} types · {} relationships · {} rules · {} actions · {} data sources\n\n", types.len(), links, guards.len(), actions.len(), sources.len()));
                if !s.said.is_empty() {
                    md.push_str(&format!("{}\n", s.said));
                }
            }
        }
        md.push_str("Use `describe(name)` for full detail, `constraints_for(name)` for rules, `validate(action, inputs)` before acting, `where_is(type)` to find the data.\n\n");
        // the previews the space turns on: keys that may change before the next breaking version (3a)
        if !self.previews_on.is_empty() {
            md.push_str(&format!("Previews on: {} (features being tried out; they may change before Lorefile {}).\n\n", crate::preview::render(&self.previews_on).join(", "), crate::preview::next_breaking()));
        }
        md.push_str(&format!("IRIs: each name below is `{}<Name>` unless an IRI follows it.\n\n", self.iris.namespace));
        if self.graded.has_file {
            md.push_str(&format!("{}\n\n", self.graded.line()));
        }
        // review dates past (preview `review-by@1`, #77): one line beside the Trust line, and each
        // past item's own line marked; an area's summary names only what is in the area
        let past = if crate::review_dates::is_on(self) { crate::review_dates::past(self) } else { Vec::new() };
        let past = match scope {
            Some(_) if !past.is_empty() => {
                let mut tops: HashSet<(&'static str, String)> = HashSet::new();
                tops.extend(types.iter().map(|t| ("entity", t.name.clone())));
                tops.extend(guards.iter().map(|c| ("guardrail", c.id.clone())));
                tops.extend(actions.iter().map(|a| ("action", a.name.clone())));
                tops.extend(metrics.iter().map(|m| ("metric", m.name.clone())));
                tops.extend(functions.iter().map(|f| ("function", f.name.clone())));
                tops.extend(words.iter().map(|g| ("word", g.term.clone())));
                crate::review_dates::within(&past, &tops)
            }
            _ => past,
        };
        if let Some(line) = crate::review_dates::line(&past, 5) {
            md.push_str(&format!("{}\n\n", line));
        }
        let past_mark = |k: &str, n: &str| -> &'static str { if crate::review_dates::of(&past, k, n).is_empty() { "" } else { " [PAST REVIEW]" } };
        if scope.is_none() {
            if let Some(line) = crate::people::owners_line(self) {
                md.push_str(&format!("{}\n\n", line));
            }
        }
        let mark = |k: TKind, n: &str| -> Option<String> { if self.graded.has_file { self.grade_of(k, n).mark() } else { None } };

        // types grouped by domain
        let mut by_domain: IndexMap<String, Vec<&TypeDef>> = IndexMap::new();
        // each area, its sub-areas right after it (with none, exactly the `domains:` names)
        for a in self.area_names() {
            by_domain.entry(a).or_default();
        }
        for t in &types {
            let d = self.domain_of(&t.name).unwrap_or_else(|| "Other".into());
            by_domain.entry(d).or_default().push(t);
        }
        md.push_str("## Types\n\n");
        if types.iter().any(|t| t.parent.is_some()) {
            md.push_str("A kind's numbers are part of, or beside, its parent's: never add a parent's number and a kind's number. Ask the user when a total seems to need both.\n\n");
        }
        let headed = match scope {
            None => by_domain.len() > 1,
            Some(_) => by_domain.values().filter(|v| !v.is_empty()).count() > 1,
        };
        let (start, mut shown) = (md.len(), 0);
        for (domain, list) in &by_domain {
            if list.is_empty() {
                continue;
            }
            if shown >= caps[TYPES] {
                break;
            }
            if headed {
                md.push_str(&format!("### {}\n", domain));
            }
            for t in list.iter().take(caps[TYPES] - shown) {
                let rels: Vec<String> = self.idx.from.get(&t.name).into_iter().flatten().map(|&i| &self.relationships[i]).map(|r| format!("─{}→ {}", r.name, r.to)).collect();
                let kind = t.parent.as_ref().map(|p| format!(" — a kind of {}; {} own field{}; {}", p, t.own_properties().count(), if t.own_properties().count() == 1 { "" } else { "s" }, self.kind_how(t))).unwrap_or_default();
                let own = if self.iris.declared.contains_key(&Key::Entity(t.name.clone())) { format!(" ({})", self.iris.compact(&self.iri_type(&t.name))) } else { String::new() };
                let mut data = mark(TKind::Binding, &t.name).map(|m| format!(" [data binding {}]", m)).unwrap_or_default();
                // an agent reading only the summary still knows where the rows come from
                if t.source.as_ref().and_then(|b| self.sources.get(&b.connection)).map(|s| crate::learn::is_from_user(&s.kind)).unwrap_or(false) {
                    data.push_str(" [file from the user]");
                }
                md.push_str(&format!(
                    "- **{}**{}{}{}{}: {}{}\n",
                    t.name,
                    kind,
                    own,
                    data,
                    past_mark("entity", &t.name),
                    truncate(&t.description, 160),
                    if rels.is_empty() { String::new() } else { format!(" [{}]", rels.join(", ")) }
                ));
                shown += 1;
            }
            md.push('\n');
        }
        if shown < types.len() {
            md.push_str(&format!("- … {} more entities: {}\n\n", types.len() - shown, rest("entity", "", shown)));
        }
        parts[TYPES] = (md.len() - start, shown);

        md.push_str("## Rules\n\n");
        let mut blocks: Vec<&Constraint> = guards.iter().copied().filter(|c| c.severity == Severity::Block).collect();
        let warns = guards.iter().filter(|c| c.severity == Severity::Warn).count();
        let infos = guards.iter().filter(|c| c.severity == Severity::Info).count();
        md.push_str(&format!("{} blocking · {} warnings · {} informational\n\n", blocks.len(), warns, infos));
        blocks.sort_by(|a, b| a.id.cmp(&b.id));
        let start = md.len();
        for c in blocks.iter().take(caps[BLOCKS]) {
            let m = mark(TKind::Guardrail, &c.id).map(|m| format!(" [{}]", if m.starts_with("UNVERIFIED") { "UNVERIFIED".to_string() } else { m })).unwrap_or_default();
            md.push_str(&format!("- **{}** ({}){}{}: {} — `{}`\n", c.id, c.applies_to, m, past_mark("guardrail", &c.id), c.name, c.rule));
        }
        parts[BLOCKS] = (md.len() - start, blocks.len().min(caps[BLOCKS]));
        // a rule an agent wrote (or a person imported) that is not blocking is still named, so it is
        // never read as policy
        let unverified: Vec<&String> = if self.graded.has_file { guards.iter().filter(|c| c.severity != Severity::Block && self.grade_of(TKind::Guardrail, &c.id).grade == Some(Grade::Proposed)).map(|c| &c.id).collect() } else { vec![] };
        if !unverified.is_empty() {
            let start = md.len();
            let named = unverified.len().min(caps[UNVERIFIED]);
            let tail = if named < unverified.len() { format!(" … {} in all: list(kind=\"guardrail\", area={}, grade=\"proposed\")", unverified.len(), json!(scope.map(|s| s.area.as_str()).unwrap_or(""))) } else { String::new() };
            let wrote = self.graded.authors(unverified.iter().map(|id| (TKind::Guardrail, id.as_str()))).wrote();
            md.push_str(&format!("- UNVERIFIED warnings and notes ({} them, nobody has reviewed them): {}{}\n", wrote, unverified[..named].iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "), tail));
            parts[UNVERIFIED] = (md.len() - start, named);
        }
        if blocks.len() > caps[BLOCKS] {
            match scope {
                None => md.push_str(&format!("- … {} more blocking rules; use `constraints_for`\n", blocks.len() - caps[BLOCKS])),
                Some(_) => md.push_str(&format!("- … {} more blocking rules: {}\n", blocks.len() - caps[BLOCKS], rest("guardrail", ", severity=\"block\"", caps[BLOCKS]))),
            }
        }
        md.push('\n');

        if !actions.is_empty() {
            md.push_str("## Actions (what agents may do)\n\n");
            let start = md.len();
            for a in actions.iter().take(caps[ACTIONS]) {
                let inputs: Vec<String> = a.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect();
                md.push_str(&format!(
                    "- **{}**({}){}: {}{}\n",
                    a.name,
                    inputs.join(", "),
                    past_mark("action", &a.name),
                    truncate(&a.description, 140),
                    { let w = crate::approvals::summary_words(a); if w.is_empty() { String::new() } else { format!(" Approval: {}.", w) } }
                ));
            }
            parts[ACTIONS] = (md.len() - start, actions.len().min(caps[ACTIONS]));
            if actions.len() > caps[ACTIONS] {
                md.push_str(&format!("- … {} more actions: {}\n", actions.len() - caps[ACTIONS], rest("action", "", caps[ACTIONS])));
            }
            md.push('\n');
        }

        if !sources.is_empty() {
            md.push_str("## Data sources\n\n");
            let start = md.len();
            for s in sources.iter().take(caps[SOURCES]) {
                let mut used = fed_by(s);
                if scope.is_some() && used.len() > 12 {
                    let more = used.len() - 12;
                    used.truncate(12);
                    used.push(format!("and {} more", more));
                }
                // a website says which account and how many pages (0.3.6, #10); every other source as it was
                let site = crate::site::read(s).map(|site| crate::site::summary_tail(&site)).unwrap_or_default();
                md.push_str(&format!("- **{}** ({}): {}{}\n", s.connection, s.kind, if used.is_empty() { truncate(&s.description, 100) } else { used.join(", ") }, site));
            }
            parts[SOURCES] = (md.len() - start, sources.len().min(caps[SOURCES]));
            if sources.len() > caps[SOURCES] {
                md.push_str(&format!("- … {} more data sources: {}\n", sources.len() - caps[SOURCES], rest("source", "", caps[SOURCES])));
            }
            md.push('\n');
        }
        // where reference files live (0.4.17): the user's own storage, never Lorefile
        if scope.is_none() {
            md.push_str(&crate::references::summary_section(self));
        }

        if !metrics.is_empty() {
            md.push_str("## Metrics (what counts, and where it comes from)\n\n");
            let start = md.len();
            for m in metrics.iter().take(caps[METRICS]) {
                let tags: Vec<String> = Self::basis_words(m).into_iter().chain(mark(TKind::Metric, &m.name)).chain((!past_mark("metric", &m.name).is_empty()).then(|| "PAST REVIEW".to_string())).collect();
                md.push_str(&format!(
                    "- **{}**{}{}: {} — {}{}\n",
                    m.name,
                    if m.grain.is_empty() { String::new() } else { format!(" (per {})", m.grain.words()) },
                    if tags.is_empty() { String::new() } else { format!(" [{}]", tags.join(" · ")) },
                    truncate(&m.description, 120),
                    metric_from(m),
                    if m.owner.is_empty() { String::new() } else { format!(" · owner {}", m.owner) }
                ));
            }
            parts[METRICS] = (md.len() - start, metrics.len().min(caps[METRICS]));
            if scope.is_some() && metrics.len() > caps[METRICS] {
                md.push_str(&format!("- … {} more metrics: {}\n", metrics.len() - caps[METRICS], rest("metric", "", caps[METRICS])));
            }
            md.push('\n');
        }

        if !functions.is_empty() {
            md.push_str("## Functions (what agents can run, and where)\n\n");
            let start = md.len();
            for f in functions.iter().take(caps[FUNCTIONS]) {
                let io = |m: &IndexMap<String, String>| m.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ");
                md.push_str(&format!("- **{}**({}) → {}{}: {} — {}\n", f.name, io(&f.inputs), io(&f.outputs), past_mark("function", &f.name), truncate(&f.description, 110), function_runs_brief(f)));
            }
            parts[FUNCTIONS] = (md.len() - start, functions.len().min(caps[FUNCTIONS]));
            if scope.is_some() && functions.len() > caps[FUNCTIONS] {
                md.push_str(&format!("- … {} more functions: {}\n", functions.len() - caps[FUNCTIONS], rest("function", "", caps[FUNCTIONS])));
            }
            md.push('\n');
        }

        if !words.is_empty() {
            md.push_str("## Glossary\n\n");
            let start = md.len();
            for g in words.iter().take(caps[WORDS]) {
                let m = mark(TKind::Term, &g.term).map(|_| " [UNVERIFIED]".to_string()).unwrap_or_default();
                md.push_str(&format!("- \"{}\" means **{}**{}{}\n", g.term, g.means, m, past_mark("word", &g.term)));
            }
            parts[WORDS] = (md.len() - start, words.len().min(caps[WORDS]));
            if scope.is_some() && words.len() > caps[WORDS] {
                md.push_str(&format!("- … {} more words: {}\n", words.len() - caps[WORDS], rest("word", "", caps[WORDS])));
            }
            md.push('\n');
        }
        if retired_count > 0 {
            md.push_str(&format!("{} retired, not shown: `describe` says what replaced each.\n", retired_count));
        }
        (md, parts)
    }

    // ---------- size (readiness spec, Part 4) ----------

    /// A space with more than `LARGE` entities: `summary` is a map, `search` breaks ties by importance.
    pub fn is_large(&self) -> bool {
        self.types.len() > LARGE
    }

    /// How many links start or end at this entity: its own, not its parents'. What "most
    /// linked" and "importance" mean in the map, `search`, `describe` and `neighbors`.
    pub fn link_count(&self, name: &str) -> usize {
        self.idx.from.get(name).map(|v| v.len()).unwrap_or(0) + self.idx.to.get(name).map(|v| v.len()).unwrap_or(0)
    }

    /// The area an entity is in, "Other" when it has none (as `summary` groups them).
    pub fn area_word(&self, entity: &str) -> String {
        self.domain_of(entity).unwrap_or_else(|| "Other".into())
    }

    /// Every area with its entities, in the order ontology.yaml lists them, then any an entity
    /// names that ontology.yaml does not, then "Other". Areas with no entities are left out.
    pub fn area_groups(&self) -> IndexMap<String, Vec<&TypeDef>> {
        let mut by: IndexMap<String, Vec<&TypeDef>> = IndexMap::new();
        for a in self.area_names() {
            by.entry(a).or_default();
        }
        for t in self.types.values() {
            by.entry(self.area_word(&t.name)).or_default().push(t);
        }
        by.retain(|_, v| !v.is_empty());
        by
    }

    /// An area's name as the space writes it, from what an agent typed: an area, or the top of
    /// sub-areas written `Top / Sub` ("Airside" holds "Airside / Stands"). Else the nearest names.
    pub fn find_area(&self, wanted: &str) -> Result<String, String> {
        self.resolve_area(wanted).map_err(|near| format!("No area named '{}'. Nearest: {}. `list(kind=\"area\")` lists every area.", wanted.trim(), near.join(", ")))
    }

    /// `find_area` without the words: the area's name as the space writes it, or the nearest names.
    pub fn resolve_area(&self, wanted: &str) -> Result<String, Vec<String>> {
        let wanted = wanted.trim();
        let mut names: Vec<String> = self.area_names();
        for a in self.area_groups().keys() {
            if !names.contains(a) {
                names.push(a.clone());
            }
        }
        if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(wanted)) {
            return Ok(n.clone());
        }
        if let Some(n) = names.iter().find(|n| !wanted.is_empty() && in_area(n, wanted)) {
            return Ok(n.split(" / ").next().unwrap_or(n).to_string());
        }
        let tops: Vec<String> = names.iter().map(|n| n.split(" / ").next().unwrap_or(n).to_string()).collect();
        Err(nearest(wanted, names.iter().chain(tops.iter()).map(|s| s.as_str()), 8))
    }

    /// Every area ontology.yaml names, in its order, each top area followed by its sub-areas as
    /// `Top / Sub` paths. With no sub-areas, exactly the `domains:` names.
    pub fn area_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.manifest.domains {
            out.push(d.name.clone());
            for a in &d.areas {
                out.push(area_path(&d.name, &a.name));
            }
        }
        out
    }

    /// The words ontology.yaml has for an area or a sub-area (by its path).
    pub fn area_description(&self, area: &str) -> Option<&str> {
        let (top, sub) = split_area(area);
        let d = self.manifest.domains.iter().find(|d| d.name == top)?;
        match sub {
            None => Some(d.description.as_str()),
            Some(sub) => d.areas.iter().find(|a| a.name == sub).map(|a| a.description.as_str()),
        }
    }

    /// The entities a guardrail is about: what it applies to, the entity a link it applies to
    /// starts at, or the entities an action it applies to takes.
    pub fn guard_entities(&self, c: &Constraint) -> Vec<String> {
        if let Some(t) = self.type_(&c.applies_to) {
            return vec![t.name.clone()];
        }
        let mut out: Vec<String> = Vec::new();
        for r in self.relationship(&c.applies_to) {
            if !out.contains(&r.from) {
                out.push(r.from.clone());
            }
        }
        if out.is_empty() {
            if let Some(a) = self.action(&c.applies_to) {
                for t in a.entities_taken().into_iter().filter(|t| self.types.contains_key(t)) {
                    if !out.contains(&t) {
                        out.push(t);
                    }
                }
            }
        }
        out
    }

    /// The entities a thing is about, for its area: an entity itself, the start of a link, what a
    /// guardrail applies to, an action's inputs, what a metric counts, a function's inputs and
    /// outputs, what a source holds, what a word means. Where the page's layers count a thing.
    pub fn entities_of(&self, kind: Listed, name: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |t: &str| {
            if self.types.contains_key(t) && !out.iter().any(|o| o == t) {
                out.push(t.to_string());
            }
        };
        match kind {
            Listed::Entity => add(name),
            Listed::Link => self.relationship(name).iter().for_each(|r| add(&r.from)),
            Listed::Guardrail => {
                if let Some(c) = self.constraint(name) {
                    self.guard_entities(c).iter().for_each(|t| add(t));
                }
            }
            Listed::Action => {
                if let Some(a) = self.action(name) {
                    a.entities_taken().iter().for_each(|t| add(t));
                }
            }
            Listed::Metric => {
                if let Some(m) = self.metrics.get(name) {
                    crate::plane::metric_entities(m, self).iter().for_each(|t| add(t));
                }
            }
            Listed::Function => {
                if let Some(f) = self.functions.get(name) {
                    f.inputs.values().chain(f.outputs.values()).for_each(|t| add(t));
                    for w in f.writes_back_all() {
                        add(&w.entity);
                    }
                }
            }
            Listed::Source => {
                for t in self.types.values().filter(|t| t.source.as_ref().map(|s| s.connection == name).unwrap_or(false)) {
                    add(&t.name);
                }
            }
            Listed::Word => {
                if let Some(t) = self.word_entry(name).or_else(|| self.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name))).and_then(|g| self.type_(&g.means)) {
                    add(&t.name);
                }
            }
            Listed::Area => {}
        }
        out
    }

    /// The areas a thing is in (see `entities_of`); an area is in itself.
    pub fn areas_of(&self, kind: Listed, name: &str) -> Vec<String> {
        if kind == Listed::Area {
            return vec![name.to_string()];
        }
        let mut out: Vec<String> = Vec::new();
        for t in self.entities_of(kind, name) {
            let a = self.area_word(&t);
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out
    }

    /// Per area: how many entities, guardrails and actions it holds (a guardrail or action about
    /// entities in two areas counts in both).
    pub fn area_counts(&self) -> HashMap<String, [usize; 3]> {
        let mut out: HashMap<String, [usize; 3]> = HashMap::new();
        for t in self.types.values() {
            out.entry(self.area_word(&t.name)).or_default()[0] += 1;
        }
        let mut each = |list: Vec<String>, i: usize| {
            let mut areas: Vec<String> = list.iter().map(|t| self.area_word(t)).collect();
            areas.sort();
            areas.dedup();
            for a in areas {
                out.entry(a).or_default()[i] += 1;
            }
        };
        for c in self.constraints.values() {
            each(self.guard_entities(c), 1);
        }
        for a in self.actions.values() {
            each(a.entities_taken().into_iter().filter(|t| self.types.contains_key(t)).collect(), 2);
        }
        out
    }

    /// The `n` most linked entities among these, most first (ties: by name).
    fn most_linked<'t>(&self, list: &[&'t TypeDef], n: usize) -> Vec<&'t TypeDef> {
        let mut v: Vec<&TypeDef> = list.to_vec();
        v.sort_by(|a, b| self.link_count(&b.name).cmp(&self.link_count(&a.name)).then(a.name.cmp(&b.name)));
        v.truncate(n);
        v
    }

    /// `summary` in a large space (decision 4): a map of at most `budget` bytes. Counts, the
    /// areas with their most linked entities, where to start, and the calls that go deeper.
    pub fn summary_map(&self, budget: usize) -> String {
        let groups = self.area_groups();
        let counts = self.area_counts();
        let st = self.stats();
        // areas written `Top / Sub` are shown under their top area
        let mut tops: IndexMap<String, Vec<String>> = IndexMap::new();
        for a in groups.keys() {
            tops.entry(a.split(" / ").next().unwrap_or(a).to_string()).or_default().push(a.clone());
        }
        let subs: usize = tops.values().filter(|v| v.len() > 1 || v.iter().any(|a| a.contains(" / "))).map(|v| v.len()).sum();
        let mut head = format!("# {} — ontology map\n\n", self.manifest.name);
        if !self.manifest.description.trim().is_empty() {
            head.push_str(&format!("{}\n\n", truncate(&self.manifest.description, 300)));
        }
        head.push_str(&format!(
            "{} · {} · {} · {} · {} · {} · {} · {}\n\n",
            plural(st.types, "entity"),
            plural(st.relationships, "link"),
            plural(st.constraints, "guardrail"),
            plural(st.actions, "action"),
            plural(st.metrics, "metric"),
            plural(st.functions, "function"),
            // a place for files (0.4.17) holds no rows: it is named under Start here instead
            plural(st.sources - self.sources.values().filter(|s| crate::references::is_store(s)).count(), "data source"),
            plural(st.glossary_terms, "word")
        ));
        if self.graded.has_file {
            head.push_str(&format!("{}\n\n", self.graded.line()));
        }
        // review dates past (preview `review-by@1`, #77), beside the Trust line as in the full form
        if crate::review_dates::is_on(self) {
            if let Some(line) = crate::review_dates::line(&crate::review_dates::past(self), 5) {
                head.push_str(&format!("{}\n\n", line));
            }
        }
        head.push_str(&format!("This space has {}, too many to list in one answer, so `summary` is a map. Follow its pointers: each is a call.\n\n", plural(st.types, "entity")));
        let area_head = if subs > 0 { format!("## Areas ({}, with {} sub-areas)\n", grouped(tops.len()), grouped(subs)) } else { format!("## Areas ({})\n", grouped(tops.len())) };

        let mut tail = String::from("\n## Start here\n");
        let all: Vec<&TypeDef> = self.types.values().collect();
        let top: Vec<String> = self.most_linked(&all, 20).iter().map(|t| format!("{} ({})", t.name, plural(self.link_count(&t.name), "link"))).collect();
        tail.push_str(&format!("- The {} most linked entities: {}\n", top.len(), top.join(", ")));
        let block = self.constraints.values().filter(|c| c.severity == Severity::Block).count();
        let warn = self.constraints.values().filter(|c| c.severity == Severity::Warn).count();
        tail.push_str(&format!("- Guardrails: {} blocking · {} · {} informational. The blocking ones in one area: list(kind=\"guardrail\", severity=\"block\", area=\"…\")\n", grouped(block), plural(warn, "warning"), grouped(st.constraints - block - warn)));
        if self.graded.has_file {
            let proposed = self.constraints.keys().filter(|id| self.grade_of(TKind::Guardrail, id).grade == Some(Grade::Proposed)).count();
            if proposed > 0 {
                let wrote = self.graded.authors(self.constraints.keys().map(|id| (TKind::Guardrail, id.as_str()))).wrote();
                tail.push_str(&format!("- Not yet reviewed by a person: {} {} (say \"unverified\" when you rely on one): list(kind=\"guardrail\", grade=\"proposed\", area=\"…\")\n", plural(proposed, "guardrail"), wrote));
            }
        }
        let kinds = self.types.values().filter(|t| t.parent.is_some()).count();
        if kinds > 0 {
            tail.push_str(&format!("- {} are kinds of another (`extends`): a kind's numbers are part of, or beside, its parent's; never add a parent's number and a kind's number.\n", plural(kinds, "entity")));
        }
        // where reference files live (0.4.17), as one line in the map
        let places = crate::references::stores(self);
        if !places.is_empty() {
            let d = crate::references::default_store(self).map(|s| s.connection);
            let names: Vec<String> = places.iter().take(5).map(|s| format!("{} ({}{})", s.connection, crate::references::kind_words(&s.kind), if d.as_deref() == Some(s.connection.as_str()) { ", default" } else { "" })).collect();
            tail.push_str(&format!("- Where your files live: {}{}. Screenshots, emails and call notes stay there; Lorefile keeps only links. where_is(file=\"…\") says how to save one.\n", names.join(", "), if places.len() > 5 { format!(" and {} more", places.len() - 5) } else { String::new() }));
        }
        tail.push_str("\n## How to go deeper\n");
        tail.push_str("- summary(area=\"…\"): one area in full, as a small space's summary reads; a top area with many sub-areas lists them.\n");
        tail.push_str("- search(query, kind?, area?, offset?): find by words; kind is entity, link, guardrail, action, metric, function, source or word.\n");
        tail.push_str("- list(kind, area?, owner?, grade?, severity?, about?, q?, offset?): every item of one kind, 50 a page; `about` names an entity. list(kind=\"area\") gives each area's owner, reviewer and how much of it a person accepted; list(kind=\"action\", approver=\"…\") what someone approves.\n");
        tail.push_str("- describe(name, offset?) · neighbors(name, depth?, area?, link?, offset?) · constraints_for(name) · validate(action, inputs) before acting · where_is(type) for the rows.\n");
        tail.push_str("- No answer is longer than about 6,000 tokens. One that stops early ends with \"Next:\" and the exact call for the rest.\n");

        // each top area's review, when the space keeps grades: "0 of 412 accepted" (screen-gaps batch 4)
        let review: HashMap<String, crate::areas::Row> = if self.graded.has_file { crate::areas::board(self, &[]).into_iter().map(|r| (r.area.clone(), r)).collect() } else { HashMap::new() };
        let line = |top: &str, areas: &[String], names: usize| -> String {
            let (mut e, mut g) = (0, 0);
            for a in areas {
                let c = counts.get(a).copied().unwrap_or_default();
                e += c[0];
                g += c[1];
            }
            let members: Vec<&TypeDef> = areas.iter().flat_map(|a| groups.get(a).into_iter().flatten().copied()).collect();
            let sub = if areas.len() > 1 || areas.iter().any(|a| a.contains(" / ")) { format!(" in {} sub-areas", areas.len()) } else { String::new() };
            let mut l = format!("- **{}** ({}{}, {})", top, plural(e, "entity"), sub, plural(g, "guardrail"));
            if let Some(r) = review.get(top).filter(|r| r.total() > 0) {
                l.push_str(&format!(" · {} of {} accepted", grouped(r.done()), grouped(r.total())));
            }
            if names > 0 {
                let best: Vec<&str> = self.most_linked(&members, names).iter().map(|t| t.name.as_str()).collect();
                l.push_str(&format!(": {}{}", best.join(", "), if members.len() > best.len() { ", …" } else { "" }));
            }
            l.push_str(&format!(" → summary(area={})\n", json!(top)));
            l
        };
        let room = budget.saturating_sub(head.len() + area_head.len() + tail.len());
        // as many of each area's most linked entities as fit, the same number for every area
        for names in [6, 5, 4, 3, 2, 1, 0] {
            let body: String = tops.iter().map(|(t, a)| line(t, a, names)).collect();
            if body.len() <= room {
                return format!("{}{}{}{}", head, area_head, body, tail);
            }
        }
        // still too many areas: the first ones, and where the rest are
        let mut body = String::new();
        let mut shown = 0;
        for (t, a) in &tops {
            let l = line(t, a, 0);
            if body.len() + l.len() + 80 > room {
                break;
            }
            body.push_str(&l);
            shown += 1;
        }
        body.push_str(&format!("- … {} more areas: list(kind=\"area\", offset={})\n", grouped(tops.len() - shown), shown));
        format!("{}{}{}{}", head, area_head, body, tail)
    }

    /// `summary(area=…)`: the summary of one area, in at most `budget` bytes. A top area with
    /// sub-areas that does not fit becomes a map of its sub-areas; any other is narrowed part by
    /// part, each part saying where the rest is.
    pub fn summary_area(&self, area: &str, budget: usize) -> Result<String, String> {
        let area = self.find_area(area)?;
        let groups = self.area_groups();
        let members: Vec<&String> = groups.keys().filter(|a| in_area(a, &area)).collect();
        let entities: HashSet<String> = members.iter().flat_map(|a| groups[*a].iter().map(|t| t.name.clone())).collect();
        let said = self.area_said(&area);
        let scope = Scope { area: area.clone(), entities, said };
        let mut caps = WHOLE;
        caps[ACTIONS] = 60;
        caps[SOURCES] = 40;
        caps[UNVERIFIED] = 40;
        let (md, parts) = self.summary_of(Some(&scope), &caps);
        if md.len() <= budget {
            return Ok(md);
        }
        if members.len() > 1 {
            return Ok(self.sub_area_map(&area, &members, budget));
        }
        let (mut md, mut parts) = (md, parts);
        for _ in 0..40 {
            // narrow the biggest part that still shows more than one item; the entities count at a
            // third of their size, so the other parts give way first
            let Some(i) = (0..parts.len()).filter(|&i| parts[i].1 > 1).max_by_key(|&i| if i == TYPES { parts[i].0 / 3 } else { parts[i].0 }) else { break };
            let (bytes, shown) = parts[i];
            // about as many items as the excess takes, and never more than half at once
            let drop = (md.len() - budget) / (bytes / shown).max(1) + 2;
            caps[i] = shown.saturating_sub(drop).max(shown / 2).max(1);
            (md, parts) = self.summary_of(Some(&scope), &caps);
            if md.len() <= budget {
                return Ok(md);
            }
        }
        Ok(cut_lines(&md, budget, &format!("list(kind=\"entity\", area={})", json!(area))))
    }

    /// Who answers for an area and how far its review has come, for `summary(area=…)`: "Who
    /// answers for it: owner … · reviewer …." and "Review of Baggage: 0 of 412 accepted · …",
    /// each on its line, when the space says them (stewards) or keeps grades.
    fn area_said(&self, area: &str) -> String {
        let mut said = String::new();
        if let Some(w) = crate::areas::stewards(self, area).words() {
            said.push_str(&format!("Who answers for it: {}.\n", w));
        }
        if self.graded.has_file {
            if let Some(r) = crate::areas::row(self, area, &crate::proposals::activity(&self.root, 2000)) {
                said.push_str(&format!("Review of {}: {}. Only a person accepts an area, in the web page (Accept this area).\n", area, r.words()));
            }
        }
        said
    }

    /// A top area too big for one answer: its sub-areas, each with its most linked entities.
    fn sub_area_map(&self, area: &str, members: &[&String], budget: usize) -> String {
        let groups = self.area_groups();
        let counts = self.area_counts();
        let all: Vec<&TypeDef> = members.iter().flat_map(|a| groups[*a].iter().copied()).collect();
        let (mut g, mut a) = (0, 0);
        for m in members {
            let c = counts.get(*m).copied().unwrap_or_default();
            g += c[1];
            a += c[2];
        }
        let mut head = format!("# {} — {} (an area with {} sub-areas)\n\n", self.manifest.name, area, members.len());
        if let Some(d) = self.manifest.domains.iter().find(|d| d.name.eq_ignore_ascii_case(area)).filter(|d| !d.description.trim().is_empty()) {
            head.push_str(&format!("{}\n\n", d.description.trim()));
        }
        head.push_str(&format!("{} · {} · {} in this area. In full it is longer than one answer, so here are its sub-areas.\n\n", plural(all.len(), "entity"), plural(g, "guardrail"), plural(a, "action")));
        let said = self.area_said(area);
        if !said.is_empty() {
            head.push_str(&format!("{}\n", said));
        }
        head.push_str("## Sub-areas\n");
        let best: Vec<String> = self.most_linked(&all, 10).iter().map(|t| format!("{} ({})", t.name, plural(self.link_count(&t.name), "link"))).collect();
        let tail = format!(
            "\n## Start here\n- The most linked entities here: {}\n- Blocking guardrails here: list(kind=\"guardrail\", severity=\"block\", area={})\n- Every entity here, 50 a page: list(kind=\"entity\", area={})\n",
            best.join(", "),
            json!(area),
            json!(area)
        );
        let room = budget.saturating_sub(head.len() + tail.len());
        let review: HashMap<String, crate::areas::Row> = if self.graded.has_file { crate::areas::board(self, &[]).into_iter().map(|r| (r.area.clone(), r)).collect() } else { HashMap::new() };
        let line = |sub: &String, names: usize| -> String {
            let c = counts.get(sub).copied().unwrap_or_default();
            let list: Vec<&TypeDef> = groups[sub].to_vec();
            let mut l = format!("- **{}** ({}, {})", sub, plural(c[0], "entity"), plural(c[1], "guardrail"));
            if let Some(r) = review.get(sub.as_str()).filter(|r| r.total() > 0) {
                l.push_str(&format!(" · {} of {} accepted", grouped(r.done()), grouped(r.total())));
            }
            if names > 0 {
                let best: Vec<&str> = self.most_linked(&list, names).iter().map(|t| t.name.as_str()).collect();
                l.push_str(&format!(": {}{}", best.join(", "), if list.len() > best.len() { ", …" } else { "" }));
            }
            l.push_str(&format!(" → summary(area={})\n", json!(sub)));
            l
        };
        for names in [8, 6, 4, 3, 2, 1, 0] {
            let body: String = members.iter().map(|s| line(s, names)).collect();
            if body.len() <= room {
                return format!("{}{}{}", head, body, tail);
            }
        }
        cut_lines(&format!("{}{}{}", head, members.iter().map(|s| line(s, 0)).collect::<String>(), tail), budget, &format!("list(kind=\"area\", area={})", json!(area)))
    }

    // ---------- list (readiness spec, Part 4) ----------

    /// The names of every `kind` the filter lets through, in the order of the files (areas: as
    /// `area_groups`). What `list` pages through, and what a page's lists can narrow the same way.
    /// A filter that cannot apply to the kind (a grade on links) is an error that says what it applies to.
    pub fn select(&self, kind: Listed, f: &Filter) -> Result<Vec<String>, String> {
        let m = self.matcher(f)?;
        m.applies_to(kind)?;
        // what `about` reaches: the entity and its parents' neighbours, links, guardrails and actions
        let near: Option<HashSet<String>> = match &m.about {
            None => None,
            Some(_) if kind == Listed::Area => return Err("about applies to every kind but areas".into()),
            Some(e) => {
                let chain = self.self_and_ancestors(e);
                Some(match kind {
                    Listed::Entity => self.links_touching(&chain).iter().map(|r| if chain.contains(&r.from) { r.to.clone() } else { r.from.clone() }).filter(|o| o != e).collect(),
                    Listed::Link => self.links_touching(&chain).iter().map(|r| r.qualified()).collect(),
                    Listed::Guardrail => self.constraints_for(e).iter().map(|c| c.id.clone()).collect(),
                    Listed::Action => self.actions_involving(e).iter().map(|a| a.name.clone()).collect(),
                    _ => self.names_of(kind).into_iter().filter(|n| self.entities_of(kind, n).contains(e)).collect(),
                })
            }
        };
        // a coverage list: the entities no rule is on, the actions that check nothing, the rules no action runs
        let covered: Option<HashSet<String>> = m.coverage.map(|c| self.coverage(c).into_iter().collect());
        let mut names: Vec<String> = self.names_of(kind).into_iter().filter(|n| near.as_ref().map(|s| s.contains(n)).unwrap_or(true) && covered.as_ref().map(|s| s.contains(n)).unwrap_or(true) && self.passes(&m, kind, n)).collect();
        // a retired definition comes last (format 5 spec, D6); `list_lines` marks it
        let tags = self.retired_tags();
        if !tags.is_empty() {
            names.sort_by_key(|n| retired_tag(&tags, n).is_some());
        }
        Ok(names)
    }

    /// Every name of one kind, in the order of the files (links as `From.name`, areas as `area_groups`).
    fn names_of(&self, kind: Listed) -> Vec<String> {
        match kind {
            Listed::Entity => self.types.keys().cloned().collect(),
            Listed::Link => self.relationships.iter().map(|r| r.qualified()).collect(),
            Listed::Guardrail => self.constraints.keys().cloned().collect(),
            Listed::Action => self.actions.keys().cloned().collect(),
            Listed::Metric => self.metrics.keys().cloned().collect(),
            Listed::Function => self.functions.keys().cloned().collect(),
            Listed::Source => self.sources.keys().cloned().collect(),
            Listed::Word => {
                // one row per meaning (0.3.0 review, O4): a word written twice with one meaning is one row
                let mut seen: HashSet<String> = HashSet::new();
                self.word_keys().into_iter().filter(|k| seen.insert(k.clone())).collect()
            }
            Listed::Area => self.area_groups().keys().cloned().collect(),
        }
    }

    /// Every glossary entry's name in the word list, in the glossary's order: the word, or for a
    /// word written with two meanings `word=Meaning` (as W117 names its sides), so each meaning is
    /// its own row on the Words screen and in `list(kind="word")`, and never the first meaning twice.
    pub fn word_keys(&self) -> Vec<String> {
        let mut meanings: HashMap<String, HashSet<&str>> = HashMap::new();
        for g in &self.glossary {
            meanings.entry(g.term.to_ascii_lowercase()).or_default().insert(g.means.as_str());
        }
        self.glossary.iter().map(|g| if meanings.get(&g.term.to_ascii_lowercase()).map(|m| m.len() > 1).unwrap_or(false) { format!("{}={}", g.term, g.means) } else { g.term.clone() }).collect()
    }

    /// The glossary entry a word list name stands for: a `word=Meaning` name, or a word (its first
    /// meaning, as `describe` reads it).
    pub fn word_entry(&self, key: &str) -> Option<&crate::schema::GlossaryTerm> {
        if let Some((term, means)) = key.rsplit_once('=') {
            if let Some(g) = self.glossary.iter().find(|g| g.term == term && g.means == means) {
                return Some(g);
            }
        }
        self.glossary.iter().find(|g| g.term == key)
    }

    /// What else a word means, as W117 counts it: the other meanings of the same word (case
    /// ignored), less any a person said is different on purpose, unchanged since. The Words
    /// screen and `list(kind="word")` flag a word that has one.
    pub fn word_also_means(&self, g: &crate::schema::GlossaryTerm) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for h in self.glossary.iter().filter(|h| h.term.eq_ignore_ascii_case(&g.term) && h.means != g.means) {
            if !out.contains(&h.means) && !crate::validate::quiet_pair(self, &format!("term:{}={}", g.term, g.means), &format!("term:{}={}", h.term, h.means)) {
                out.push(h.means.clone());
            }
        }
        out
    }

    /// The flag on a word with two meanings, in W117's words: "\"cart\" means both Order and Cart:
    /// agents will pick one at random." None for a word with one.
    pub fn word_flag(&self, g: &crate::schema::GlossaryTerm) -> Option<String> {
        let also = self.word_also_means(g);
        if also.is_empty() {
            return None;
        }
        let mut all = vec![g.means.clone()];
        all.extend(also);
        let list = match all.len() {
            2 => format!("{} and {}", all[0], all[1]),
            _ => format!("{} and {}", all[..all.len() - 1].join(", "), all[all.len() - 1]),
        };
        Some(format!("\"{}\" means both {}: agents will pick one at random (W117)", g.term, list))
    }

    /// A filter checked once: the area and the entity resolved to their names, the words read.
    pub fn matcher(&self, f: &Filter) -> Result<Matcher, String> {
        let some = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        // `none`: what is tied to no entity, so in no area (a metric a tool or a model gives), when
        // no area is called that (screen-gaps batch 5)
        let mut no_area = false;
        let area = match some(&f.area) {
            Some(a) if matches!(a.to_lowercase().as_str(), "none" | "no area" | "(none)" | "in no area") && self.resolve_area(&a).is_err() => {
                no_area = true;
                None
            }
            Some(a) => Some(self.find_area(&a)?),
            None => None,
        };
        let about = match some(&f.about) {
            Some(a) => match self.type_(&a) {
                Some(t) => Some(t.name.clone()),
                None => return Err(format!("No entity named '{}'. Nearest: {}", a, nearest(&a, self.types.keys().map(|k| k.as_str()), 8).join(", "))),
            },
            None => None,
        };
        // one grade, several with commas, or "not_accepted": proposed or ungraded (nobody accepted it yet)
        let grade = match some(&f.grade).map(|g| g.to_ascii_lowercase()) {
            Some(g) => {
                let mut out: Vec<String> = Vec::new();
                for w in g.split([',', '|']).map(str::trim).filter(|w| !w.is_empty()) {
                    let words: &[&str] = match w {
                        "unverified" => &["proposed"],
                        "not_accepted" | "not accepted" | "not yet accepted" | "unaccepted" => &["proposed", "ungraded"],
                        "accepted" | "proposed" | "checked" | "ungraded" => std::slice::from_ref(&w),
                        _ => return Err(format!("grade is one of accepted, proposed (or unverified), checked, ungraded, or not_accepted (proposed or ungraded); not '{}'", w)),
                    };
                    for x in words {
                        if !out.iter().any(|o| o == x) {
                            out.push(x.to_string());
                        }
                    }
                }
                (!out.is_empty()).then_some(out)
            }
            None => None,
        };
        // an entity and every kind of it, at any depth
        let kind_of = match some(&f.kind_of) {
            Some(a) => match self.type_(&a) {
                Some(t) => {
                    let mut fam: HashSet<String> = self.all_kinds_of(&t.name).into_iter().collect();
                    fam.insert(t.name.clone());
                    Some(fam)
                }
                None => return Err(format!("kind_of: no entity named '{}'. Nearest: {}", a, nearest(&a, self.types.keys().map(|k| k.as_str()), 8).join(", "))),
            },
            None => None,
        };
        let severity = match some(&f.severity).map(|s| s.to_ascii_lowercase()) {
            Some(s) if ["block", "warn", "info"].contains(&s.as_str()) => Some(s),
            Some(s) => return Err(format!("severity is block, warn or info; not '{}'", s)),
            None => None,
        };
        let coverage = match some(&f.coverage) {
            Some(c) => Some(crate::reach::Coverage::parse(&c).ok_or_else(|| format!("coverage is {}; not '{}'", crate::reach::Coverage::WORDS, c))?),
            None => None,
        };
        // one basis or several with commas; "modeled" is "modelled"; "none" is a metric that says none
        let basis = match some(&f.basis).map(|b| b.to_ascii_lowercase()) {
            Some(b) => {
                let mut out: Vec<String> = Vec::new();
                for w in b.split([',', '|']).map(str::trim).filter(|w| !w.is_empty()) {
                    let w = match w {
                        "modeled" => "modelled",
                        "none" | "not said" | "unsaid" | "missing" => "none",
                        other => match crate::schema::Basis::parse(other) {
                            Some(b) => b.word(),
                            None => return Err(format!("basis is one of {}, or none (not said); not '{}'", crate::schema::Basis::words(), w)),
                        },
                    };
                    if !out.iter().any(|o| o == w) {
                        out.push(w.to_string());
                    }
                }
                (!out.is_empty()).then_some(out)
            }
            None => None,
        };
        Ok(Matcher {
            area,
            no_area,
            about,
            grade,
            severity,
            owner: some(&f.owner).map(|o| o.to_lowercase()),
            q: some(&f.q).map(|q| q.to_lowercase()),
            kind_of,
            coverage,
            approver: some(&f.approver).map(|o| o.to_lowercase()),
            basis,
            grain: some(&f.grain).map(|g| g.to_lowercase()),
        })
    }

    /// Whether one thing passes a filter's area, owner, grade, severity and words (not `about`,
    /// which `select` works out for a whole kind at once). A filter a kind cannot have (a
    /// severity on an entity) lets nothing of that kind through.
    pub fn passes(&self, m: &Matcher, kind: Listed, name: &str) -> bool {
        if let Some(a) = &m.area {
            if !self.areas_of(kind, name).iter().any(|x| in_area(x, a)) {
                return false;
            }
        }
        if m.no_area && !self.areas_of(kind, name).is_empty() {
            return false;
        }
        if let Some(g) = &m.grade {
            // a word is graded by the word, every meaning counted
            let graded = if kind == Listed::Word { self.word_entry(name).map(|e| e.term.as_str()).unwrap_or(name) } else { name };
            match grade_kind(kind) {
                Some(k) if g.iter().any(|w| self.grade_of(k, graded).word() == w) => {}
                _ => return false,
            }
        }
        if let Some(fam) = &m.kind_of {
            if kind == Listed::Area || !self.entities_of(kind, name).iter().any(|e| fam.contains(e)) {
                return false;
            }
        }
        if let Some(s) = &m.severity {
            match self.constraint(name).filter(|_| kind == Listed::Guardrail) {
                Some(c) if c.severity.to_string() == *s => {}
                _ => return false,
            }
        }
        if let Some(o) = &m.owner {
            let owner = match kind {
                Listed::Entity => self.types.get(name).map(|t| t.owner.clone()),
                Listed::Guardrail => self.constraint(name).map(|c| c.owner.clone()),
                Listed::Metric => self.metrics.get(name).map(|x| x.owner.clone()),
                Listed::Function => self.functions.get(name).map(|x| x.owner.clone()),
                Listed::Source => self.sources.get(name).map(|x| x.owner.clone().unwrap_or_default()),
                // an area's owner or its reviewer, its own or (a sub-area's) its area's
                Listed::Area => {
                    let st = crate::areas::stewards(self, name);
                    Some([st.owner, st.reviewer].into_iter().flatten().map(|s| s.name).collect::<Vec<_>>().join("\n"))
                }
                _ => None,
            };
            if !owner.map(|w| w.to_lowercase().contains(o.as_str())).unwrap_or(false) {
                return false;
            }
        }
        if let Some(o) = &m.approver {
            let names = self.action(name).filter(|_| kind == Listed::Action).map(crate::people::action_approvers).unwrap_or_default();
            if !names.iter().any(|n| n.to_lowercase().contains(o.as_str())) {
                return false;
            }
        }
        if m.basis.is_some() || m.grain.is_some() {
            let Some(x) = self.metrics.get(name).filter(|_| kind == Listed::Metric) else { return false };
            if let Some(want) = &m.basis {
                let has = Self::bases_of(x);
                if !want.iter().any(|w| if w == "none" { has.is_empty() } else { has.contains(&w.as_str()) }) {
                    return false;
                }
            }
            if let Some(g) = &m.grain {
                if x.grain.words().to_lowercase() != *g {
                    return false;
                }
            }
        }
        if let Some(q) = &m.q {
            // each text as the caller reads it (`seen`)
            let text = match kind {
                Listed::Entity => self.types.get(name).map(|t| self.seen_joined(&[&t.name, &t.description])),
                Listed::Link => self.relationship(name).first().map(|r| self.seen_joined(&[&r.qualified(), &r.to, &r.description])),
                Listed::Guardrail => self.constraint(name).map(|c| self.seen_joined(&[&c.id, &c.name, &c.applies_to, &c.description, &c.rule, &c.rationale])),
                Listed::Action => self.action(name).map(|a| self.seen_joined(&[&a.name, &a.description])),
                Listed::Metric => self.metrics.get(name).map(|x| self.seen_joined(&[&x.name, &x.description])),
                Listed::Function => self.functions.get(name).map(|x| self.seen_joined(&[&x.name, &x.description])),
                Listed::Source => self.sources.get(name).map(|s| self.seen_joined(&[&s.connection, &s.kind, &s.description, &crate::sources::facts_words(s).unwrap_or_default()])),
                Listed::Word => self.word_entry(name).map(|g| self.seen_joined(&[&g.term, &g.means, &g.description])),
                Listed::Area => Some(self.seen_joined(&[name, self.area_description(name).unwrap_or("")])),
            };
            if !text.map(|t| t.to_lowercase().contains(q.as_str())).unwrap_or(false) {
                return false;
            }
        }
        true
    }

    /// Each retired definition's name, lowercased, with the tag `list` and `search` show beside it
    /// ("retired, use net_revenue"). Worked out once per answer.
    pub fn retired_tags(&self) -> HashMap<String, String> {
        crate::retired::all(self).into_iter().map(|r| (r.name.to_lowercase(), crate::retired::tag(r.retired))).collect()
    }

    /// One line per name for `list`: what it is, in a few words, and a retired one marked.
    pub fn list_lines(&self, kind: Listed, names: &[String]) -> Vec<String> {
        let mut lines = self.list_lines_as_written(kind, names);
        let tags = self.retired_tags();
        for (l, n) in lines.iter_mut().zip(names) {
            if let Some(t) = retired_tag(&tags, n) {
                l.push_str(&format!(" ({})", t));
            }
        }
        lines
    }

    fn list_lines_as_written(&self, kind: Listed, names: &[String]) -> Vec<String> {
        let counts = if kind == Listed::Area { self.area_counts() } else { HashMap::new() };
        // each area's review, once for all of them, when the space keeps grades (screen-gaps batch 4)
        let review: HashMap<String, String> = if kind == Listed::Area && self.graded.has_file { crate::areas::board(self, &[]).into_iter().map(|r| (r.area.clone(), r.words())).collect() } else { HashMap::new() };
        let mark = |k: TKind, n: &str| -> String {
            if !self.graded.has_file {
                return String::new();
            }
            let s = self.grade_of(k, n);
            match s.grade {
                Some(Grade::Proposed) => " [UNVERIFIED]".into(),
                Some(g) => format!(" [{}]", g.word()),
                None => String::new(),
            }
        };
        names
            .iter()
            .map(|n| match kind {
                Listed::Entity => match self.types.get(n) {
                    Some(t) => format!(
                        "- {} ({}; {}{}){}: {}",
                        t.name,
                        self.area_word(&t.name),
                        plural(self.link_count(&t.name), "link"),
                        t.parent.as_ref().map(|p| format!("; a kind of {}", p)).unwrap_or_default(),
                        mark(TKind::Binding, &t.name),
                        truncate(&t.description, 100)
                    ),
                    None => format!("- {}", n),
                },
                Listed::Link => match self.relationship(n).first() {
                    Some(r) => format!("- {} → {} ({}): {}", r.qualified(), r.to, r.cardinality, truncate(&r.description, 80)),
                    None => format!("- {}", n),
                },
                Listed::Guardrail => match self.constraint(n) {
                    Some(c) => format!("- {} [{}] on {}{}: {}{}", c.id, c.severity, c.applies_to, mark(TKind::Guardrail, &c.id), truncate(&c.name, 80), if c.owner.is_empty() { String::new() } else { format!(" · owner {}", c.owner) }),
                    None => format!("- {}", n),
                },
                Listed::Action => match self.action(n) {
                    Some(a) => format!(
                        "- {}({}): {}{}",
                        a.name,
                        a.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", "),
                        truncate(&a.description, 100),
                        { let w = crate::approvals::summary_words(a); if w.is_empty() { String::new() } else { format!(" Approval: {}.", w) } }
                    ),
                    None => format!("- {}", n),
                },
                Listed::Metric => match self.metrics.get(n) {
                    Some(m) => format!(
                        "- {}{}{}: {}{}{}",
                        m.name,
                        Self::basis_words(m).map(|b| format!(" [{}]", b)).unwrap_or_default(),
                        mark(TKind::Metric, &m.name),
                        truncate(&m.description, 100),
                        if m.grain.is_empty() { String::new() } else { format!(" · per {}", m.grain.words()) },
                        if m.owner.trim().is_empty() { String::new() } else { format!(" · owner {}", m.owner.trim()) }
                    ),
                    None => format!("- {}", n),
                },
                Listed::Function => match self.functions.get(n) {
                    Some(f) => format!("- {}: {} — {}", f.name, truncate(&f.description, 100), function_runs_brief(f)),
                    None => format!("- {}", n),
                },
                Listed::Source => match self.sources.get(n) {
                    Some(s) => format!("- {} ({}): {}{}", s.connection, s.kind, truncate(&s.description, 100), crate::sources::facts_words(s).map(|f| format!(" [{}]", f)).unwrap_or_default()),
                    None => format!("- {}", n),
                },
                Listed::Word => match self.word_entry(n) {
                    Some(g) => format!(
                        "- \"{}\" means {}{}{}{}",
                        g.term,
                        g.means,
                        mark(TKind::Term, &g.term),
                        if g.description.is_empty() { String::new() } else { format!(": {}", truncate(&g.description, 80)) },
                        if self.word_also_means(g).is_empty() { String::new() } else { format!(" · TWO MEANINGS: also {} (W117)", self.word_also_means(g).join(", ")) }
                    ),
                    None => format!("- {}", n),
                },
                Listed::Area => {
                    let c = counts.get(n).copied().unwrap_or_default();
                    let d = self.area_description(n).map(|d| truncate(d, 80)).filter(|d| !d.is_empty()).map(|d| format!(": {}", d)).unwrap_or_default();
                    let st = crate::areas::stewards(self, n).words().map(|w| format!(" · {}", w)).unwrap_or_default();
                    let rv = review.get(n).map(|w| format!(" · review: {}", w)).unwrap_or_default();
                    format!("- {} ({}, {}, {}){}{}{} → summary(area={})", n, plural(c[0], "entity"), plural(c[1], "guardrail"), plural(c[2], "action"), d, st, rv, json!(n))
                }
            })
            .collect()
    }

    // ---------- the graph, ring by ring ----------

    /// The entities within `depth` links of this one, ring by ring: ring 0 is the entity itself.
    /// Links are followed both ways, from an entity and its parents, as `neighbors` follows them.
    /// Each ring is in order of importance (most linked first, ties by name).
    pub fn rings(&self, name: &str, depth: usize) -> Option<Vec<Vec<String>>> {
        let root = self.type_(name)?.name.clone();
        let depth = depth.clamp(1, 6);
        let mut seen: HashSet<String> = HashSet::from([root.clone()]);
        let mut rings: Vec<Vec<String>> = vec![vec![root]];
        for _ in 0..depth {
            let mut next: Vec<String> = Vec::new();
            for node in rings.last().into_iter().flatten() {
                let chain = self.self_and_ancestors(node);
                for r in self.links_touching(&chain) {
                    let other = if chain.contains(&r.from) { &r.to } else { &r.from };
                    if seen.insert(other.clone()) {
                        next.push(other.clone());
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            next.sort_by(|a, b| self.link_count(b).cmp(&self.link_count(a)).then(a.cmp(b)));
            rings.push(next);
        }
        Some(rings)
    }

    // ---------- search, with filters ----------

    /// Every hit for a query, best first. Ties go to the more linked entity when `by_importance`
    /// (a large space: "gate" puts a hub before a leaf of the same score), then to the name.
    pub fn search_all(&self, query: &str, by_importance: bool) -> Vec<Hit> {
        let mut hits = self.search_hits(query);
        let weight = |h: &Hit| if by_importance && h.kind == Kind::Type { self.link_count(&h.name) } else { 0 };
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(weight(b).cmp(&weight(a))).then(a.name.cmp(&b.name)));
        // a retired definition comes last, marked with what replaced it (format 5 spec, D6)
        let tags = self.retired_tags();
        if !tags.is_empty() {
            for h in hits.iter_mut() {
                if let Some(t) = retired_tag(&tags, &h.name) {
                    h.snippet = format!("({}) {}", t, h.snippet);
                }
            }
            hits.sort_by_key(|h| retired_tag(&tags, &h.name).is_some());
        }
        hits
    }

    /// `search` narrowed (screen-gaps batch 5, Find #3): every hit of `kind` (or of every kind)
    /// the filter lets through, best first, as `search_all` orders them in a space of this size.
    /// MCP's `search` and the page's jump list both answer from here, so they give the same names.
    /// A filter a kind cannot have (a severity on an entity, a grade on an area) leaves that kind out.
    pub fn find(&self, query: &str, kind: Option<Kind>, m: &Matcher) -> Vec<Hit> {
        // what each owner owns, worked out once, and only when an area narrows owners
        let mut owned: Option<&[crate::people::One]> = None;
        self.search_all(query, self.is_large())
            .into_iter()
            .filter(|h| kind.map(|k| h.kind == k).unwrap_or(true))
            .filter(|h| match Listed::of(h.kind) {
                Some(l) => self.passes(m, l, &h.name),
                None => self.passes_more(m, h, &mut owned),
            })
            .collect()
    }

    /// A filter that cannot apply to what `search` narrows to: `list`'s refusals for its kinds,
    /// and for field sets and owners, anything but an area, an owner (owners) and words.
    pub fn search_applies_to(&self, m: &Matcher, kind: Kind) -> Result<(), String> {
        if let Some(l) = Listed::of(kind) {
            return m.applies_to(l);
        }
        let what = if kind == Kind::Owner { "owners" } else { "field sets" };
        if m.grade.is_some() {
            return Err(format!("grade applies to guardrails, metrics, words and entities (their data binding), not to {}", what));
        }
        if m.severity.is_some() {
            return Err(format!("severity applies to guardrails, not to {}", what));
        }
        if m.owner.is_some() && kind == Kind::FieldSet {
            return Err("owner applies to entities, guardrails, metrics, functions, sources, areas and owners, not to field sets".into());
        }
        Ok(())
    }

    /// Whether a field set's or an owner's hit passes a filter: an area holds a field set an
    /// entity in it includes, and an owner who owns, reviews or approves something in it; an
    /// owner filter is part of the owner's name. Nothing else can narrow them.
    fn passes_more<'a>(&'a self, m: &Matcher, h: &Hit, owned: &mut Option<&'a [crate::people::One]>) -> bool {
        if m.no_area || m.grade.is_some() || m.severity.is_some() || m.kind_of.is_some() || m.coverage.is_some() || m.approver.is_some() || m.basis.is_some() || m.grain.is_some() || m.about.is_some() {
            return false;
        }
        match h.kind {
            Kind::FieldSet => {
                if m.owner.is_some() {
                    return false;
                }
                if let Some(a) = &m.area {
                    if !self.includers_of(&h.name).iter().any(|e| in_area(&self.area_word(e), a)) {
                        return false;
                    }
                }
                if let Some(q) = &m.q {
                    let text = self.field_set(&h.name).map(|f| self.seen_joined(&[&f.name, &f.description])).unwrap_or_default();
                    if !text.to_lowercase().contains(q.as_str()) {
                        return false;
                    }
                }
                true
            }
            Kind::Owner => {
                if let Some(o) = &m.owner {
                    if !h.name.to_lowercase().contains(o.as_str()) {
                        return false;
                    }
                }
                if let Some(q) = &m.q {
                    if !self.seen(&h.name).to_lowercase().contains(q.as_str()) {
                        return false;
                    }
                }
                if let Some(a) = &m.area {
                    let d = owned.get_or_insert_with(|| self.answering());
                    let Some(p) = d.iter().find(|p| p.name == h.name) else { return false };
                    let mut things: Vec<(Listed, &String)> = Vec::new();
                    for (k, items) in &p.owns {
                        let l = match *k {
                            crate::people::AREA_OWNER | crate::people::AREA_REVIEWER => Listed::Area,
                            k => match Listed::parse(k) {
                                Some(l) => l,
                                None => continue,
                            },
                        };
                        things.extend(items.iter().map(|i| (l, i)));
                    }
                    things.extend(p.approves.iter().map(|x| (Listed::Action, x)));
                    if !things.iter().any(|(l, n)| self.areas_of(*l, n).iter().any(|x| in_area(x, a))) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }
}

/// Above this many entities a space is large (readiness spec, decision 4).
pub const LARGE: usize = 150;

/// The parts of a summary that can be narrowed, in order, and how much each shows at most.
type Caps = [usize; 8];
/// How many bytes each part took, and how many items it showed.
type Parts = [(usize, usize); 8];
const TYPES: usize = 0;
const BLOCKS: usize = 1;
const UNVERIFIED: usize = 2;
const ACTIONS: usize = 3;
const SOURCES: usize = 4;
const METRICS: usize = 5;
const FUNCTIONS: usize = 6;
const WORDS: usize = 7;
/// The whole summary's limits, as they always were.
const WHOLE: Caps = [usize::MAX, 40, usize::MAX, usize::MAX, usize::MAX, 40, 40, 60];

/// One area, for `summary(area=…)`: its name as the space writes it, and its entities.
struct Scope {
    area: String,
    entities: HashSet<String>,
    /// Who answers for the area and how far its review has come, in lines (or nothing).
    said: String,
}

/// `Airside / Stands`: an area's path from its top area and its sub-area.
pub fn area_path(top: &str, sub: &str) -> String {
    format!("{}{}{}", top, AREA_SEP, sub)
}

/// An area's top and, for a sub-area, its own name: `Airside / Stands` → (`Airside`, `Stands`).
pub fn split_area(area: &str) -> (&str, Option<&str>) {
    match area.split_once(AREA_SEP) {
        Some((t, s)) => (t, Some(s)),
        None => (area, None),
    }
}

/// The top area of an area: itself, or the part before ` / `.
pub fn area_top(area: &str) -> &str {
    split_area(area).0
}

/// `retired:` in an answer: the day, the successor, the reason, and the words `describe` says.
pub fn retired_json(r: &crate::schema::Retired) -> Json {
    json!({ "since": r.since, "use": r.successor, "reason": r.reason, "words": crate::retired::describe_lines(r) })
}

/// The tag of a name `list` or `search` shows, from `Ontology::retired_tags`: a word with two
/// meanings is listed as `word=Meaning`.
pub fn retired_tag(tags: &HashMap<String, String>, name: &str) -> Option<String> {
    if tags.is_empty() {
        return None;
    }
    let l = name.to_lowercase();
    tags.get(&l).or_else(|| l.split_once('=').and_then(|(w, _)| tags.get(w))).cloned()
}

/// An entity's area is the wanted one, or a sub-area of it (`Airside / Stands` is in `Airside`).
pub fn in_area(area: &str, wanted: &str) -> bool {
    if area.eq_ignore_ascii_case(wanted) {
        return true;
    }
    match (area.get(..wanted.len()), area.get(wanted.len()..)) {
        (Some(head), Some(rest)) => head.eq_ignore_ascii_case(wanted) && rest.starts_with(" / "),
        _ => false,
    }
}

/// "2,000", with a comma between thousands.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 link", "212 links", "3 entities", "1,512 entities".
fn plural(n: usize, word: &str) -> String {
    let many = if n == 1 {
        word.to_string()
    } else if let Some(stem) = word.strip_suffix('y') {
        format!("{}ies", stem)
    } else {
        format!("{}s", word)
    };
    format!("{} {}", grouped(n), many)
}

/// Whole lines of `text` that fit in `budget` bytes, then a line saying how many were left out
/// and the call for the rest. The last resort when nothing else made an answer fit.
pub fn cut_lines(text: &str, budget: usize, next: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let room = budget.saturating_sub(200 + next.len());
    let (mut len, mut k) = (0, 0);
    for l in &lines {
        if len + l.len() + 1 > room {
            break;
        }
        len += l.len() + 1;
        k += 1;
    }
    let mut out = if k == 0 {
        // one line longer than the whole answer: cut it at a character
        let mut end = room.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text[..end].to_string()
    } else {
        lines[..k].join("\n")
    };
    out.push_str(&format!("\n… {} more lines not shown. Next: {}\n", lines.len().saturating_sub(k.max(1)), next));
    out
}

/// The `n` names spelled most like `wanted`: those that hold it first, then by how few letters
/// differ. What an error offers instead of every name in the space.
pub fn nearest<'a>(wanted: &str, names: impl IntoIterator<Item = &'a str>, n: usize) -> Vec<String> {
    let w = wanted.trim().to_lowercase();
    let mut scored: Vec<(u8, usize, &str)> = names
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let l = s.to_lowercase();
            let holds = !w.is_empty() && l.contains(&w);
            (if holds { 0 } else { 1 }, edit_distance(&w, &l), s)
        })
        .collect();
    scored.sort();
    scored.dedup_by(|a, b| a.2 == b.2);
    scored.into_iter().take(n).map(|(_, _, s)| s.to_string()).collect()
}

/// Levenshtein distance over characters.
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != *cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The kinds of thing `list` names and `search` narrows to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Listed {
    Entity,
    Link,
    Guardrail,
    Action,
    Metric,
    Function,
    Source,
    Word,
    Area,
}

impl Listed {
    pub const WORDS: &'static str = "entity, link, guardrail, action, metric, function, source, word or area";

    /// What an agent may write: `entity` or `type`, `link` or `relationship`, `guardrail`, `rule`
    /// or `constraint`, `word`, `term` or `glossary`; plural or not.
    pub fn parse(s: &str) -> Option<Listed> {
        let s = s.trim().to_ascii_lowercase();
        let s = s.strip_suffix("ies").map(|x| format!("{}y", x)).or_else(|| s.strip_suffix('s').map(str::to_string)).unwrap_or(s);
        Some(match s.as_str() {
            "entity" | "type" => Listed::Entity,
            "link" | "relationship" => Listed::Link,
            "guardrail" | "rule" | "constraint" => Listed::Guardrail,
            "action" => Listed::Action,
            "metric" => Listed::Metric,
            "function" => Listed::Function,
            "source" | "data source" => Listed::Source,
            "word" | "term" | "glossary" => Listed::Word,
            "area" | "domain" => Listed::Area,
            _ => return None,
        })
    }

    /// The kind `list` names for a search hit's kind; none for a field set or an owner.
    pub fn of(k: Kind) -> Option<Listed> {
        Some(match k {
            Kind::Type => Listed::Entity,
            Kind::Relationship => Listed::Link,
            Kind::Constraint => Listed::Guardrail,
            Kind::Action => Listed::Action,
            Kind::Source => Listed::Source,
            Kind::Term => Listed::Word,
            Kind::Metric => Listed::Metric,
            Kind::Function => Listed::Function,
            Kind::Area => Listed::Area,
            Kind::FieldSet | Kind::Owner | Kind::Question => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Listed::Entity => "entity",
            Listed::Link => "link",
            Listed::Guardrail => "guardrail",
            Listed::Action => "action",
            Listed::Metric => "metric",
            Listed::Function => "function",
            Listed::Source => "source",
            Listed::Word => "word",
            Listed::Area => "area",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Listed::Entity => "entities",
            Listed::Link => "links",
            Listed::Guardrail => "guardrails",
            Listed::Action => "actions",
            Listed::Metric => "metrics",
            Listed::Function => "functions",
            Listed::Source => "sources",
            Listed::Word => "words",
            Listed::Area => "areas",
        }
    }
}

/// What `list` narrows by, besides the kind (readiness spec, Part 4). Empty fields let everything through.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    /// An area, or a top area and its sub-areas.
    pub area: Option<String>,
    /// Part of an owner's name, any case.
    pub owner: Option<String>,
    /// accepted, proposed (or unverified), checked, ungraded.
    pub grade: Option<String>,
    /// block, warn, info: guardrails only.
    pub severity: Option<String>,
    /// An entity: its neighbours, links, guardrails, actions, metrics, functions, sources, words.
    pub about: Option<String>,
    /// Words in the name or description.
    pub q: Option<String>,
    /// An entity and its kinds at any depth: what is about any of them (readiness spec, Part 5).
    pub kind_of: Option<String>,
    /// One coverage list: no_rule (entities), checks_nothing (actions), unreached (guardrails).
    pub coverage: Option<String>,
    /// Part of a name an action's `requires_approval_from` gives: actions only (People #3).
    pub approver: Option<String>,
    /// transactional, attributed, modelled, experimental, or none (not said): metrics only
    /// (screen-gaps batch 5, Logic #5). A metric whose variants differ has each variant's.
    pub basis: Option<String>,
    /// The level a metric's number is meaningful at, as it writes it (`day`, `month`): metrics only.
    pub grain: Option<String>,
}

/// A `Filter` checked against the space once (`Ontology::matcher`): names resolved, words read.
#[derive(Debug, Default, Clone)]
pub struct Matcher {
    pub area: Option<String>,
    /// `area=none`: only what is in no area (tied to no entity).
    pub no_area: bool,
    pub about: Option<String>,
    /// One grade or several ("not_accepted" is proposed and ungraded).
    pub grade: Option<Vec<String>>,
    pub severity: Option<String>,
    pub owner: Option<String>,
    pub q: Option<String>,
    /// The entity `kind_of` names and every kind of it.
    pub kind_of: Option<HashSet<String>>,
    /// Only the names on this coverage list.
    pub coverage: Option<crate::reach::Coverage>,
    pub approver: Option<String>,
    /// One basis or several, or "none".
    pub basis: Option<Vec<String>>,
    /// A grain, any case.
    pub grain: Option<String>,
}

impl Matcher {
    /// A filter that cannot apply to a kind (a grade on links) is an error that says what it applies to.
    pub fn applies_to(&self, kind: Listed) -> Result<(), String> {
        if self.grade.is_some() && grade_kind(kind).is_none() {
            return Err(format!("grade applies to guardrails, metrics, words and entities (their data binding), not to {}", kind.plural()));
        }
        if self.severity.is_some() && kind != Listed::Guardrail {
            return Err(format!("severity applies to guardrails, not to {}", kind.plural()));
        }
        if self.owner.is_some() && !matches!(kind, Listed::Entity | Listed::Guardrail | Listed::Metric | Listed::Function | Listed::Source | Listed::Area) {
            return Err(format!("owner applies to entities, guardrails, metrics, functions, sources and areas, not to {}", kind.plural()));
        }
        if self.approver.is_some() && kind != Listed::Action {
            return Err(format!("approver applies to actions, not to {}", kind.plural()));
        }
        if self.basis.is_some() && kind != Listed::Metric {
            return Err(format!("basis applies to metrics, not to {}", kind.plural()));
        }
        if self.grain.is_some() && kind != Listed::Metric {
            return Err(format!("grain applies to metrics, not to {}", kind.plural()));
        }
        if self.kind_of.is_some() && kind == Listed::Area {
            return Err("kind_of applies to every kind but areas".into());
        }
        if let Some(c) = self.coverage {
            if c.kind_word() != kind.word() {
                let theirs = Listed::parse(c.kind_word()).map(|k| k.plural()).unwrap_or("them");
                return Err(format!("coverage={} lists {} (kind={}), not {}", c.word(), theirs, c.kind_word(), kind.plural()));
            }
        }
        Ok(())
    }
}

/// The grade a kind of thing carries: an entity's is its data binding's.
fn grade_kind(kind: Listed) -> Option<TKind> {
    match kind {
        Listed::Entity => Some(TKind::Binding),
        Listed::Guardrail => Some(TKind::Guardrail),
        Listed::Metric => Some(TKind::Metric),
        Listed::Word => Some(TKind::Term),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_has_other_names_through_words() {
        // 0.4.21: `means: Client.onboarding_contact`; one from a parent and one from a field set resolve too
        let dir = std::env::temp_dir().join(format!("lorefile-field-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("ontology.yaml", "name: acme\n"),
            ("types/client.yaml", "entity: Client\ndescription: A business we serve.\nincludes: [span]\nproperties:\n  client_id: { type: string, key: true }\n  onboarding_contact: { type: string, description: The person at the client who runs onboarding. }\n"),
            ("types/key_client.yaml", "entity: KeyClient\nextends: Client\ndescription: A client with a named account lead.\n"),
            ("fields/span.yaml", "field_set: span\ndescription: When something runs.\nproperties:\n  starts_on: { type: date, description: The first day. }\n"),
            ("glossary.yaml", "terms:\n  - { term: point of contact, means: Client.onboarding_contact }\n  - { term: POC, means: Client.onboarding_contact, description: Short for point of contact. }\n  - { term: kickoff, means: Client.starts_on }\n  - { term: lead, means: KeyClient.onboarding_contact }\n"),
        ];
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = crate::load_ontology(&dir).unwrap().0;
        assert_eq!(ont.word_field("Client.starts_on"), Some(("Client".into(), "starts_on".into())), "a field set's field");
        assert_eq!(ont.word_field("KeyClient.onboarding_contact"), Some(("KeyClient".into(), "onboarding_contact".into())), "a parent's field");
        assert!(!crate::validate::validate(&ont).diags.iter().any(|d| d.code == "W108"));
        // describe("POC"): Client's card, the field first, the word said as the field's
        let j = ont.describe("POC").unwrap();
        assert_eq!(j["name"], "Client");
        assert_eq!(j["properties"][0]["name"], "onboarding_contact");
        assert_eq!(j["word"]["field"], "onboarding_contact");
        assert_eq!(j["word"]["words"], "\"POC\" is a word for the field `onboarding_contact` of `Client`: Short for point of contact.");
        // describe("Client"): the field's other names; a kind gets its parent's field's words and its own
        let c = ont.describe("Client").unwrap();
        let f = c["properties"].as_array().unwrap().iter().find(|p| p["name"] == "onboarding_contact").unwrap();
        assert_eq!(f["also_called"], serde_json::json!(["point of contact", "POC"]));
        let k = ont.describe("KeyClient").unwrap();
        let f = k["properties"].as_array().unwrap().iter().find(|p| p["name"] == "onboarding_contact").unwrap();
        assert_eq!(f["also_called"], serde_json::json!(["point of contact", "POC", "lead"]));
        // search finds "POC" as the field, and opens its entity
        let hit = ont.search("POC", 5).into_iter().find(|h| h.kind == Kind::Term).unwrap();
        assert!(hit.snippet.starts_with("the field onboarding_contact of Client"), "{}", hit.snippet);
        assert_eq!(hit.next.as_deref(), Some("describe(\"Client\")"));
        // the page's jump list lands on the field
        let jump = ont.field_hits("poc", 5);
        assert_eq!(jump[0]["name"], "Client.onboarding_contact", "{:?}", jump);
        // one word for two fields is W117, as one word for two entities is
        std::fs::write(dir.join("glossary.yaml"), "terms:\n  - { term: POC, means: Client.onboarding_contact }\n  - { term: POC, means: Client.starts_on }\n").unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        assert!(crate::validate::validate(&ont).diags.iter().any(|d| d.code == "W117" && d.message.contains("POC")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nearest_names_are_those_holding_the_word_then_the_fewest_letters_apart() {
        let names = ["reassign_gate", "reassign_stand", "open_gate", "close_belt", "gate"];
        assert_eq!(nearest("reasign_gate", names, 1), vec!["reassign_gate"], "a typo: the fewest letters apart");
        assert_eq!(nearest("gate", names, 3), vec!["gate", "open_gate", "reassign_gate"], "those holding the word first");
        assert!(nearest("x", Vec::<&str>::new(), 3).is_empty());
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn a_top_area_holds_its_sub_areas() {
        assert!(in_area("Airside / Stands", "Airside"));
        assert!(in_area("airside / stands", "AIRSIDE"));
        assert!(in_area("Airside", "airside"));
        assert!(!in_area("Airside 2", "Airside"), "a name that only starts the same is another area");
        assert!(!in_area("Air", "Airside"));
    }

    #[test]
    fn describe_lists_a_link_from_an_entity_to_itself_once() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-selflink-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: selflink\nformat: 5\nversion: 0.1.0\ndescription: A link to itself.\n").unwrap();
        std::fs::write(dir.join("types/employee.yaml"), "entity: Employee\ndescription: One person on the payroll.\nproperties:\n  employee_id: { type: string, key: true }\nrelationships:\n  reports_to: { to: Employee, cardinality: many-to-one, description: \"The manager they report to\" }\n  works_at: { to: Site, cardinality: many-to-one, description: \"Where they work\" }\n").unwrap();
        std::fs::write(dir.join("types/site.yaml"), "entity: Site\ndescription: A place of work.\nproperties:\n  site_id: { type: string, key: true }\nrelationships:\n  run_by: { to: Employee, cardinality: many-to-one, description: \"The site manager\" }\n").unwrap();
        std::fs::write(dir.join("types/manager.yaml"), "entity: Manager\nextends: Employee\ndescription: An employee who manages others.\n").unwrap();
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let names = |j: &Json, k: &str| -> Vec<String> { j[k].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect() };
        let d = ont.describe("Employee").unwrap();
        assert_eq!(names(&d, "relationships"), vec!["reports_to", "works_at"]);
        assert_eq!(names(&d, "incoming"), vec!["run_by"], "reports_to is listed once, with its own links");
        let md = ont.describe_markdown("Employee").unwrap();
        assert_eq!(md.matches("reports_to").count(), 1, "{}", md);
        // a kind of Employee meets its parent's link to itself once too
        let m = ont.describe("Manager").unwrap();
        assert_eq!(names(&m, "relationships").iter().filter(|n| *n == "reports_to").count() + names(&m, "incoming").iter().filter(|n| *n == "reports_to").count(), 1, "{}", m);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_read_with_commas_and_plurals() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(1512), "1,512");
        assert_eq!(grouped(1_000_000), "1,000,000");
        assert_eq!(plural(1, "entity"), "1 entity");
        assert_eq!(plural(2000, "entity"), "2,000 entities");
        assert_eq!(plural(3, "link"), "3 links");
    }

    #[test]
    fn of_two_marks_on_one_field_the_stricter_stays() {
        let marked = |sensitivity: &str, private: bool| Property { kind: "string".into(), sensitivity: (!sensitivity.is_empty()).then(|| sensitivity.to_string()), private, ..serde_yaml::from_str("{ type: string }").unwrap() };
        for (first, second, want) in [
            ("", "personal", "personal"),
            ("internal", "restricted", "restricted"),
            ("public", "internal", "internal"),
            ("personal", "", "personal"),
            ("personal", "public", "personal"),
            ("restricted", "internal", "restricted"),
            ("restricted", "personal", "personal"),
            ("Personal", "public", "Personal"),
            // another spelling of a word is that word, and one that is none of the four is not taken (W129 says both)
            ("", "Personal", "personal"),
            ("internal", "persnal", "internal"),
            ("personal", "persnal", "personal"),
        ] {
            let got = narrowing(&marked(first, false), &marked(second, false)).unwrap();
            assert_eq!(got.sensitivity.as_deref(), Some(want), "{:?} then {:?}", first, second);
        }
        for (first, second) in [(true, false), (false, true), (true, true)] {
            assert!(narrowing(&marked("", first), &marked("", second)).unwrap().private, "{} then {}", first, second);
        }
        assert!(!narrowing(&marked("", false), &marked("", false)).unwrap().private);
    }

    #[test]
    fn search_narrows_to_what_list_names_and_to_field_sets_and_owners() {
        assert_eq!(Kind::parse_search("guardrails"), Some(Kind::Constraint));
        assert_eq!(Kind::parse_search("Word"), Some(Kind::Term));
        assert_eq!(Kind::parse_search("sub-area"), None);
        assert_eq!(Kind::parse_search("area"), Some(Kind::Area));
        assert_eq!(Kind::parse_search("field set"), Some(Kind::FieldSet));
        assert_eq!(Kind::parse_search("field_sets"), Some(Kind::FieldSet));
        assert_eq!(Kind::parse_search("owner"), Some(Kind::Owner));
        assert_eq!(Kind::parse_search("team"), Some(Kind::Owner));
        for k in [Kind::Type, Kind::Relationship, Kind::Constraint, Kind::Action, Kind::Metric, Kind::Function, Kind::Source, Kind::Term, Kind::Area, Kind::FieldSet, Kind::Owner] {
            assert_eq!(Kind::parse_search(k.word()), Some(k), "{:?}", k);
            assert_eq!(serde_json::to_value(k).unwrap().as_str().map(|w| w == "field_set" || !w.contains('_')), Some(true));
        }
    }

    #[test]
    fn kinds_are_read_the_way_agents_write_them() {
        assert_eq!(Listed::parse("Guardrails"), Some(Listed::Guardrail));
        assert_eq!(Listed::parse("rule"), Some(Listed::Guardrail));
        assert_eq!(Listed::parse("entities"), Some(Listed::Entity));
        assert_eq!(Listed::parse("relationships"), Some(Listed::Link));
        assert_eq!(Listed::parse("glossary"), Some(Listed::Word));
        assert_eq!(Listed::parse("areas"), Some(Listed::Area));
        assert_eq!(Listed::parse("frog"), None);
    }

    #[test]
    fn a_cut_keeps_whole_lines_and_names_the_call_for_the_rest() {
        let text: String = (0..1000).map(|i| format!("- line {}\n", i)).collect();
        let cut = cut_lines(&text, 2000, "list(kind=\"word\", offset=0)");
        assert!(cut.len() <= 2000, "{}", cut.len());
        assert!(cut.starts_with("- line 0\n- line 1\n"));
        assert!(cut.trim_end().ends_with("more lines not shown. Next: list(kind=\"word\", offset=0)"), "{}", cut);
        let one: String = "x".repeat(5000);
        assert!(cut_lines(&one, 1000, "describe(name=\"X\")").len() <= 1000, "one long line is cut too");
    }
}
